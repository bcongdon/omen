//! The repository's own programs, as seeds for mutation and fuzzing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub struct Seed {
    pub entry: String,
    /// The entry and its siblings, which it may import.
    pub files: BTreeMap<String, String>,
}

pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn seeds() -> Vec<Seed> {
    let mut seeds = Vec::new();
    for dir in ["tests/corpus", "tests/decision-theory", "examples"] {
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(root().join(dir)).expect("a test directory") {
            let path = entry.expect("readable").path();
            let name = path.file_name().and_then(|n| n.to_str()).expect("a name").to_string();
            if name.ends_with(".omn") {
                files.insert(name, std::fs::read_to_string(&path).expect("readable"));
            }
        }
        seeds.extend(files.keys().map(|entry| Seed { entry: entry.clone(), files: files.clone() }));
    }
    seeds
}
