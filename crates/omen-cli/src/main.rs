//! `omen`: the native command line. Reads files, then calls the same functions
//! as the WASM adapter. Nothing below this crate touches the filesystem.

mod args;
mod files;

use args::{Backend, Cache, Command, Data, Format};
use omen_diag::{Code, Diagnostic, Op, Phase, Response, SourceMap, guide, render_human_all};
use omen_infer::plan::{Kernel, Plan};
use omen_infer::{
    Host, Scalar, Soa64, Stop, Store, WorldExecutor, human, report::RunReport,
    snapshot::parse_strict,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

fn main() -> ExitCode {
    let raw: Vec<String> =
        std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let format = args::format(&raw);
    let (response, sources) = guarded(args::op(&raw), || run(&raw));
    emit(&response, &sources, format);
    ExitCode::from(response.exit as u8)
}

/// What the panic hook saw.
struct Panic {
    message: String,
    location: String,
}

static PANIC: Mutex<Option<Panic>> = Mutex::new(None);

/// A bug must still produce a well-formed response, which says what broke.
/// The hook prints nothing, so that stdout and stderr stay as documented.
fn guarded(op: Op, work: impl FnOnce() -> (Response, SourceMap)) -> (Response, SourceMap) {
    std::panic::set_hook(Box::new(|info| {
        let message = info.payload().downcast_ref::<&str>().copied();
        let message = message.or(info.payload().downcast_ref::<String>().map(String::as_str));
        let location = info.location().map_or_else(String::new, |at| {
            format!("{}:{}:{}", portable(at.file()), at.line(), at.column())
        });
        let message = redacted(message.unwrap_or("a panic without a message"));
        // The first panic is the cause. Later ones are threads giving up.
        if let Ok(mut seen) = PANIC.lock() {
            seen.get_or_insert(Panic { message, location });
        }
    }));
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| {
        let text = "The compiler broke an internal invariant.";
        let mut diagnostic = Diagnostic::in_phase(Code::EInternal, Phase::Request, text)
            .context("engine", env!("CARGO_PKG_VERSION"));
        if let Some(panic) = PANIC.lock().ok().and_then(|mut seen| seen.take()) {
            diagnostic =
                diagnostic.context("panic", panic.message).context("location", panic.location);
        }
        let help = "Reduce the model to the smallest file that still fails and report it.";
        (Response::new(op, vec![diagnostic.help(help)], None), SourceMap::new())
    })
}

/// A source path without the directories of whoever built the binary.
fn portable(file: &str) -> &str {
    if !file.starts_with('/') && !file.contains(':') {
        return file;
    }
    // Keep the crate's directory and what is inside it.
    let inside = file.rfind("/src/").unwrap_or(file.len());
    let from = file[..inside].rfind('/').map_or(0, |at| at + 1);
    &file[from..]
}

/// Drops the directories from every absolute path in a panic message.
fn redacted(message: &str) -> String {
    let absolute = |word: &str| {
        let bare = word.trim_start_matches(['"', '\'', '`', '(']);
        bare.len() > 1 && (bare.starts_with('/') || bare.get(1..3) == Some(":\\"))
    };
    let words = message.split(' ').map(|w| if absolute(w) { "<path>" } else { w });
    words.collect::<Vec<_>>().join(" ")
}

fn run(raw: &[String]) -> (Response, SourceMap) {
    let none = SourceMap::new();
    match args::parse(raw) {
        Err(diagnostic) => (Response::new(args::op(raw), vec![*diagnostic], None), none),
        Ok(Command::Version) => {
            let text = format!("omen {} ({})\n", env!("CARGO_PKG_VERSION"), omen_diag::ABI_VERSION);
            (Response::new(Op::Guide, Vec::new(), Some(text)), none)
        }
        Ok(Command::Guide { topic }) => (guide::respond(topic.as_deref()), none),
        Ok(Command::Fmt { entry, check }) => match files::entry_only(&entry) {
            Err(diagnostic) => (Response::new(Op::Fmt, vec![*diagnostic], None), none),
            Ok(project) => (
                omen_syntax::respond(&project.entry, &project.files, check),
                SourceMap::from_files(&project.files),
            ),
        },
        Ok(Command::Simulate { op, entry, options, data, cache, backend }) => {
            simulate(op, &entry, &options, &data, &cache, backend)
        }
        Ok(Command::Check { entry }) => match files::with_imports(&entry) {
            Err(diagnostic) => (Response::new(Op::Check, vec![*diagnostic], None), none),
            Ok(project) => (
                omen_mir::respond(&project.entry, &project.files),
                SourceMap::from_files(&project.files),
            ),
        },
    }
}

fn simulate(
    op: Op,
    entry: &str,
    options: &omen_infer::Options,
    data: &[Data],
    cache: &Cache,
    backend: Backend,
) -> (Response, SourceMap) {
    let loaded = files::with_imports(entry).and_then(|project| Ok((project, providers(data)?)));
    let (project, data) = match loaded {
        Ok(loaded) => loaded,
        Err(diagnostic) => {
            return (Response::new(op, vec![*diagnostic], None), SourceMap::new());
        }
    };
    let respond = match op {
        Op::Run => omen_infer::respond_run_on,
        Op::Test => omen_infer::respond_test_on,
        _ => omen_infer::respond_xray_on,
    };
    let executor = Counted::of(backend);
    let response = kept(cache, |store| {
        let host = Host { store, executor: &executor, ..Host::default() };
        respond(&project.entry, &project.files, options, &data, &host)
    });
    if std::env::var_os("OMEN_BACKEND_LOG").is_some() {
        let _ = writeln!(std::io::stderr(), "omen: backend: {executor}");
    }
    (response, SourceMap::from_files(&project.files))
}

/// An executor and how its groups of worlds went.
struct Counted {
    inner: Box<dyn WorldExecutor>,
    together: AtomicU64,
    faults: AtomicU64,
    unfit: Mutex<BTreeMap<&'static str, u64>>,
}

impl Counted {
    fn of(backend: Backend) -> Counted {
        let inner: Box<dyn WorldExecutor> = match backend {
            Backend::Scalar => Box::new(Scalar),
            Backend::Soa => Box::new(Soa64),
            Backend::Jit => compiler(),
        };
        let (together, faults) = (AtomicU64::new(0), AtomicU64::new(0));
        Counted { inner, together, faults, unfit: Mutex::default() }
    }
}

impl WorldExecutor for Counted {
    fn name(&self) -> &'static str {
        self.inner.name()
    }

    fn width(&self) -> usize {
        self.inner.width()
    }

    fn compile(&self, plan: &Plan) -> Option<Box<dyn Kernel>> {
        self.inner.compile(plan)
    }

    fn patience(&self) -> u32 {
        self.inner.patience()
    }

    fn ran(&self, worlds: usize, outcome: Result<(), Stop>) {
        let worlds = worlds as u64;
        match outcome {
            Ok(()) => self.together.fetch_add(worlds, Relaxed),
            Err(Stop::Fault) => self.faults.fetch_add(worlds, Relaxed),
            Err(Stop::Unfit(what)) => {
                let mut unfit = self.unfit.lock().unwrap_or_else(PoisonError::into_inner);
                *unfit.entry(what).or_default() += worlds;
                0
            }
        };
    }
}

impl std::fmt::Display for Counted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (together, faults) = (self.together.load(Relaxed), self.faults.load(Relaxed));
        write!(f, "{}, {together} worlds together, {faults} again after a fault", self.name())?;
        let unfit = self.unfit.lock().unwrap_or_else(PoisonError::into_inner);
        unfit.iter().try_for_each(|(what, worlds)| write!(f, ", {worlds} again after {what}"))?;
        let note = self.inner.note();
        if note.is_empty() { Ok(()) } else { write!(f, ", {note}") }
    }
}

/// The JIT, or what runs in its place. Both give the same answers.
#[cfg(feature = "jit")]
fn compiler() -> Box<dyn WorldExecutor> {
    let jit = omen_jit::Jit::new();
    if !jit.works() {
        let _ = writeln!(std::io::stderr(), "omen: running without a JIT: it has no code for here");
    }
    Box::new(jit)
}

#[cfg(not(feature = "jit"))]
fn compiler() -> Box<dyn WorldExecutor> {
    let _ = writeln!(std::io::stderr(), "omen: running without a JIT: this build has none");
    Box::new(Soa64)
}

/// Runs with the store that the flags ask for. A store that cannot be used is
/// said on stderr and never changes the response. `OMEN_CACHE_LOG` asks for a
/// line about what it did.
#[cfg(feature = "cache")]
fn kept<T>(cache: &Cache, run: impl FnOnce(Option<&dyn Store>) -> T) -> T {
    use omen_cache::{SqliteStore, default_dir};
    let opened = match cache {
        Cache::Off => return run(None),
        Cache::Home => default_dir().and_then(|dir| SqliteStore::open(&dir)),
        Cache::Dir(dir) => SqliteStore::open(std::path::Path::new(dir)),
    };
    let store = match opened {
        Ok(store) => store,
        Err(why) => {
            let _ = writeln!(std::io::stderr(), "omen: running without a cache: {why}");
            return run(None);
        }
    };
    let result = run(Some(&store));
    let stats = store.finish();
    if std::env::var_os("OMEN_CACHE_LOG").is_some() {
        let _ = writeln!(std::io::stderr(), "omen: cache: {stats}");
    }
    result
}

#[cfg(not(feature = "cache"))]
fn kept<T>(cache: &Cache, run: impl FnOnce(Option<&dyn Store>) -> T) -> T {
    if *cache != Cache::Off {
        let _ = writeln!(std::io::stderr(), "omen: running without a cache: this build has none");
    }
    run(None)
}

/// The request's `data` for the `--data` files: each JSON array's entries, and
/// each table as its own text for the engine to type.
fn providers(data: &[Data]) -> Result<Vec<Value>, Box<Diagnostic>> {
    let mut items = Vec::new();
    for source in data {
        match source.table {
            Some(format) => items.push(table(source, format)?),
            None => items.append(&mut snapshot(&source.path)?),
        }
    }
    Ok(items)
}

fn bytes(path: &str) -> Result<Vec<u8>, Box<Diagnostic>> {
    std::fs::read(path).map_err(|error| {
        let message = format!("Cannot read `{path}`: {}.", error.kind());
        Box::new(Diagnostic::new(Code::ERequest, message).context("path", path))
    })
}

fn invalid(path: &str, message: String) -> Box<Diagnostic> {
    let d = Diagnostic::in_phase(Code::EData, Phase::Data, message).context("path", "");
    Box::new(d.context("file", path))
}

fn table(source: &Data, format: &str) -> Result<Value, Box<Diagnostic>> {
    let path = &source.path;
    let text = String::from_utf8(bytes(path)?)
        .map_err(|_| invalid(path, format!("`{path}` is not UTF-8 text.")))?;
    // Only the name travels, so an answer does not depend on where the file is.
    let file = std::path::Path::new(path).file_name().unwrap_or_default().to_string_lossy();
    Ok(json!({"hook": source.hook, "format": format, "file": file, "text": text}))
}

/// Reads a JSON data file: one array of snapshot entries.
fn snapshot(path: &str) -> Result<Vec<Value>, Box<Diagnostic>> {
    let invalid = |message| invalid(path, message);
    match parse_strict(&bytes(path)?) {
        Ok(Value::Array(entries)) => Ok(entries),
        Ok(_) => Err(invalid("The data file holds an array of snapshot entries.".into())),
        Err(error) => Err(invalid(format!("The data file is not valid JSON: {error}."))),
    }
}

/// The terminal form of a report. `None` when the response carries none.
fn report_text(response: &Response) -> Option<String> {
    let report: RunReport = serde_json::from_value(response.report.clone()?).ok()?;
    Some(match response.op {
        Op::Test => human::test(&report),
        _ => human::run(&report),
    })
}

/// JSON puts exactly the response on stdout. Human output keeps text and problems apart.
fn emit(response: &Response, sources: &SourceMap, format: Format) {
    // A closed pipe is the reader's choice, not an error.
    match format {
        Format::Json => {
            let _ = writeln!(std::io::stdout(), "{}", response.to_json());
        }
        Format::Human => {
            if let Some(text) = report_text(response).as_ref().or(response.text.as_ref()) {
                let _ = std::io::stdout().write_all(text.as_bytes());
            }
            // A run prints its report. Its graph has a command of its own.
            let graph = response.graph.clone().filter(|_| response.op == Op::Xray);
            let graph = graph.and_then(|g| serde_json::from_value(g).ok());
            if let Some(graph) = graph.as_ref().map(omen_mir::XRay::render) {
                let _ = std::io::stdout().write_all(graph.as_bytes());
            }
            let _ = std::io::stderr()
                .write_all(render_human_all(&response.diagnostics, sources).as_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_internal_error_says_what_panicked_and_where() {
        let line = line!() + 1;
        let (response, _) = guarded(Op::Run, || panic!("slot {} at /home/someone/x.rs", 7));
        let diagnostic = &response.diagnostics[0];
        assert_eq!((response.exit as u8, diagnostic.code), (3, Code::EInternal));
        assert_eq!(diagnostic.context["panic"], "slot 7 at <path>");
        let location = &diagnostic.context["location"];
        assert!(location.starts_with(&format!("{}:{line}:", file!())), "{location}");
    }

    #[test]
    fn locations_keep_no_build_directories() {
        let inside = "/home/someone/.cargo/registry/src/index/serde-1.0.0/src/de.rs";
        assert_eq!(portable(inside), "serde-1.0.0/src/de.rs");
        assert_eq!(portable("crates/omen-vm/src/machine.rs"), "crates/omen-vm/src/machine.rs");
    }
}
