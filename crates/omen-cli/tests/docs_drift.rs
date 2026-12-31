//! What the documentation shows is what Omen does.
//!
//! An HTML comment on the line above a fence says how to test it. Parts are
//! separated by ` | `:
//!
//! ```text
//! <!-- omen-test: name stall.omn -->        saves the block for later commands on the page
//! <!-- omen-test: file examples/x.omn -->   the block is that file
//! <!-- omen-test: test -->                  its own checks pass
//! <!-- omen-test: run --as-of 2030-01-01 | expect: total: mean 3 -->
//! <!-- omen-test: reject E-UNIT: report bad = a + b; -->    fails once this is appended
//! <!-- omen-test: error E-UNIT -->          fails with this code and no other
//! <!-- omen-test: fragment -->              only has to parse
//! <!-- omen-test: mutate FILE | replace: A | with: B -->    a `text` block with the errors
//! <!-- omen-test: says omen run FILE | expect: TEXT -->     no fence: for numbers in prose
//! <!-- omen-test: rust -->                  skip a genuine Rust block
//! ```
//!
//! With no comment a `rust` (or `omn`) block must check cleanly and be formatted, and a
//! `text` block that begins `$ omen` must be the start of what that prints, where
//! a line of `...` skips lines. A block that looks like output and says nothing fails.
//!
//! `OMEN_DOC=docs/guide cargo test -p omen-cli --test docs_drift` picks pages by path.

use omen_diag::Code;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn read(path: &str) -> String {
    std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn omen(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_omen")).args(args).current_dir(root()).output().unwrap()
}

/// Stdout, then stderr.
fn printed(output: &Output) -> String {
    [&output.stdout[..], &output.stderr].map(String::from_utf8_lossy).concat()
}

/// Fails with every problem at once.
#[track_caller]
fn report(problems: Vec<String>) {
    assert!(problems.is_empty(), "{} problems\n\n{}\n", problems.len(), problems.join("\n\n"));
}

// ---- pages ----------------------------------------------------------------

/// Paths of files under the root, with `/`, skipping what git or a vendor owns.
fn walk(keep: impl Fn(&str) -> bool) -> Vec<String> {
    const SKIP: [&str; 5] = ["target", "node_modules", "vendor", "artifacts", "corpus"];
    let (root, mut found) = (root(), Vec::new());
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap().map(Result::unwrap) {
            let name = entry.file_name().into_string().unwrap();
            let kind = entry.file_type().unwrap();
            let path = entry.path().strip_prefix(&root).unwrap().to_str().unwrap().to_string();
            if kind.is_dir() {
                // `tests/corpus` holds models. A fuzzer's `corpus` does not.
                let skipped = SKIP.contains(&name.as_str()) && path != "tests/corpus";
                if !name.starts_with('.') && !skipped {
                    folders.push(entry.path());
                }
            } else if kind.is_file() && keep(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// Every Markdown page, or those `OMEN_DOC` names.
fn pages() -> Vec<String> {
    let wanted = std::env::var("OMEN_DOC").unwrap_or_default();
    // Feedback from a reader of a model page is not documentation.
    let found = walk(|p| p.ends_with(".md") && !p.ends_with(".feedback.md") && p.contains(&wanted));
    assert!(!found.is_empty(), "OMEN_DOC={wanted} names no page");
    found
}

/// Specifications and decision records quote fragments, some of them history. Guide
/// cards are tested by `guide_examples_mean_what_they_say` in `omen-mir`.
fn shows_programs(page: &str) -> bool {
    !["docs/spec/", "docs/adr/", "crates/omen-diag/guide/"].iter().any(|p| page.starts_with(p))
}

struct Block {
    lang: String,
    directive: Option<String>,
    text: String,
    line: usize,
}

struct Page {
    blocks: Vec<Block>,
    /// `says` directives, which stand alone, by line.
    says: Vec<(usize, String)>,
    /// The page without its fences and comments, line by line.
    prose: Vec<String>,
}

fn directive(line: &str) -> Option<&str> {
    line.trim().strip_prefix("<!-- omen-test:")?.strip_suffix("-->").map(str::trim)
}

fn parse(name: &str) -> Page {
    let text = read(name);
    let mut page = Page { blocks: Vec::new(), says: Vec::new(), prose: Vec::new() };
    let mut waiting: Option<(usize, String)> = None;
    let mut lines = text.lines().enumerate();
    while let Some((at, line)) = lines.next() {
        let open = line.trim_start();
        let indent = line.len() - open.len();
        let marks = open.chars().take_while(|c| *c == '`').count();
        let waves = open.chars().take_while(|c| *c == '~').count();
        let long = marks.max(waves);
        if long < 3 {
            page.prose.push(if line.starts_with("<!--") { "" } else { line }.to_string());
            if let Some((from, lost)) = &waiting {
                panic!("{name}:{from}: `{lost}` is not directly above a block");
            }
            if let Some(found) = directive(line) {
                match found.strip_prefix("says ") {
                    Some(rest) => page.says.push((at + 1, rest.to_string())),
                    None => waiting = Some((at + 1, found.to_string())),
                }
            } else {
                assert!(!line.contains("omen-test:") || line.contains('`'), "{name}:{}", at + 1);
            }
            continue;
        }
        page.prose.push(String::new());
        let (fence, lang) = open.split_at(long);
        let mut body = String::new();
        loop {
            let (_, line) =
                lines.next().unwrap_or_else(|| panic!("{name}:{}: block never ends", at + 1));
            page.prose.push(String::new());
            if line.trim() == fence {
                break;
            }
            // A block inside a list is indented with it.
            body += line.get(indent..).unwrap_or("");
            body.push('\n');
        }
        page.blocks.push(Block {
            lang: lang.trim().to_string(),
            directive: waiting.take().map(|(_, d)| d),
            text: body,
            line: at + 1,
        });
    }
    assert!(waiting.is_none(), "{name}: a directive at the end of the page");
    page
}

/// `code` in prose.
fn inline_code(line: &str) -> impl Iterator<Item = &str> {
    line.split('`').skip(1).step_by(2)
}

// ---- running the examples --------------------------------------------------

struct Runner {
    page: String,
    dir: PathBuf,
    /// Blocks saved by name.
    named: BTreeSet<String>,
    problems: Vec<String>,
}

impl Runner {
    fn new(page: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("docs").join(page.replace('/', "-"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Runner { page: page.into(), dir, named: BTreeSet::new(), problems: Vec::new() }
    }

    fn problem(&mut self, line: usize, what: impl std::fmt::Display) {
        self.problems.push(format!("{}:{line}: {what}", self.page));
    }

    fn save(&self, name: &str, text: &str) -> String {
        let path = self.dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_string()
    }

    /// Runs `omen ...` as the page writes it. A saved name stands for its block.
    fn command(&self, line: &str) -> Output {
        let line = line.split(" #").next().unwrap();
        let args: Vec<String> = line
            .split_whitespace()
            .skip(1)
            .map(|arg| {
                let (hook, file) = match arg.split_once('=') {
                    Some((hook, file)) if self.named.contains(file) => (format!("{hook}="), file),
                    _ => (String::new(), arg),
                };
                match self.named.contains(file) {
                    true => format!("{hook}{}", self.dir.join(file).display()),
                    false => arg.to_string(),
                }
            })
            .collect();
        omen(&args.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// Codes of the errors in a file, and everything `check` printed.
    fn errors(&self, path: &str) -> (Vec<String>, String) {
        let output = omen(&["check", path, "--format", "json"]);
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let codes = response["diagnostics"].as_array().unwrap().iter();
        let codes = codes.filter(|d| d["severity"] == "error");
        let codes = codes.map(|d| d["code"].as_str().unwrap().to_string()).collect();
        (codes, printed(&omen(&["check", path])))
    }

    fn program(&mut self, block: &Block, index: usize) {
        let mut name = format!("block{index}.omn");
        let (mut runs, mut expects, mut rejects) = (Vec::new(), Vec::new(), Vec::new());
        let (mut error, mut test, mut fragment) = (None, false, false);
        for part in block.directive.iter().flat_map(|d| d.split(" | ")) {
            let (verb, rest) = part.split_once(' ').unwrap_or((part, ""));
            match verb {
                "name" => name = rest.to_string(),
                "file" if read(rest) != block.text => {
                    return self.problem(block.line, format!("differs from {rest}"));
                }
                "file" => {}
                "test" => test = true,
                "fragment" => fragment = true,
                "error" => error = Some(rest.to_string()),
                "run" => runs.push(rest),
                "expect:" => expects.push(rest),
                "reject" => rejects.push(rest.split_once(": ").expect("reject CODE: item")),
                _ => return self.problem(block.line, format!("no directive `{part}`")),
            }
        }
        let path = self.save(&name, &block.text);
        self.named.insert(name);
        let formatted = omen(&["fmt", &path, "--check"]);
        if !formatted.status.success() {
            let right = omen(&["fmt", &path, "--format", "json"]).stdout;
            let right: Value = serde_json::from_slice(&right).unwrap();
            let right = right["text"].as_str().unwrap_or_default();
            return self.problem(
                block.line,
                format!("not in canonical form\n{}\n{right}", printed(&formatted)),
            );
        }
        if fragment {
            return;
        }
        let (codes, shown) = self.errors(&path);
        let right = match &error {
            Some(code) => !codes.is_empty() && codes.iter().all(|c| c == code),
            None => codes.is_empty(),
        };
        if !right {
            let wanted = error.as_deref().unwrap_or("no error");
            return self.problem(block.line, format!("expected {wanted}, got {codes:?}\n{shown}"));
        }
        for (code, item) in rejects {
            let path = self.save("rejected.omn", &format!("{}{item}\n", block.text));
            let (codes, shown) = self.errors(&path);
            if codes.is_empty() || codes.iter().any(|c| c != code) {
                self.problem(block.line, format!("`{item}` gives {codes:?}\n{shown}"));
            }
        }
        if test {
            let output = omen(&["test", &path]);
            if !output.status.success() {
                self.problem(block.line, printed(&output));
            }
        }
        if runs.is_empty() && !expects.is_empty() {
            self.problem(block.line, "`expect` needs a `run`");
        }
        for run in runs {
            let args: Vec<&str> = ["run", &path].into_iter().chain(run.split(' ')).collect();
            let output = omen(&args);
            let shown = printed(&output);
            let missing = expects.iter().find(|text| !shown.contains(*text));
            if !output.status.success() || missing.is_some() {
                self.problem(block.line, format!("missing {missing:?}\n{shown}"));
            }
        }
    }

    fn output(&mut self, block: &Block) {
        if let Some(rest) = block.directive.as_deref().and_then(|d| d.strip_prefix("mutate ")) {
            let parts: Vec<&str> = rest.split(" | ").collect();
            let &[file, old, new] = parts.as_slice() else { panic!("mutate FILE, replace, with") };
            let old = old.strip_prefix("replace: ").expect("replace: ");
            let new = new.strip_prefix("with: ").expect("with: ");
            let source = if self.named.contains(file) {
                std::fs::read_to_string(self.dir.join(file))
            } else {
                Ok(read(file))
            };
            let source = source.unwrap();
            assert_eq!(source.matches(old).count(), 1, "`{old}` in {file}");
            let name = format!("mutated/{}", file.rsplit('/').next().unwrap());
            let path = self.save(&name, &source.replace(old, new));
            let real = printed(&omen(&["check", &path]));
            // Warnings may come first.
            if !real.trim_end().ends_with(block.text.trim_end()) {
                self.problem(block.line, format!("`omen check` really prints\n{real}"));
            }
            return;
        }
        let looks_real = ["omen run", "omen test", "omen xray", "error[", "warning[", "$ "];
        if !block.text.starts_with("$ omen ") {
            if block.directive.is_some() {
                self.problem(block.line, "a `text` block takes `mutate`, or begins `$ omen`");
            } else if block.text.lines().any(|l| looks_real.iter().any(|s| l.starts_with(s))) {
                self.problem(block.line, "output that nothing checks: begin it with `$ omen ...`");
            }
            return;
        }
        for shown in block.text.split("$ omen ").skip(1) {
            let (command, wanted) = shown.split_once('\n').unwrap();
            let real = printed(&self.command(&format!("omen {command}")));
            if let Err(line) = begins_like(&real, wanted) {
                self.problem(block.line, format!("`omen {command}` has no `{line}` there\n{real}"));
            }
        }
    }
}

/// Whether `real` starts with `shown`, where a line of `...` skips any number of lines.
/// Otherwise the first shown line of the part that is not there.
fn begins_like<'a>(real: &str, shown: &'a str) -> Result<(), &'a str> {
    let real: Vec<&str> = real.lines().map(str::trim_end).collect();
    let shown: Vec<&str> = shown.trim_end().lines().map(str::trim_end).collect();
    let mut from = 0;
    for (index, part) in shown.split(|line| *line == "...").enumerate() {
        if part.is_empty() {
            continue;
        }
        let at = match index {
            0 => real.starts_with(part).then_some(0),
            _ => real[from..].windows(part.len()).position(|w| w == part),
        };
        from += at.ok_or(part[0])? + part.len();
    }
    Ok(())
}

/// Tests every block on a page. Returns the number of programs and outputs.
fn run_page(name: &str, problems: &mut Vec<String>) -> (usize, usize) {
    let page = parse(name);
    let mut runner = Runner::new(name);
    let (mut programs, mut outputs) = (0, 0);
    for (index, block) in page.blocks.iter().enumerate() {
        match (block.lang.as_str(), block.directive.as_deref()) {
            ("rust", Some("rust")) => {}
            ("rust", _) => {
                programs += 1;
                runner.program(block, index);
            }
            ("omn", _) => {
                if name == "README.md"
                    || name.starts_with("docs/guide/")
                    || name == "skills/omen/SKILL.md"
                {
                    runner.problem(block.line, "use a `rust` fence for GitHub syntax highlighting");
                }
                programs += 1;
                runner.program(block, index);
            }
            ("text", _) => {
                outputs +=
                    usize::from(block.directive.is_some() || block.text.starts_with("$ omen"));
                runner.output(block);
            }
            (lang, _) if lang.starts_with("omn") => {
                runner.problem(block.line, format!("`{lang}`: say it in an omen-test comment"));
            }
            (_, None) => {}
            (_, Some(directive)) => match directive.strip_prefix("name ") {
                Some(file) => {
                    runner.save(file, &block.text);
                    runner.named.insert(file.to_string());
                }
                None => runner.problem(block.line, format!("no directive `{directive}` here")),
            },
        }
    }
    for (line, says) in &page.says {
        let mut parts = says.split(" | ");
        let output = runner.command(parts.next().unwrap());
        let shown = printed(&output);
        let texts: Vec<&str> =
            parts.map(|p| p.strip_prefix("expect: ").expect("expect:")).collect();
        assert!(!texts.is_empty(), "{name}:{line}: nothing expected");
        if let Some(missing) = texts.iter().find(|text| !shown.contains(*text)) {
            runner.problem(*line, format!("no `{missing}` in\n{shown}"));
        }
    }
    problems.append(&mut runner.problems);
    (programs, outputs)
}

/// The README shows real programs and what the commands really print.
#[test]
fn the_readme_is_true() {
    let mut problems = Vec::new();
    let (programs, outputs) = run_page("README.md", &mut problems);
    report(problems);
    // The parser of the page did not lose them.
    assert!(programs >= 4 && outputs >= 5, "{programs} programs, {outputs} outputs");
}

#[test]
fn examples_in_the_docs_are_true() {
    let pages: Vec<String> =
        pages().into_iter().filter(|p| shows_programs(p) && p != "README.md").collect();
    let problems = std::thread::scope(|scope| {
        let threads: Vec<_> = pages
            .iter()
            .map(|page| {
                scope.spawn(move || {
                    let mut problems = Vec::new();
                    run_page(page, &mut problems);
                    problems
                })
            })
            .collect();
        threads.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    report(problems);
}

#[test]
fn skipped_lines_are_marked() {
    let real = "a\nb\nc\nd\n";
    for shown in ["a\nb", "a\n...\nc\nd", "...\nb\n...\nd", "a\n...\n"] {
        assert_eq!(begins_like(real, shown), Ok(()), "{shown}");
    }
    for shown in ["b", "a\nc", "a\n...\nd\n...\nb", "...\nb\nd"] {
        assert!(begins_like(real, shown).is_err(), "{shown}");
    }
}

// ---- links and indexes -----------------------------------------------------

/// Targets of links and images, with the line of each.
fn links(page: &Page) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (at, line) in page.prose.iter().enumerate() {
        // Code is not a link, but a link's text may be code.
        let bare: String = line.split('`').step_by(2).collect::<Vec<_>>().join("");
        for (open, close) in [("](", ')'), ("href=\"", '"'), ("src=\"", '"')] {
            for rest in bare.split(open).skip(1) {
                let target = rest.split(close).next().unwrap();
                found.push((at + 1, target.trim_matches(['<', '>']).to_string()));
            }
        }
    }
    found
}

/// The anchors GitHub gives a page's headings.
fn anchors(page: &Page) -> BTreeSet<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let headings = page.prose.iter().filter(|l| {
        let level = l.chars().take_while(|c| *c == '#').count();
        (1..=6).contains(&level) && l[level..].starts_with(' ')
    });
    let mut found = BTreeSet::new();
    for heading in headings {
        // A link in a heading counts as its text.
        let mut text = heading.trim_start_matches('#').trim().to_string();
        while let Some(at) = text.find("](") {
            let end = text[at..].find(')').map_or(text.len(), |e| at + e + 1);
            text.replace_range(at..end, "");
        }
        let kept = text.to_lowercase();
        let kept = kept.chars().filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
        let slug = kept.collect::<String>().replace(' ', "-");
        let count = seen.entry(slug.clone()).or_default();
        found.insert(if *count == 0 { slug } else { format!("{slug}-{count}") });
        *count += 1;
    }
    found
}

/// A link's path from the root, without `.` and `..`.
fn resolve(page: &str, target: &str) -> String {
    let mut parts: Vec<&str> = page.split('/').collect();
    parts.pop();
    for part in Path::new(target).components() {
        match part {
            Component::ParentDir => {
                assert!(parts.pop().is_some(), "{page}: {target} leaves the repository");
            }
            Component::Normal(name) => parts.push(name.to_str().unwrap()),
            _ => {}
        }
    }
    parts.join("/")
}

/// Exists with exactly this spelling, also where the disk ignores case.
fn exists(path: &str) -> bool {
    let mut at = root();
    path.split('/').filter(|p| !p.is_empty()).all(|part| {
        let listed = std::fs::read_dir(&at)
            .is_ok_and(|entries| entries.flatten().any(|e| e.file_name() == *part));
        at.push(part);
        listed
    })
}

#[test]
fn links_lead_somewhere() {
    let mut problems = Vec::new();
    for name in pages() {
        let page = parse(&name);
        for (line, target) in links(&page) {
            if ["https://", "http://", "mailto:"].iter().any(|s| target.starts_with(s)) {
                continue;
            }
            let (path, anchor) = target.split_once('#').unwrap_or((&target, ""));
            let path = if path.is_empty() { name.clone() } else { resolve(&name, path) };
            if !exists(&path) {
                problems.push(format!("{name}:{line}: {target} does not exist"));
            } else if !anchor.is_empty()
                && !(path.ends_with(".md") && anchors(&parse(&path)).contains(anchor))
            {
                problems.push(format!("{name}:{line}: {target} has no such heading"));
            }
        }
    }
    report(problems);
}

#[test]
fn every_page_and_example_is_listed() {
    let linked = |index: &str| -> BTreeSet<String> {
        links(&parse(index))
            .into_iter()
            .filter(|(_, target)| !target.contains("://"))
            .map(|(_, target)| resolve(index, target.split('#').next().unwrap()))
            .collect()
    };
    let (hub, guide) = (linked("docs/README.md"), linked("docs/guide/README.md"));
    let mut problems = Vec::new();
    for page in walk(|p| p.starts_with("docs/") && p.ends_with(".md") && p != "docs/README.md") {
        if !hub.contains(&page) && !guide.contains(&page) {
            problems.push(format!("{page} is in neither docs/README.md nor docs/guide/README.md"));
        }
    }
    for page in walk(|p| p.starts_with("docs/guide/") && p != "docs/guide/README.md") {
        if !guide.contains(&page) {
            problems.push(format!("{page} is not in docs/guide/README.md"));
        }
    }
    let (examples, readme) = (linked("examples/README.md"), linked("README.md"));
    for file in walk(|p| p.starts_with("examples/") && !p.ends_with(".md")) {
        if !examples.contains(&file) {
            problems.push(format!("{file} is not in examples/README.md"));
        }
        if file.ends_with(".omn") && !readme.contains(&file) {
            problems.push(format!("{file} is not in README.md"));
        }
    }
    report(problems);
}

/// A line number is wrong after the next edit. Name the module instead.
#[test]
fn no_page_cites_a_line_number() {
    let mut problems = Vec::new();
    for name in pages() {
        for (at, line) in parse(&name).prose.iter().enumerate() {
            let cites = |word: &str| {
                [".rs:", ".js:", ".mjs:", ".omn:", ".md:", ".rs#L", ".js#L", ".md#L"]
                    .iter()
                    .filter_map(|end| word.split_once(end))
                    .any(|(_, rest)| rest.starts_with(|c: char| c.is_ascii_digit()))
            };
            if line.split_whitespace().any(cites) {
                problems.push(format!("{name}:{}: {line}", at + 1));
            }
        }
    }
    report(problems);
}

/// Old milestone tags and draft banners stay retired once removed.
#[test]
fn no_retired_tags_in_docs() {
    const RETIRED: [&str; 4] = ["v0-core", "v1-solver", "v2-research", "Draft for edition 0"];
    let mut problems = Vec::new();
    for name in pages() {
        for (at, line) in read(&name).lines().enumerate() {
            for tag in RETIRED {
                if line.contains(tag) {
                    problems.push(format!("{name}:{}: retired tag `{tag}`", at + 1));
                }
            }
        }
    }
    report(problems);
}

// ---- size ------------------------------------------------------------------

#[test]
fn pages_stay_within_their_budgets() {
    let table = read("docs/docs-budget.tsv");
    let mut limits = BTreeMap::new();
    for row in table.lines().filter(|l| !l.starts_with('#') && !l.is_empty()) {
        let (path, bytes) = row.split_once('\t').expect("path, tab, bytes");
        let bytes: usize = bytes.parse().unwrap();
        assert!(limits.insert(path, bytes).is_none(), "{path} is listed twice");
    }
    let mut problems = Vec::new();
    let mut used = BTreeSet::new();
    for page in walk(|p| p.ends_with(".md") && !p.ends_with(".feedback.md")) {
        let folder = page.rsplit_once('/').map_or("", |(folder, _)| folder);
        let shared = format!("{folder}/*.md");
        let row = [page.as_str(), &shared].into_iter().find(|row| limits.contains_key(row));
        let Some(row) = row else {
            // Specifications and decision records are as long as they need to be.
            let free = ["docs/spec", "docs/adr"].contains(&folder)
                || ["OPEN_QUESTIONS.md", "ui/README.md"].contains(&page.as_str());
            if !free {
                problems.push(format!("{page} has no row in docs/docs-budget.tsv"));
            }
            continue;
        };
        let size = read(&page).len();
        if size > limits[row] {
            problems.push(format!("{page} is {size} bytes of {}. Cut or split it.", limits[row]));
        }
        used.insert(row.to_string());
    }
    for path in limits.keys().filter(|path| !used.contains(**path)) {
        problems.push(format!("docs/docs-budget.tsv names {path}, which is not there"));
    }
    report(problems);
}

// ---- commands, flags and codes ---------------------------------------------

/// The flags of each command, as the binary itself lists them.
fn live_flags() -> BTreeMap<String, BTreeSet<String>> {
    let context = |args: &[&str], key: &str| -> BTreeSet<String> {
        let output = omen(&[args, &["--format", "json"]].concat());
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let listed = response["diagnostics"][0]["context"][key].as_str().unwrap();
        listed.split(", ").map(str::to_string).collect()
    };
    let commands = context(&["nonsense"], "commands");
    assert!(commands.len() >= 6, "{commands:?}");
    let flags = |c: &String| context(&[c, "x", "--nonsense"], "flags");
    commands.iter().map(|c| (c.clone(), flags(c))).collect()
}

/// `--flag`, without the brackets, value or punctuation around it.
fn flag(word: &str) -> Option<&str> {
    let word = word.trim_start_matches(['[', '(', '"']);
    let name = word.strip_prefix("--")?;
    let end = name.find(|c: char| !c.is_ascii_lowercase() && c != '-').unwrap_or(name.len());
    (end > 0).then(|| &word[..end + 2])
}

#[test]
fn commands_and_flags_exist() {
    let live = live_flags();
    let every: BTreeSet<&str> = live.values().flatten().map(String::as_str).collect();
    // Flags of `cargo`, `tree-sitter` and `ui/serve.mjs` that prose names alone.
    let others =
        ["--port", "--wait", "--workspace", "--all-targets", "--features", "--target", "--version"];
    let mut problems = Vec::new();
    let mut mentioned: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    // Decision records may name what was proposed and never built.
    for name in pages().into_iter().filter(|p| !p.starts_with("docs/adr/")) {
        let page = parse(&name);
        let shell = page.blocks.iter().filter(|b| matches!(b.lang.as_str(), "sh" | "text"));
        let mut lines: Vec<(usize, String)> = Vec::new();
        for block in shell {
            let rows = block.text.lines().enumerate();
            lines.extend(rows.map(|(at, row)| (block.line + at + 1, row.to_string())));
        }
        for (at, line) in page.prose.iter().enumerate() {
            lines.extend(inline_code(line).map(|code| (at + 1, code.to_string())));
        }
        for (at, line) in lines {
            let line = line.split(" #").next().unwrap().trim_start_matches("$ ");
            let mut words = line.split_whitespace();
            let first = words.next().unwrap_or_default();
            if first == "omen" {
                let Some(command) = words.next().filter(|w| !w.starts_with("--")) else { continue };
                // The first line of a report is `omen run  as of ...`.
                if line.starts_with(&format!("omen {command}  ")) {
                    continue;
                }
                let Some(flags) = live.get(command) else {
                    problems.push(format!("{name}:{at}: `omen {command}` is not a command"));
                    continue;
                };
                for flag in words.filter_map(flag) {
                    if !flags.contains(flag) {
                        problems.push(format!("{name}:{at}: `omen {command}` has no `{flag}`"));
                    }
                }
                mentioned.entry(name.clone()).or_default().insert(command.to_string());
            } else if let Some(alone) = flag(first)
                && !every.contains(alone)
                && !others.contains(&alone)
            {
                problems.push(format!("{name}:{at}: no command has `{alone}`"));
            }
            for flag in line.split_whitespace().filter_map(flag) {
                mentioned.entry(name.clone()).or_default().insert(flag.to_string());
            }
        }
    }
    // These two promise the whole command line.
    for page in ["skills/omen/SKILL.md", "docs/defaults.md"] {
        let Some(found) = mentioned.get(page) else { continue };
        let commands = live.keys().map(String::as_str).filter(|_| page.starts_with("skills"));
        // Defaults need not say how to replay, pick a root or check formatting.
        let optional = ["--replay", "--root", "--check", "--format"];
        let flags = every.iter().copied();
        let flags = flags.filter(|f| page.starts_with("skills") || !optional.contains(f));
        for word in commands.chain(flags).filter(|word| !found.contains(*word)) {
            problems.push(format!("{page} does not mention `{word}`"));
        }
    }
    report(problems);
}

#[test]
fn codes_exist() {
    let mut problems = Vec::new();
    for name in pages() {
        for (at, line) in read(&name).lines().enumerate() {
            let word = |c: char| !c.is_ascii_uppercase() && c != '-';
            for found in line.split(word).filter(|w| w.starts_with("E-") || w.starts_with("W-")) {
                let code = found.trim_end_matches('-');
                if code.len() > 2 && Code::parse(code).is_none() {
                    problems.push(format!("{name}:{}: {code} is not a code", at + 1));
                }
            }
        }
    }
    let registry = read("docs/spec/DIAGNOSTICS.md");
    for code in Code::ALL.iter().map(|c| c.as_str()).filter(|c| !registry.contains(c)) {
        problems.push(format!("docs/spec/DIAGNOSTICS.md does not list {code}"));
    }
    report(problems);
}

// ---- editors ---------------------------------------------------------------

/// `tree-sitter` itself runs in CI. This keeps its files in step with the parser.
#[test]
fn editors_know_every_keyword() {
    let mut problems = Vec::new();
    for file in ["grammar.js", "queries/highlights.scm"] {
        let text = read(&format!("editors/tree-sitter/{file}"));
        for word in omen_syntax::ITEM_WORDS.iter().chain(omen_syntax::RESERVED) {
            if !text.contains(&format!("'{word}'")) && !text.contains(&format!("\"{word}\"")) {
                problems.push(format!("editors/tree-sitter/{file} does not name `{word}`"));
            }
        }
    }
    report(problems);
}

/// Zed and Neovim read their own copies, since links break in archives.
#[test]
fn editor_queries_are_copies() {
    let mut copies = 0;
    let mut problems = Vec::new();
    for file in walk(|p| p.starts_with("editors/") && p.ends_with(".scm")) {
        let source = format!("editors/tree-sitter/queries/{}", file.rsplit('/').next().unwrap());
        if file == source || !exists(&source) {
            continue;
        }
        copies += 1;
        if read(&file) != read(&source) {
            problems.push(format!("cp {source} {file}"));
        }
    }
    report(problems);
    assert!(copies >= 2, "{copies} copies");
}
