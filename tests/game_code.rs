//! The Rust a user writes in `src/` compiles into a game of this engine: the
//! tutorial's files, generated against the real checkout and `cargo check`ed. Heavy (the first
//! run compiles the engine's game graph), so ignored by default:
//!
//! ```text
//! cargo test --release -p rust_plugin --test game_code -- --ignored --nocapture
//! ```

#![expect(clippy::disallowed_methods)]

use std::path::Path;
use std::process::Command;

use pulsar_project::{sync_with, EngineSdk, SyncOptions};

// Linking the plugin installs its `NativeLanguage`.
use rust_plugin as _;

/// The classes a user learns from. Each Rust block of the tutorial that opens
/// with `// src/<file>` is that file of the project checked here.
const TUTORIAL: &str = "docs/public/docs/guides/rust-game-code.md";

fn tutorial_sources(markdown: &str) -> Vec<(String, String)> {
    markdown
        .split("```rust\n")
        .skip(1)
        .filter_map(|block| {
            let block = block.split("```").next()?;
            let (first, code) = block.split_once('\n')?;
            let file = first.strip_prefix("// ")?;
            file.starts_with("src/")
                .then(|| (file.to_owned(), code.to_owned()))
        })
        .collect()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
#[ignore = "heavy: cargo-checks a generated project against the real engine"]
fn a_rust_class_in_src_compiles_into_the_game() {
    let engine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("Code Check");
    write(
        &project.join("Pulsar.toml"),
        "[project]\nname = \"Code Check\"\n",
    );
    let tutorial = std::fs::read_to_string(engine.join(TUTORIAL))
        .unwrap()
        .replace("\r\n", "\n");
    let sources = tutorial_sources(&tutorial);
    assert_eq!(sources.len(), 4, "the tutorial's files");
    for (file, code) in sources {
        write(&project.join(file), &code);
    }

    let sdk = EngineSdk::at(&engine).unwrap();
    let report = sync_with(&project, &sdk, SyncOptions::default()).expect("sync");
    assert!(report.problems.is_empty(), "{:?}", report.problems);

    // Not the engine's target directory: a generated project's shared libraries
    // would overwrite the engine's.
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("generated-project");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["check", "--release", "--workspace", "--manifest-path"])
        .arg(project.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", target)
        .status()
        .unwrap();
    assert!(status.success(), "the generated project does not compile");
}
