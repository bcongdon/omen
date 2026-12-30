//! Names this build of the engine by its sources, lockfile, compiler and
//! profile. Stored results serve only the build that made them. Without a
//! digest the store stays closed.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Crates whose code decides what a stored result holds.
const SEMANTIC: [&str; 8] = [
    "omen-cache",
    "omen-diag",
    "omen-syntax",
    "omen-hir",
    "omen-types",
    "omen-mir",
    "omen-vm",
    "omen-infer",
];

fn main() {
    println!("cargo::rustc-env=OMEN_BUILD={}", digest().unwrap_or_default());
}

fn digest() -> Option<String> {
    let own = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR")?);
    let crates = own.parent()?;
    let mut hash = blake3::Hasher::new();
    let mut add = |name: &str, bytes: &[u8]| {
        for part in [name.as_bytes(), bytes] {
            hash.update(&(part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    };
    for name in SEMANTIC {
        let mut files = vec![crates.join(name).join("Cargo.toml")];
        gather(&crates.join(name).join("src"), &mut files)?;
        files.sort();
        for file in files {
            println!("cargo::rerun-if-changed={}", file.display());
            let shown = file.strip_prefix(crates).ok()?.to_str()?.replace('\\', "/");
            add(&shown, &std::fs::read(&file).ok()?);
        }
    }
    for name in ["Cargo.toml", "Cargo.lock"] {
        let file = crates.parent()?.join(name);
        println!("cargo::rerun-if-changed={}", file.display());
        add(name, &std::fs::read(&file).ok()?);
    }
    let compiler = Command::new(std::env::var_os("RUSTC")?).arg("-vV").output().ok()?;
    add("rustc", compiler.status.success().then_some(&compiler.stdout)?);
    for name in ["TARGET", "PROFILE", "OPT_LEVEL", "DEBUG", "CARGO_ENCODED_RUSTFLAGS"] {
        add(name, std::env::var(name).unwrap_or_default().as_bytes());
    }
    Some(hash.finalize().to_hex().to_string())
}

fn gather(dir: &Path, files: &mut Vec<PathBuf>) -> Option<()> {
    println!("cargo::rerun-if-changed={}", dir.display());
    for entry in std::fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path.is_dir() {
            gather(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Some(())
}
