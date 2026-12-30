//! Command line parsing.

use omen_diag::{Code, Diagnostic, Op, closest};
use omen_infer::snapshot::check_options;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Human,
    Json,
}

#[derive(Debug, PartialEq)]
pub enum Command {
    Check {
        entry: String,
    },
    Fmt {
        entry: String,
        check: bool,
    },
    /// `run`, `test` or `xray`.
    Simulate {
        op: Op,
        entry: String,
        options: omen_infer::Options,
        /// Snapshot arrays and tables, in the order given.
        data: Vec<Data>,
        cache: Cache,
        backend: Backend,
    },
    Guide {
        topic: Option<String>,
    },
    Version,
}

/// One `--data`: a JSON snapshot, or a CSV or TSV table.
#[derive(Debug, PartialEq, Eq)]
pub struct Data {
    /// The hook a table is for, when the line says.
    pub hook: Option<String>,
    pub path: String,
    /// `csv` or `tsv` by extension. Anything else is read as JSON.
    pub table: Option<&'static str>,
}

/// Where results are kept between runs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Cache {
    #[default]
    Off,
    /// `~/.cache/omen`.
    Home,
    Dir(String),
}

/// What runs the worlds of a simulation. The answer is the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Backend {
    Scalar,
    #[default]
    Soa,
    Jit,
}

type Parse<T> = Result<T, Box<Diagnostic>>;

fn request(message: impl Into<String>) -> Diagnostic {
    Diagnostic::new(Code::ERequest, message)
}

/// The requested output format, even when the rest of the line is invalid.
pub fn format(raw: &[String]) -> Format {
    let separate = raw.windows(2).any(|w| w[0] == "--format" && w[1] == "json");
    if separate || raw.iter().any(|a| a == "--format=json") { Format::Json } else { Format::Human }
}

/// The command to name in the envelope. Unknown commands are answered as `guide`.
pub fn op(raw: &[String]) -> Op {
    raw.first().and_then(|word| Op::parse(word)).unwrap_or(Op::Guide)
}

pub fn parse(raw: &[String]) -> Parse<Command> {
    let Some(word) = raw.first() else { return Ok(Command::Guide { topic: None }) };
    match word.as_str() {
        "help" | "--help" | "-h" => return Ok(Command::Guide { topic: None }),
        "--version" | "-V" => return Ok(Command::Version),
        // `omen --format json` is the overview as JSON.
        "--format" | "--format=json" | "--format=human" => {
            options(raw, Op::Guide)?;
            return Ok(Command::Guide { topic: None });
        }
        _ => {}
    }
    let Some(op) = Op::parse(word) else {
        let commands = Op::ALL.iter().map(|op| op.as_str());
        let near = closest(word, commands.clone());
        let commands = commands.collect::<Vec<_>>().join(", ");
        let mut d = request(format!("`{word}` is not a command.")).context("command", word.clone());
        if let Some(near) = near.first() {
            d = d.context("candidates", *near).help(format!("Did you mean `omen {near}`?"));
        }
        return Err(Box::new(
            d.context("commands", commands.clone()).help(format!("Commands: {commands}.")),
        ));
    };
    if raw[1..].iter().any(|a| a == "--help" || a == "-h") {
        return Ok(Command::Guide { topic: None });
    }
    let Flags { positional, check, simulation, data, cache, backend } = options(&raw[1..], op)?;
    if let Some(extra) = positional.get(1) {
        return Err(Box::new(
            request(format!("`omen {}` takes one argument.", op.as_str()))
                .context("argument", extra.clone()),
        ));
    }
    let first = positional.into_iter().next();
    if op == Op::Guide {
        return Ok(Command::Guide { topic: first });
    }
    let Some(entry) = first else {
        return Err(Box::new(
            request(format!("`omen {}` needs a file.", op.as_str()))
                .help(format!("Usage: omen {} model.omn", op.as_str())),
        ));
    };
    Ok(match op {
        Op::Fmt => Command::Fmt { entry, check },
        Op::Run | Op::Test | Op::Xray => {
            check_options(op, &simulation, !data.is_empty())?;
            Command::Simulate { op, entry, options: simulation, data, cache, backend }
        }
        _ => Command::Check { entry },
    })
}

#[derive(Default)]
struct Flags {
    positional: Vec<String>,
    /// `fmt --check`.
    check: bool,
    simulation: omen_infer::Options,
    data: Vec<Data>,
    cache: Cache,
    backend: Backend,
}

/// Flags of every simulation, any one of them.
const CACHE: [&str; 3] = ["--cache", "--cache-dir", "--no-cache"];
/// Likewise.
const BACKEND: [&str; 2] = ["--backend", "--jit"];

/// The flags each command takes, besides `--format`.
fn flags(op: Op) -> &'static [&'static str] {
    match op {
        Op::Fmt => &["--check"],
        Op::Run => &[
            "--no-sweeps",
            "--allow-unused-data",
            "--as-of",
            "--data",
            "--seed",
            "--worlds",
            "--cache",
            "--cache-dir",
            "--no-cache",
            "--backend",
            "--jit",
        ],
        Op::Test => &[
            "--allow-unused-data",
            "--as-of",
            "--data",
            "--seed",
            "--worlds",
            "--replay",
            "--cache",
            "--cache-dir",
            "--no-cache",
            "--backend",
            "--jit",
        ],
        Op::Xray => &[
            "--no-sweeps",
            "--allow-unused-data",
            "--root",
            "--as-of",
            "--data",
            "--seed",
            "--worlds",
            "--cache",
            "--cache-dir",
            "--no-cache",
            "--backend",
            "--jit",
        ],
        Op::Check | Op::Guide => &[],
    }
}

/// Splits positional arguments from flags.
fn options(raw: &[String], op: Op) -> Parse<Flags> {
    let mut found = Flags::default();
    let mut seen = Vec::new();
    let mut args = raw.iter();
    while let Some(arg) = args.next() {
        if !arg.starts_with('-') || arg.len() == 1 {
            found.positional.push(arg.clone());
            continue;
        }
        let (name, inline) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (arg.as_str(), None),
        };
        if name != "--format" && !flags(op).contains(&name) {
            return Err(Box::new(unknown(op, arg)));
        }
        // Each `--data` adds to the run.
        if seen.contains(&name) && name != "--data" {
            let d = request(format!("`{name}` is given twice.")).context("flag", name);
            return Err(Box::new(d));
        }
        let apart = |s: &&&str| {
            [&CACHE[..], &BACKEND].iter().any(|flags| flags.contains(s) && flags.contains(&name))
        };
        if let Some(other) = seen.iter().find(apart) {
            let d = request(format!("`{other}` and `{name}` contradict each other."));
            return Err(Box::new(d.context("flag", name).context("other", *other)));
        }
        seen.push(name);
        if matches!(
            name,
            "--no-sweeps" | "--check" | "--allow-unused-data" | "--cache" | "--no-cache" | "--jit"
        ) {
            if inline.is_some() {
                let d = request(format!("`{name}` takes no value.")).context("flag", name);
                return Err(Box::new(d));
            }
            match name {
                "--check" => found.check = true,
                "--no-sweeps" => found.simulation.no_sweeps = true,
                "--cache" => found.cache = Cache::Home,
                "--no-cache" => {}
                "--jit" => found.backend = Backend::Jit,
                _ => found.simulation.allow_unused_data = true,
            }
            continue;
        }
        // A following flag is not a value.
        let value = inline.or_else(|| args.next().filter(|v| !v.starts_with("--")).cloned());
        let Some(value) = value else {
            let d = request(format!("`{name}` needs a value.")).context("flag", name);
            return Err(Box::new(d));
        };
        set(&mut found, name, value)?;
    }
    Ok(found)
}

fn set(found: &mut Flags, name: &str, value: String) -> Parse<()> {
    let simulation = &mut found.simulation;
    match name {
        "--as-of" => simulation.as_of = Some(value),
        "--seed" => simulation.seed = Some(value),
        "--replay" => simulation.replay = Some(value),
        "--root" => simulation.root = Some(value),
        "--data" => found.data.push(data(&value)?),
        "--cache-dir" if value.is_empty() => {
            let d = request("`--cache-dir` needs a directory.").context("flag", name);
            return Err(Box::new(d));
        }
        "--cache-dir" => found.cache = Cache::Dir(value),
        "--backend" => {
            found.backend = match value.as_str() {
                "scalar" => Backend::Scalar,
                "soa" => Backend::Soa,
                "jit" => Backend::Jit,
                _ => {
                    let d = request("`--backend` is `scalar`, `soa` or `jit`.");
                    return Err(Box::new(d.context("backend", value)));
                }
            }
        }
        "--worlds" => {
            let whole = value.bytes().all(|b| b.is_ascii_digit());
            let Some(worlds) = value.parse().ok().filter(|_| whole) else {
                let d = request("`--worlds` is a positive whole number.").context("worlds", value);
                return Err(Box::new(d));
            };
            simulation.worlds = Some(worlds);
        }
        _ if matches!(value.as_str(), "human" | "json") => {}
        _ => {
            let d = request("`--format` is `human` or `json`.").context("format", value);
            return Err(Box::new(d));
        }
    }
    Ok(())
}

/// `PATH` or `Hook=PATH`. Only a dotted name before the first `=` is a hook,
/// so `./a=b.csv` is a path.
fn data(value: &str) -> Parse<Data> {
    let name = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let (hook, path) = match value.split_once('=') {
        Some((hook, path)) if hook.split('.').all(name) => (Some(hook.to_string()), path),
        _ => (None, value),
    };
    let extension = std::path::Path::new(path).extension().and_then(|e| e.to_str());
    let table = match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("csv") => Some("csv"),
        Some("tsv") => Some("tsv"),
        _ => None,
    };
    if hook.is_some() && table.is_none() {
        let d = request(format!(
            "`--data Hook=PATH` takes a .csv or .tsv file, not `{path}`. A JSON snapshot names \
             its own hooks."
        ));
        return Err(Box::new(d.context("data", value).help(format!("Write `--data {path}`."))));
    }
    Ok(Data { hook, path: path.into(), table })
}

fn unknown(op: Op, arg: &str) -> Diagnostic {
    let flags = [&["--format"], flags(op)].concat().join(", ");
    request(format!("`omen {}` has no flag `{arg}`.", op.as_str()))
        .context("flag", arg)
        .context("flags", flags.clone())
        .help(format!("Flags: {flags}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn accepts_flags_anywhere() {
        let fmt = Command::Fmt { entry: "a.omn".into(), check: true };
        assert_eq!(parse(&line("fmt --check a.omn --format json")).unwrap(), fmt);
        assert_eq!(parse(&line("fmt --format=json a.omn --check")).unwrap(), fmt);
        assert_eq!(parse(&line("")).unwrap(), Command::Guide { topic: None });
        assert_eq!(
            parse(&line("guide E-KEY")).unwrap(),
            Command::Guide { topic: Some("E-KEY".into()) }
        );
    }

    #[test]
    fn reads_simulation_flags() {
        let simulate = |op, options, paths: &[&str]| Command::Simulate {
            op,
            entry: "a.omn".into(),
            options,
            data: paths.iter().map(|p| data(p).unwrap()).collect(),
            cache: Cache::Off,
            backend: Backend::Soa,
        };
        let root = omen_infer::Options { root: Some("choice".into()), ..Default::default() };
        assert_eq!(
            parse(&line("xray a.omn --root choice")).unwrap(),
            simulate(Op::Xray, root, &[])
        );
        let options = omen_infer::Options {
            as_of: Some("2030-01-01".into()),
            seed: Some("7".into()),
            worlds: Some(100),
            ..Default::default()
        };
        assert_eq!(
            parse(&line(
                "run a.omn --as-of=2030-01-01 --seed 7 --worlds=100 --data d.json --data=H=t.CSV"
            ))
            .unwrap(),
            simulate(Op::Run, options, &["d.json", "H=t.CSV"])
        );
        let replay = omen_infer::Options { replay: Some("om0_x".into()), ..Default::default() };
        assert_eq!(
            parse(&line("test a.omn --replay om0_x")).unwrap(),
            simulate(Op::Test, replay, &[])
        );
    }

    #[test]
    fn data_names_a_hook_before_the_first_equals() {
        let read = |value| data(value).map(|d| (d.hook, d.path, d.table));
        let found = |hook: Option<&str>, path: &str, table| {
            Ok((hook.map(String::from), path.to_string(), table))
        };
        assert_eq!(
            read("plans.Returns=a=b.tsv"),
            found(Some("plans.Returns"), "a=b.tsv", Some("tsv"))
        );
        assert_eq!(read("./a=b.csv"), found(None, "./a=b.csv", Some("csv")));
        assert_eq!(read("data.txt"), found(None, "data.txt", None));
        assert_eq!(read("H=d.json").unwrap_err().code, Code::ERequest);
    }

    #[test]
    fn a_cache_is_asked_for() {
        let cache = |text: &str| match parse(&line(text)).unwrap() {
            Command::Simulate { cache, .. } => cache,
            other => panic!("{other:?}"),
        };
        assert_eq!(cache("test a.omn"), Cache::Off);
        assert_eq!(cache("test a.omn --no-cache"), Cache::Off);
        assert_eq!(cache("run a.omn --as-of 2030-01-01 --cache"), Cache::Home);
        assert_eq!(cache("xray a.omn --cache-dir d"), Cache::Dir("d".into()));
    }

    #[test]
    fn a_backend_is_asked_for() {
        let backend = |text: &str| match parse(&line(text)).unwrap() {
            Command::Simulate { backend, .. } => backend,
            other => panic!("{other:?}"),
        };
        assert_eq!(backend("test a.omn"), Backend::Soa);
        assert_eq!(backend("test a.omn --backend soa"), Backend::Soa);
        assert_eq!(backend("run a.omn --as-of 2030-01-01 --backend=scalar"), Backend::Scalar);
        assert_eq!(backend("xray a.omn --backend jit"), Backend::Jit);
        assert_eq!(backend("test a.omn --jit"), Backend::Jit);
    }

    #[test]
    fn rejects_bad_requests() {
        for text in [
            "chekc a.omn",
            "check",
            "check a.omn b.omn",
            "check a.omn --check",
            "fmt a.omn --format xml",
            "fmt a.omn --format",
            "xray a.omn --root",
            "xray a.omn --worlds 10",
            "xray a.omn --seed 1",
            "xray a.omn --data d.json",
            "xray a.omn --replay om0_x",
            "run a.omn",
            "run a.omn --as-of 2030-02-30",
            "run a.omn --as-of",
            "run a.omn --as-of --seed 1",
            "run a.omn --as-of 2030-01-01 --as-of 2030-01-01",
            "run a.omn --as-of 2030-01-01 --seed -1",
            "run a.omn --as-of 2030-01-01 --seed 18446744073709551616",
            "run a.omn --as-of 2030-01-01 --worlds 0",
            "run a.omn --as-of 2030-01-01 --worlds +5",
            "run a.omn --as-of 2030-01-01 --worlds 10000001",
            "run a.omn --as-of 2030-01-01 --root r",
            "test a.omn --root r",
            "fmt a.omn --check --check",
            "fmt a.omn --check=yes",
            "check a.omn --format json --format json",
            "check a.omn --allow-unused-data",
            "check a.omn --cache",
            "test a.omn --cache --no-cache",
            "test a.omn --cache-dir d --cache",
            "test a.omn --no-cache --cache-dir=d",
            "test a.omn --cache --cache",
            "test a.omn --cache=yes",
            "test a.omn --cache-dir",
            "test a.omn --cache-dir=",
            "check a.omn --backend soa",
            "test a.omn --backend",
            "test a.omn --backend fast",
            "test a.omn --backend soa --backend soa",
            "test a.omn --backend soa --jit",
            "test a.omn --jit=yes",
            "run a.omn --as-of 2030-01-01 --allow-unused-data=yes",
        ] {
            assert_eq!(parse(&line(text)).unwrap_err().code, Code::ERequest, "{text}");
        }
    }
}
