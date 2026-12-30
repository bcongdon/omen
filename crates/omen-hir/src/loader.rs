//! Finds every module reachable from the entry and orders the import DAG.

use crate::graph;
use omen_diag::{Code, Diagnostic, SourceFile, SourceMap, Span, closest};
use omen_syntax::ast::{self, ItemKind};
use omen_syntax::parse;
use std::collections::BTreeMap;

pub(crate) struct Loaded {
    /// Dependencies first. The entry is last.
    pub modules: Vec<LoadedModule>,
    pub sources: SourceMap,
    pub diagnostics: Vec<Diagnostic>,
}

pub(crate) struct LoadedModule {
    pub path: String,
    pub name: String,
    pub tree: ast::File,
    /// The file has syntax errors, so missing names may be a consequence.
    pub broken: bool,
    /// One entry per import item, in source order.
    pub imports: Vec<Import>,
}

pub(crate) struct Import {
    /// Index in [`Loaded::modules`], or `None` when the import failed and was
    /// already reported.
    pub target: Option<usize>,
}

/// Checks a request's entry path: relative, normalized and inside the project.
pub fn validate_entry(entry: &str) -> Result<(), Box<Diagnostic>> {
    let problem = if entry.is_empty() {
        "The entry path is empty."
    } else if entry.contains('\\') || entry.starts_with('/') || entry.contains(':') {
        "The entry must be a relative path with forward slashes."
    } else if entry.split('/').any(|part| matches!(part, "" | "." | "..")) {
        "The entry path must be normalized and may not leave the project."
    } else if !entry.ends_with(".omn") || entry.ends_with("/.omn") || entry == ".omn" {
        "Omen files end in `.omn`."
    } else {
        return Ok(());
    };
    Err(Box::new(Diagnostic::new(Code::ERequest, problem).context("entry", entry)))
}

/// Resolves an import string relative to the importing file.
///
/// # Errors
/// Returns a sentence describing why the path is not allowed.
pub fn resolve_import(importer: &str, target: &str) -> Result<String, String> {
    if target.contains('\\') {
        return Err("Import paths use forward slashes.".into());
    }
    if target.starts_with('/') || target.contains(':') {
        return Err(
            "Imports are relative to the importing file. Absolute paths are not allowed.".into()
        );
    }
    if !target.ends_with(".omn") || target.ends_with("/.omn") || target == ".omn" {
        return Err("Imports name a file ending in `.omn`.".into());
    }
    let mut parts: Vec<&str> = importer.split('/').collect();
    parts.pop();
    for part in target.split('/') {
        match part {
            "" => return Err("The import path has an empty component.".into()),
            "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(
                        "This import leaves the project. Its root is the nearest directory with an `omen.toml`, or else the entry file's directory."
                            .into(),
                    );
                }
            }
            part => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

/// Normalized targets imported by one file. Invalid imports are skipped here and
/// reported by [`crate::check`]. Hosts use this to gather files before invoking it.
pub fn direct_imports(path: &str, text: &str) -> Vec<String> {
    parse(&SourceFile::new(path, text))
        .file
        .items
        .iter()
        .filter_map(|item| match &item.kind {
            ItemKind::Import { path: target, .. } => resolve_import(path, &target.value).ok(),
            _ => None,
        })
        .collect()
}

fn module_name(path: &str) -> String {
    path.strip_suffix(".omn").unwrap_or(path).replace('/', ".")
}

/// Loads the entry and everything it imports. The entry must exist in `files`.
pub(crate) fn load(entry: &str, files: &BTreeMap<String, String>) -> Loaded {
    let mut sources = SourceMap::new();
    let mut diagnostics = Vec::new();
    let mut index: BTreeMap<String, usize> = BTreeMap::new();
    let mut found: Vec<LoadedModule> = Vec::new();
    let mut import_spans: Vec<Vec<Span>> = Vec::new();
    let mut names: BTreeMap<String, usize> = BTreeMap::new();

    let mut queue = vec![entry.to_string()];
    index.insert(entry.to_string(), 0);
    let mut next = 0;
    while next < queue.len() {
        let path = queue[next].clone();
        next += 1;
        let source = SourceFile::new(path.clone(), files[&path].clone());
        let parsed = parse(&source);
        let broken = !parsed.diagnostics.is_empty();
        diagnostics.extend(parsed.diagnostics);
        let (mut imports, mut spans) = (Vec::new(), Vec::new());
        for item in &parsed.file.items {
            let ItemKind::Import { path: target, .. } = &item.kind else { continue };
            let error = |message: String, label: &str| {
                Diagnostic::new(Code::EName, message)
                    .at(&source, target.span, label)
                    .context("import", target.value.clone())
            };
            let resolved = match resolve_import(&path, &target.value) {
                Err(reason) => {
                    diagnostics.push(error(reason, "import not allowed"));
                    None
                }
                Ok(resolved) if !files.contains_key(&resolved) => {
                    let near = closest(&resolved, files.keys().map(String::as_str));
                    let mut d =
                        error(format!("There is no file `{resolved}`."), "module not found")
                            .context("resolved", resolved);
                    if !near.is_empty() {
                        d = d
                            .context("candidates", near.join(", "))
                            .help(format!("Did you mean `{}`?", near.join("` or `")));
                    }
                    diagnostics.push(d.help("Import paths are relative to the importing file."));
                    None
                }
                Ok(resolved) => Some(*index.entry(resolved.clone()).or_insert_with(|| {
                    queue.push(resolved);
                    queue.len() - 1
                })),
            };
            imports.push(Import { target: resolved });
            spans.push(target.span);
        }
        let name = module_name(&path);
        if let Some(&other) = names.get(&name) {
            let other: &LoadedModule = &found[other];
            diagnostics.push(
                Diagnostic::new(
                    Code::EName,
                    format!("`{}` and `{path}` would both be module `{name}`.", other.path),
                )
                .at(&source, Span::new(0, 0), "ambiguous module name")
                .context("module", name.clone())
                .help("Rename one file. Hook and symbol IDs replace `/` with `.`."),
            );
        } else {
            names.insert(name.clone(), found.len());
        }
        sources.insert(source);
        found.push(LoadedModule { path, name, tree: parsed.file, broken, imports });
        import_spans.push(spans);
    }

    let edges: Vec<Vec<usize>> =
        found.iter().map(|m| m.imports.iter().filter_map(|i| i.target).collect()).collect();
    let (order, cycles) = graph::visit([0], &edges);
    for cycle in cycles {
        let last = cycle[cycle.len() - 1];
        let mut path: Vec<&str> = cycle.iter().map(|i| found[*i].path.as_str()).collect();
        path.push(path[0]);
        let path = path.join(" -> ");
        let hop = |from: usize, to: usize| {
            let at = found[from].imports.iter().position(|i| i.target == Some(to)).unwrap_or(0);
            (sources.get(&found[from].path).expect("loaded"), import_spans[from][at])
        };
        let (file, span) = hop(last, cycle[0]);
        let mut d = Diagnostic::new(Code::EName, format!("Imports form a cycle: {path}."))
            .at(file, span, "closes the cycle")
            .context("path", path.clone())
            .help("Move what both modules need into a third module that imports neither.");
        for pair in cycle.windows(2) {
            let (file, span) = hop(pair[0], pair[1]);
            d = d.related(file, span, "imports the next module");
        }
        diagnostics.push(d);
        // Members across the broken edge would only repeat the problem.
        for import in &mut found[last].imports {
            if import.target == Some(cycle[0]) {
                import.target = None;
            }
        }
    }

    // Renumber so that dependencies come first.
    let mut position = vec![0; found.len()];
    for (new, old) in order.iter().enumerate() {
        position[*old] = new;
    }
    for module in &mut found {
        for import in &mut module.imports {
            import.target = import.target.map(|old| position[old]);
        }
    }
    let mut slots: Vec<Option<LoadedModule>> = found.into_iter().map(Some).collect();
    let modules = order.iter().map(|old| slots[*old].take().expect("visited once")).collect();
    Loaded { modules, sources, diagnostics }
}
