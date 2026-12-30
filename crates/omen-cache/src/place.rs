//! Checks that a directory and its files belong to the user alone.

use crate::{Open, refused};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod own {
    use super::*;
    use std::fs::{DirBuilder, Metadata, OpenOptions};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};

    fn private(path: &Path, found: &Metadata, mode: &str) -> Open<()> {
        // SAFETY: it takes nothing, returns a number and cannot fail.
        let user = unsafe { libc::geteuid() };
        if found.uid() != user {
            return Err(refused(format!("`{}` belongs to someone else", path.display())));
        }
        if found.mode() & 0o077 != 0 {
            let shown = path.display();
            return Err(refused(format!("others may use `{shown}`: run `chmod {mode} {shown}`")));
        }
        Ok(())
    }

    /// Makes the directory if there is none, and gives its real path.
    pub fn directory(dir: &Path) -> Open<PathBuf> {
        let failed = |error: std::io::Error| {
            refused(format!("cannot use `{}`: {}", dir.display(), error.kind()))
        };
        let look = || std::fs::symlink_metadata(dir);
        let found = match look() {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                if let Some(parent) = dir.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent).map_err(failed)?;
                }
                match DirBuilder::new().mode(0o700).create(dir) {
                    Err(error) if error.kind() != ErrorKind::AlreadyExists => Err(error),
                    _ => look(),
                }
            }
            found => found,
        };
        let found = found.map_err(failed)?;
        if !found.is_dir() {
            return Err(refused(format!("`{}` is not a directory", dir.display())));
        }
        private(dir, &found, "700")?;
        std::fs::canonicalize(dir).map_err(failed)
    }

    /// Makes the file if there is none. SQLite gives its companions the same mode.
    pub fn file(path: &Path) -> Open<()> {
        let failed = |error: std::io::Error| {
            refused(format!("cannot use `{}`: {}", path.display(), error.kind()))
        };
        let made = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path);
        match made {
            Err(error) if error.kind() != ErrorKind::AlreadyExists => return Err(failed(error)),
            _ => {}
        }
        for end in ["", "-wal", "-shm", "-journal"] {
            let mut name = path.as_os_str().to_owned();
            name.push(end);
            let near = Path::new(&name);
            let found = match std::fs::symlink_metadata(near) {
                Err(error) if error.kind() == ErrorKind::NotFound && !end.is_empty() => continue,
                found => found.map_err(failed)?,
            };
            if !found.is_file() || found.nlink() > 1 {
                return Err(refused(format!("`{}` is not a plain file", near.display())));
            }
            private(near, &found, "600")?;
        }
        Ok(())
    }
}

#[cfg(not(unix))]
mod own {
    use super::*;

    pub fn directory(_: &Path) -> Open<PathBuf> {
        Err(refused("this system cannot say who else may read a file"))
    }

    pub fn file(_: &Path) -> Open<()> {
        Ok(())
    }
}

pub use own::{directory, file};
