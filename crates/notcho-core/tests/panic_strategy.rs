//! `catch_unwind` at the actor boundary needs unwinding panics (ADR 0006), so no Cargo profile
//! may switch panics to `abort`.

use std::fs;
use std::path::{Path, PathBuf};

fn cargo_files(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![
        root.join("Cargo.toml"),
        root.join(".cargo/config.toml"),
        root.join(".cargo/config"),
    ];
    for entry in fs::read_dir(root.join("crates")).unwrap().flatten() {
        files.push(entry.path().join("Cargo.toml"));
    }
    files.retain(|f| f.is_file());
    files
}

fn sets_abort(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.split('#').next().unwrap_or("");
        let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
        compact.contains("panic=\"abort\"") || compact.contains("panic='abort'")
    })
}

#[test]
fn no_cargo_profile_aborts_on_panic() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = cargo_files(&root);
    assert!(files.len() >= 2, "found the workspace manifests: {files:?}");
    let aborting: Vec<_> = files
        .iter()
        .filter(|f| sets_abort(&fs::read_to_string(f).unwrap()))
        .collect();
    assert!(
        aborting.is_empty(),
        "panic = \"abort\" breaks catch_unwind in the core actor: {aborting:?}"
    );
}

#[test]
fn the_check_sees_every_way_to_write_abort() {
    for text in [
        "[profile.release]\npanic = \"abort\"",
        "[profile.dev]\npanic=\"abort\"",
        "[profile.bench]\n  panic   =   'abort'  # small binaries",
    ] {
        assert!(sets_abort(text), "{text}");
    }
    for text in [
        "[profile.release]\npanic = \"unwind\"",
        "# panic = \"abort\" would break catch_unwind",
        "[package]\nname = \"abort\"",
    ] {
        assert!(!sets_abort(text), "{text}");
    }
}
