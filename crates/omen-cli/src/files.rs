//! Gathers source files. The project root is the nearest directory at or above
//! the entry that holds an `omen.toml`, or else the entry's own directory, so
//! module names, hook IDs and draw namespaces never depend on the working
//! directory.

use omen_diag::{Code, Diagnostic};
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

/// Marks a project root. Its contents are not read.
const MARKER: &str = "omen.toml";

pub struct Project {
    pub entry: String,
    pub files: BTreeMap<String, String>,
}

type Load<T> = Result<T, Box<Diagnostic>>;

fn failure(message: String, path: &str) -> Box<Diagnostic> {
    Box::new(Diagnostic::new(Code::ERequest, message).context("path", path))
}

/// Reads the entry alone, for formatting.
pub fn entry_only(argument: &str) -> Load<Project> {
    read_entry(argument).map(|(_, project)| project)
}

/// Reads the entry and every file it transitively imports. Imports that do not
/// exist are left out, so the compiler reports them at the import.
pub fn with_imports(argument: &str) -> Load<Project> {
    let (root, mut project) = read_entry(argument)?;
    let mut queue = vec![project.entry.clone()];
    while let Some(path) = queue.pop() {
        for import in omen_hir::direct_imports(&path, &project.files[&path]) {
            if project.files.contains_key(&import) {
                continue;
            }
            if let Some(text) = read_import(&root, &import)? {
                project.files.insert(import.clone(), text);
                queue.push(import);
            }
        }
    }
    Ok(project)
}

fn read_entry(argument: &str) -> Load<(PathBuf, Project)> {
    let missing = || failure(format!("There is no file `{argument}`."), argument);
    let path = Path::new(argument);
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Err(failure(format!("`{argument}` is not a file name."), argument));
    };
    omen_hir::validate_entry(name)?;
    // Links are followed first, so every route to a file gives it one name.
    let path = match std::fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => return Err(missing()),
        Err(error) => return Err(unreadable(argument, &error)),
    };
    let home = path.parent().unwrap_or(Path::new("/"));
    let root = home.ancestors().find(|dir| dir.join(MARKER).is_file()).unwrap_or(home);
    let Some(entry) = relative(root, &path) else {
        return Err(failure(format!("`{argument}` has a name that is not UTF-8."), argument));
    };
    omen_hir::validate_entry(&entry)?;
    let Some(text) = read(&path, argument)? else { return Err(missing()) };
    let files = BTreeMap::from([(entry.clone(), text)]);
    Ok((root.to_path_buf(), Project { entry, files }))
}

/// The path below `root`, with forward slashes.
fn relative(root: &Path, path: &Path) -> Option<String> {
    let parts = path.strip_prefix(root).ok()?.components().map(|part| match part {
        Component::Normal(name) => name.to_str(),
        _ => None,
    });
    Some(parts.collect::<Option<Vec<_>>>()?.join("/"))
}

/// Reads an import. One file must not be reachable under two names, because
/// each name would be a separate module with separate draws.
fn read_import(root: &Path, import: &str) -> Load<Option<String>> {
    let real = match std::fs::canonicalize(root.join(import)) {
        Ok(real) => real,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(unreadable(import, &error)),
    };
    match relative(root, &real) {
        Some(name) if name == import => read(&real, import),
        Some(name) => Err(Box::new(
            failure(format!("`{import}` is another name for `{name}`."), import)
                .context("name", name.clone())
                .help(format!("Import `{name}` instead, with the same spelling.")),
        )),
        None => Err(Box::new(
            failure(format!("`{import}` is a link to a file outside the project."), import).help(
                "Move the file into the project, or put `omen.toml` in a directory above both.",
            ),
        )),
    }
}

fn unreadable(shown: &str, error: &std::io::Error) -> Box<Diagnostic> {
    failure(format!("Cannot read `{shown}`: {}.", error.kind()), shown)
}

/// `None` when the file does not exist.
fn read(path: &Path, shown: &str) -> Load<Option<String>> {
    match std::fs::read(path) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(Some(text)),
            Err(error) => {
                let at = error.utf8_error().valid_up_to();
                Err(Box::new(
                    failure(format!("`{shown}` is not UTF-8 text."), shown)
                        .context("offset", at.to_string()),
                ))
            }
        },
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unreadable(shown, &error)),
    }
}
