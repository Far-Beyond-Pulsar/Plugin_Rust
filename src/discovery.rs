//! Locating the rust-analyzer binary (the Rust plugin's):
//! `PULSAR_RUST_ANALYZER_PATH`, rustup, the `rust-analyzer.toml` search (PATH,
//! `~/.cargo/bin`, the version Pulsar downloaded, the engine deps directory).
//! Entry point: `find_analyzer`. Nothing here downloads unasked: the host
//! offers the releases `rust-analyzer.toml` names, and
//! `install_rust_analyzer_via_rustup` runs only when the person chooses it.
use anyhow::{anyhow, Result};
use pulsar_language::managed::{ReleaseSource, Store};
use pulsar_language::spec::{LocateContext, ServerCommand};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

/// Where rust-analyzer is released.
pub(super) fn releases() -> &'static ReleaseSource {
    static FILE: LazyLock<pulsar_language::ServerFile> = LazyLock::new(|| {
        pulsar_language::ServerFile::parse(include_str!("../rust-analyzer.toml"))
            .expect("rust-analyzer.toml")
    });
    FILE.release_source()
}

/// The first of these that runs: what the search found, the downloaded version
/// (which a rustup stand-in without the component must not hide), the engine
/// deps copy.
fn pick_analyzer(
    found: Option<PathBuf>,
    downloaded: impl FnOnce() -> Option<PathBuf>,
    deps: &Path,
) -> Option<PathBuf> {
    let runs = |path: &PathBuf| verify_rust_analyzer_executable(path).is_ok();
    found
        .filter(runs)
        .or_else(|| downloaded().filter(runs))
        .or_else(|| Some(deps.to_path_buf()).filter(runs))
}

/// Find a rust-analyzer that runs: the env override, rustup, the server file
/// search, or the engine deps copy.
pub(super) fn find_analyzer(ctx: &LocateContext) -> Option<ServerCommand> {
    let file = pulsar_language::server_file!("../rust-analyzer.toml");
    let command = |path: PathBuf| {
        (file.spec.find)(&LocateContext::new(ctx.project_root, Some(path), &|_| {}))
    };
    if let Some(custom_path) = std::env::var_os("PULSAR_RUST_ANALYZER_PATH") {
        let custom_path = PathBuf::from(custom_path);
        if verify_rust_analyzer_executable(&custom_path).is_ok() {
            tracing::debug!("✓ Using rust-analyzer from PULSAR_RUST_ANALYZER_PATH");
            return command(custom_path);
        }
        tracing::warn!(
            "⚠️  PULSAR_RUST_ANALYZER_PATH is set but invalid: {:?}",
            custom_path
        );
    }
    if let Some(rustup_path) = find_rust_analyzer_via_rustup() {
        return command(rustup_path);
    }
    let generic = (file.spec.find)(ctx);
    let deps = get_engine_deps_analyzer_path();
    let chosen = pick_analyzer(
        generic.as_ref().map(|command| command.program.clone()),
        || {
            Store::user()
                .installed(releases())
                .map(|installed| installed.program)
        },
        &deps,
    )?;
    if generic
        .as_ref()
        .is_some_and(|command| command.program == chosen)
    {
        generic
    } else {
        command(chosen)
    }
}

pub(super) fn rustup_candidates() -> Vec<PathBuf> {
    let rustup_name = if cfg!(windows) {
        "rustup.exe"
    } else {
        "rustup"
    };

    let mut candidates = vec![PathBuf::from(rustup_name)];

    if let Ok(cargo_home) = std::env::var("CARGO_HOME") {
        candidates.push(PathBuf::from(cargo_home).join("bin").join(rustup_name));
    }

    if let Ok(home) = std::env::var("HOME") {
        candidates.push(
            PathBuf::from(home)
                .join(".cargo")
                .join("bin")
                .join(rustup_name),
        );
    }

    if let Ok(user_profile) = std::env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(user_profile)
                .join(".cargo")
                .join("bin")
                .join(rustup_name),
        );
    }

    let mut seen = HashSet::new();
    candidates
        .into_iter()
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

pub(super) fn output_text(output: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

pub(super) fn looks_like_missing_rustup_component(message: &str) -> bool {
    let msg = message.to_lowercase();
    msg.contains("unknown binary")
        || msg.contains("not installed for the toolchain")
        || msg.contains("component 'rust-analyzer' is not installed")
        || msg.contains("did you mean 'rustup component add rust-analyzer'")
}

pub(super) fn verify_rust_analyzer_executable(path: &Path) -> Result<String> {
    verify_rust_analyzer_executable_in(path, None)
}

/// A command that never makes rustup download a toolchain: `path` may be
/// rustup's proxy, which would first install the one a `rust-toolchain.toml`
/// names.
pub(super) fn without_downloads(path: &std::path::Path) -> Command {
    let mut command = Command::new(path);
    command.env(NO_AUTO_INSTALL.0, NO_AUTO_INSTALL.1);
    command
}

pub(super) const NO_AUTO_INSTALL: (&str, &str) = ("RUSTUP_AUTO_INSTALL", "0");

/// [`verify_rust_analyzer_executable`] run from `folder`, whose toolchain
/// rustup's proxy then picks.
pub(super) fn verify_rust_analyzer_executable_in(
    path: &Path,
    folder: Option<&std::path::Path>,
) -> Result<String> {
    let mut command = without_downloads(path);
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    let output = command
        .arg("--version")
        .output()
        .map_err(|e| anyhow!("failed to execute {:?}: {}", path, e))?;

    let message = output_text(&output);
    if !output.status.success() {
        if looks_like_missing_rustup_component(&message) {
            return Err(anyhow!(
                "rustup proxy detected without rust-analyzer component"
            ));
        }
        return Err(anyhow!(
            "binary {:?} did not execute correctly: {}",
            path,
            message.trim()
        ));
    }

    if looks_like_missing_rustup_component(&message) {
        return Err(anyhow!(
            "rustup proxy detected without rust-analyzer component"
        ));
    }

    let version = message
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    if version.is_empty() {
        return Err(anyhow!("could not determine rust-analyzer version"));
    }

    Ok(version)
}

/// Try to find rust-analyzer via rustup (handles rustup proxy wrappers)
pub(super) fn find_rust_analyzer_via_rustup() -> Option<PathBuf> {
    for rustup_cmd in rustup_candidates() {
        if let Ok(output) = without_downloads(&rustup_cmd)
            .args(["which", "rust-analyzer"])
            .output()
        {
            if output.status.success() {
                let path_str = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path_str.is_empty() {
                    let path = PathBuf::from(path_str);
                    if let Ok(version) = verify_rust_analyzer_executable(&path) {
                        tracing::debug!(
                            "✓ Found rust-analyzer via rustup ({:?}): {:?}",
                            rustup_cmd,
                            path
                        );
                        tracing::debug!("   Version: {}", version);
                        return Some(path);
                    }
                }
            } else {
                let message = output_text(&output);
                if looks_like_missing_rustup_component(&message) {
                    tracing::debug!(
                        "ℹ️  rust-analyzer component is not installed for rustup at {:?}",
                        rustup_cmd
                    );
                }
            }
        }
    }

    None
}

/// Where an older Pulsar installed rust-analyzer: the engine's deps directory.
pub(super) fn get_engine_deps_analyzer_path() -> PathBuf {
    let exe_name = if cfg!(windows) {
        "rust-analyzer.exe"
    } else {
        "rust-analyzer"
    };

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            return exe_dir.join("deps").join(exe_name);
        }
    }

    PathBuf::from("deps").join(exe_name)
}

/// Try to install rust-analyzer via rustup component
pub(super) fn install_rust_analyzer_via_rustup() -> Result<PathBuf> {
    tracing::debug!("   Trying to install via rustup...");

    let mut errors = Vec::new();

    for rustup_cmd in rustup_candidates() {
        let add_output = match Command::new(&rustup_cmd)
            .args(["component", "add", "rust-analyzer"])
            .output()
        {
            Ok(output) => output,
            Err(e) => {
                errors.push(format!("{:?}: failed to run rustup: {}", rustup_cmd, e));
                continue;
            }
        };

        if !add_output.status.success() {
            errors.push(format!(
                "{:?}: component add failed: {}",
                rustup_cmd,
                output_text(&add_output).trim()
            ));
            continue;
        }

        let which_output = match Command::new(&rustup_cmd)
            .args(["which", "rust-analyzer"])
            .output()
        {
            Ok(output) => output,
            Err(e) => {
                errors.push(format!(
                    "{:?}: failed to locate rust-analyzer: {}",
                    rustup_cmd, e
                ));
                continue;
            }
        };

        if !which_output.status.success() {
            errors.push(format!(
                "{:?}: rustup which failed: {}",
                rustup_cmd,
                output_text(&which_output).trim()
            ));
            continue;
        }

        let path_str = String::from_utf8_lossy(&which_output.stdout)
            .trim()
            .to_string();
        let path = PathBuf::from(path_str);
        let version = match verify_rust_analyzer_executable(&path) {
            Ok(version) => version,
            Err(e) => {
                errors.push(format!(
                    "{:?}: installed binary verification failed: {}",
                    rustup_cmd, e
                ));
                continue;
            }
        };

        tracing::debug!("✓ rust-analyzer installed and verified via rustup!");
        tracing::debug!("   Path: {:?}", path);
        tracing::debug!("   Version: {}", version);
        return Ok(path);
    }

    Err(anyhow!(
        "Rustup installation failed for all candidates: {}",
        errors.join(" | ")
    ))
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_failing_stand_in_falls_through_to_the_download_and_then_the_deps_copy() {
        use engine_fs::FsProvider as _;
        let folder = tempfile::tempdir().unwrap();
        let disk = engine_fs::LocalFsProvider::new();
        let stand_in = folder.path().join("cargo-bin/rust-analyzer");
        disk.create_dir_all(stand_in.parent().unwrap()).unwrap();
        disk.create_executable_file(&stand_in, b"#!/bin/sh\nexit 1\n")
            .unwrap();
        let works = |name: &str| {
            let path = folder.path().join(name).join("rust-analyzer");
            disk.create_dir_all(path.parent().unwrap()).unwrap();
            disk.create_executable_file(&path, b"#!/bin/sh\necho rust-analyzer 1\n")
                .unwrap();
            path
        };
        let (downloaded, deps) = (works("downloaded"), works("deps"));
        assert_eq!(
            pick_analyzer(Some(stand_in.clone()), || Some(downloaded.clone()), &deps),
            Some(downloaded)
        );
        assert_eq!(pick_analyzer(Some(stand_in), || None, &deps), Some(deps));
    }
}
