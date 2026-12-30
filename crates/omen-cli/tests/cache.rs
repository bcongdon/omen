//! Results kept between runs, seen from outside: every run is a new process,
//! and every answer equals the one of a run without a store.
#![cfg(all(unix, feature = "cache"))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// A copy of the corpus to edit, and a place for a store.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Project {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cache").join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
        for file in std::fs::read_dir(corpus).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), dir.join(file.file_name())).unwrap();
        }
        Project(dir)
    }

    fn edit(&self, file: &str, from: &str, to: &str) {
        let path = self.0.join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches(from).count(), 1, "`{from}` in {file}");
        std::fs::write(path, text.replace(from, to)).unwrap();
    }

    fn omen(&self, line: &str, cache: &[&str]) -> Output {
        let output = Command::new(env!("CARGO_BIN_EXE_omen"))
            .args(line.split_whitespace())
            .args(["--format", "json"])
            .args(cache)
            .env("OMEN_CACHE_LOG", "1")
            .env("HOME", self.0.join("home"))
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(output.status.code().is_some_and(|code| code < 3), "{output:?}");
        output
    }

    /// Runs with the store and without, and gives what the store did.
    fn agree(&self, line: &str) -> Log {
        let kept = self.omen(line, &["--cache-dir", "store"]);
        let plain = self.omen(line, &["--no-cache"]);
        assert!(plain.stderr.is_empty(), "{plain:?}");
        assert_eq!(kept.status, plain.status, "{line}");
        assert!(kept.stdout == plain.stdout, "`{line}` differs with a store");
        Log::read(&String::from_utf8(kept.stderr).unwrap())
    }
}

/// Hits and misses. Workers that share a chunk may each ask for it.
#[derive(Debug)]
struct Log {
    modules: (u64, u64),
    fits: (u64, u64),
    rows: (u64, u64),
    saved: u64,
}

impl Log {
    fn read(line: &str) -> Log {
        assert_eq!(line.lines().count(), 1, "{line}");
        let words: Vec<&str> = line.split([' ', ',']).collect();
        let number = |name: &str, step: usize| -> u64 {
            let at = words.iter().position(|w| *w == name).unwrap_or_else(|| panic!("{line}"));
            words[at + step].parse().unwrap()
        };
        let pair = |name| (number(name, 1), number(name, 3));
        let saved = words.iter().position(|w| *w == "saved").unwrap();
        Log {
            modules: pair("modules"),
            fits: pair("fits"),
            rows: pair("rows"),
            saved: words[saved - 1].parse().unwrap(),
        }
    }
}

const POWER: &str = "run power_contract_composed.omn --as-of 2030-01-01 --worlds 1500";

/// Both calls of `build.complete`, at the auction and at the exit, come from
/// the store after an edit below them.
#[test]
fn an_edited_fee_reuses_both_schedules() {
    let project = Project::new("fee");
    let cold = project.agree(POWER);
    assert_eq!((cold.modules, cold.fits.0, cold.rows.0), ((0, 1), 0, 0));
    let again = project.agree(POWER);
    assert_eq!((again.modules, again.fits.1, again.saved), ((1, 0), 0, 0));

    project.edit("power_contract_composed.omn", "guess(75.USD", "guess(76.USD");
    let edited = project.agree(POWER);
    // Only the module is new. Had either schedule missed, its rows would be.
    assert_eq!((edited.modules, edited.saved, edited.fits.1), ((0, 1), 1, 0));
    assert!(edited.rows.0 > 0, "{edited:?}");
    let calls = "run calls.omn --as-of 2030-01-01 --worlds 1500";
    let model = |other: &str| {
        format!(
            "import \"offshore_commissioning.omn\" as build;\n\
             report a = reached(build.complete(date(\"2030-03-01\")));\n\
             report b = reached(build.complete(date(\"2030-09-01\")));\n{other}"
        )
    };
    std::fs::write(project.0.join("calls.omn"), model("")).unwrap();
    // A program that never ran before finds them too: two chunks each, and
    // nothing to add but its own module.
    let found = project.agree(calls);
    assert!(found.rows.0 >= 4 && found.saved == 1, "{found:?}");
}

/// Whatever the schedules depend on takes them out of reach.
#[test]
fn an_edit_above_reuses_nothing_it_changed() {
    let project = Project::new("above");
    let build = "offshore_commissioning.omn";
    let cold = project.agree(POWER);
    let log =
        ("[false, true, false, false, true, false]", "[false, true, true, false, true, false]");
    project.edit(build, log.0, log.1);
    let flipped = project.agree(POWER);
    assert_eq!((flipped.rows.0, flipped.fits.0), (0, 0), "{flipped:?}");
    project.edit(build, log.1, log.0);

    project.edit(build, "guess(0.65,", "guess(0.66,");
    let moved = project.agree(POWER);
    assert_eq!(moved.rows.0, 0, "{moved:?}");
    assert!(moved.fits.0 > 0, "the outage log is still the same");
    project.edit(build, "guess(0.66,", "guess(0.65,");

    let seeded = project.agree(&format!("{POWER} --seed 1"));
    assert_eq!((seeded.modules.0, seeded.rows.0), (1, 0), "{seeded:?}");
    let earlier = project.agree(&POWER.replace("2030-01-01", "2029-12-31"));
    assert_eq!((earlier.modules.0, earlier.rows.0), (1, 0), "{earlier:?}");
    // Going back finds everything again.
    let back = project.agree(POWER);
    assert_eq!((back.saved, back.rows.0 > 0), (0, true), "{cold:?} {back:?}");
}

#[test]
fn an_edited_endowment_agrees() {
    let project = Project::new("endowment");
    let line = "run endowment_trajectory.omn --as-of 2030-01-01 --worlds 300 --no-sweeps";
    project.agree(line);
    project.edit("endowment_trajectory.omn", "preference(12,", "preference(13,");
    let edited = project.agree(line);
    assert!(edited.rows.0 > 0 && edited.modules.0 == 0, "{edited:?}");
}

#[test]
fn checks_and_graphs_agree() {
    let project = Project::new("others");
    for model in ["offshore_commissioning", "power_contract_composed", "prediction_market_kelly"] {
        for line in [
            format!("test {model}.omn --worlds 400"),
            format!("run {model}.omn --as-of 2030-01-01 --worlds 400 --no-sweeps"),
        ] {
            project.agree(&line);
            assert!(project.agree(&line).rows.0 > 0, "{line}");
        }
    }
    let line = "xray power_contract_composed.omn --root choice --as-of 2030-01-01 --worlds 400";
    project.agree(line);
}

#[test]
fn a_store_is_used_only_when_asked_and_only_when_safe() {
    use std::os::unix::fs::PermissionsExt;
    let project = Project::new("asked");
    let line = "run offshore_commissioning.omn --as-of 2030-01-01 --worlds 200";
    let plain = project.omen(line, &[]);
    project.omen(line, &["--no-cache"]);
    assert!(!project.0.join("home").exists());
    let kept = project.omen(line, &["--cache"]);
    assert!(project.0.join("home/.cache/omen/store.sqlite").is_file());
    assert_eq!(kept.stdout, plain.stdout);

    let open = project.0.join("open");
    std::fs::create_dir(&open).unwrap();
    std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o755)).unwrap();
    let refused = project.omen(line, &["--cache-dir", "open"]);
    assert_eq!((&refused.stdout, refused.status), (&plain.stdout, plain.status));
    let said = String::from_utf8(refused.stderr).unwrap();
    assert!(said.starts_with("omen: running without a cache: others may use"), "{said}");
    assert_eq!(std::fs::read_dir(&open).unwrap().count(), 0);

    // A store that turned into noise is passed over and left alone.
    let file = project.0.join("home/.cache/omen/store.sqlite");
    std::fs::write(&file, vec![b'#'; 20_000]).unwrap();
    for _ in 0..2 {
        assert_eq!(project.omen(line, &["--cache"]).stdout, plain.stdout);
    }
    assert_eq!(std::fs::read(&file).unwrap(), vec![b'#'; 20_000]);
}
