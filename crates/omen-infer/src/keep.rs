//! Keeps checked modules between runs.

use crate::Files;
use omen_mir::{Checked, Location, Module};
use omen_vm::codec::{Reader, put_count, put_text, put_u64};
use omen_vm::reuse::{Kind, Store, manifest};

/// [`omen_mir::check`], with lowering answered from the store. The program is
/// parsed and typed again, and a stored module is verified again, so a bad entry
/// can only cost time.
pub fn check(entry: &str, files: &Files, store: &dyn Store) -> Checked {
    let mut key = manifest(store, Kind::Module);
    put_text(entry, &mut key);
    put_count(files.len(), &mut key);
    for (path, text) in files {
        put_text(path, &mut key);
        key.extend_from_slice(blake3::hash(text.as_bytes()).as_bytes());
    }
    let known = store.load(Kind::Module, &key).and_then(|bytes| read(&bytes));
    let missed = known.is_none();
    let checked = omen_mir::check_with(entry, files, known);
    if let Some(compiled) = checked.compiled.as_ref().filter(|_| missed) {
        store.save(Kind::Module, key, write(&compiled.module, &compiled.locations));
    }
    checked
}

fn write(module: &Module, locations: &[Location]) -> Vec<u8> {
    let mut out = Vec::new();
    put_count(locations.len(), &mut out);
    for place in locations {
        put_text(&place.file, &mut out);
        put_u64(place.start as u64, &mut out);
        put_u64(place.end as u64, &mut out);
    }
    out.extend(module.encode());
    out
}

fn read(bytes: &[u8]) -> Option<(Module, Vec<Location>)> {
    let mut from = Reader(bytes);
    let mut locations = Vec::new();
    for _ in 0..from.count()? {
        let file = from.text()?.to_string();
        let start = usize::try_from(from.u64()?).ok()?;
        let end = usize::try_from(from.u64()?).ok()?;
        locations.push(Location { file, start, end });
    }
    let module = Module::decode(from.0).ok()?;
    (module.sites.len() == locations.len()).then_some((module, locations))
}
