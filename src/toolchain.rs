//! The Rust toolchain a game is built with, checked before Build and Play:
//! Cargo, and the version the project pins. What is missing can be installed
//! from the editor, through rustup's own installer.

use std::path::{Path, PathBuf};
use std::time::Duration;

use engine_fs::FsProvider as _;
use pulsar_platforms::{downloaded_program, tool, Install, Requirement, TargetPlatform};

const NAME: &str = "Rust toolchain";
const RUSTUP_HOST: &str = "https://static.rust-lang.org/rustup/dist";
/// About what `rustup-init` is: the download whose progress is shown.
const INSTALLER_SIZE: u64 = 12_000_000;
/// A toolchain is a few hundred megabytes on a slow line.
const INSTALL_LIMIT: Duration = Duration::from_secs(3600);
const QUERY_LIMIT: Duration = Duration::from_secs(30);

pub(crate) fn requirements(project_root: &Path) -> Vec<Requirement> {
    let cargo = on_path("cargo");
    let rustup = on_path("rustup");
    let channel = pinned_channel(project_root);
    let installed = match (&rustup, &channel) {
        (Some(rustup), Some(channel)) => is_installed(rustup, channel),
        _ => None,
    };
    let downloads_itself = std::env::var("RUSTUP_AUTO_INSTALL").as_deref() != Ok("0");
    vec![judge(cargo, rustup, channel, installed, downloads_itself)]
}

/// What the tools found come to. `installed` is whether the pinned `channel`
/// is there, when rustup said.
fn judge(
    cargo: Option<PathBuf>,
    rustup: Option<PathBuf>,
    channel: Option<String>,
    installed: Option<bool>,
    downloads_itself: bool,
) -> Requirement {
    let Some(cargo) = cargo else {
        let requirement = Requirement::missing(
            NAME,
            "Rust is not installed: cargo was not found",
            "Install it from https://rustup.rs, then start the build again",
        );
        return match rustup_offer(channel) {
            Some(offer) => requirement.with_install(offer),
            None => requirement,
        };
    };
    match (rustup, channel, installed) {
        (Some(rustup), Some(channel), Some(false)) => {
            let offer = toolchain_offer(rustup, channel.clone());
            if downloads_itself {
                Requirement::unknown(
                    NAME,
                    format!("Rust {channel} is not installed yet; the first build downloads it"),
                )
                .with_install(offer)
            } else {
                Requirement::missing(
                    NAME,
                    format!("Rust {channel}, which the project pins, is not installed"),
                    format!("Run `rustup toolchain install {channel}`"),
                )
                .with_install(offer)
            }
        }
        (None, Some(channel), _) => Requirement::unknown(
            NAME,
            format!(
                "cargo is {}, without rustup: Rust {channel}, which the project pins, is not \
                 applied",
                cargo.display()
            ),
        ),
        _ => Requirement::met(NAME, cargo.display().to_string()),
    }
}

/// The channel the project's toolchain file names.
fn pinned_channel(project_root: &Path) -> Option<String> {
    ["rust-toolchain.toml", "rust-toolchain"]
        .into_iter()
        .find_map(|file| {
            engine_fs::virtual_fs::read_to_string(&project_root.join(file))
                .ok()
                .and_then(|text| channel_of(&text))
        })
}

fn channel_of(text: &str) -> Option<String> {
    match text.parse::<toml::Table>() {
        Ok(file) => file
            .get("toolchain")?
            .get("channel")?
            .as_str()
            .map(str::to_owned),
        // The older form of the file is the channel alone.
        Err(_) => {
            let line = text.trim();
            (!line.is_empty() && !line.contains(char::is_whitespace)).then(|| line.to_owned())
        }
    }
}

fn is_installed(rustup: &Path, channel: &str) -> Option<bool> {
    let listed = smol::block_on(tool::run_ok(rustup, &["toolchain", "list"], QUERY_LIMIT)).ok()?;
    Some(lists(&listed, channel))
}

/// `1.99.1-x86_64-unknown-linux-gnu (default)` lists `1.99.1`.
fn lists(listed: &str, channel: &str) -> bool {
    listed.lines().any(|line| {
        let name = line.split_whitespace().next().unwrap_or_default();
        name == channel
            || name
                .strip_prefix(channel)
                .and_then(|rest| rest.strip_prefix('-'))
                // Not `nightly-2026-01-01` for `nightly`.
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()))
    })
}

/// Cargo to run: the one on the PATH, else rustup's, which an editor launched
/// outside a shell may not have there.
pub(crate) fn cargo() -> PathBuf {
    let file = format!("cargo{}", std::env::consts::EXE_SUFFIX);
    let disk = engine_fs::LocalFsProvider::new();
    if on_path("cargo").is_some() {
        return "cargo".into();
    }
    crate::discovery::absolute_rust_analyzer_candidates()
        .into_iter()
        .map(|path| path.with_file_name(&file))
        .find(|candidate| disk.exists(candidate).unwrap_or(false))
        .unwrap_or_else(|| "cargo".into())
}

fn on_path(program: &str) -> Option<PathBuf> {
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let disk = engine_fs::LocalFsProvider::new();
    std::env::split_paths(&path)
        .map(|folder| folder.join(&file))
        .find(|candidate| disk.exists(candidate).unwrap_or(false))
}

/// Rustup and the toolchain, on a machine without Rust.
fn rustup_offer(channel: Option<String>) -> Option<Install> {
    let triple = TargetPlatform::host()?.triple()?;
    let url = format!(
        "{RUSTUP_HOST}/{triple}/rustup-init{}",
        std::env::consts::EXE_SUFFIX
    );
    let channel = channel.unwrap_or_else(|| "stable".to_owned());
    Some(Install::new(
        format!("rustup, then Rust {channel} (a few hundred MB more)"),
        url.clone(),
        INSTALLER_SIZE,
        "MIT or Apache-2.0",
        move |received| install_rustup(&url, &channel, received),
    ))
}

fn install_rustup(url: &str, channel: &str, received: &mut dyn FnMut(u64)) -> Result<(), String> {
    let digest = pulsar_download::fetch(&format!("{url}.sha256"))?;
    let digest = String::from_utf8_lossy(&digest);
    let digest = digest.split_whitespace().next().unwrap_or_default();
    let installer = downloaded_program(url, received, |bytes| {
        pulsar_download::verify(bytes, bytes.len() as u64, digest)
    })?;
    let args = ["-y", "--profile", "minimal", "--default-toolchain", channel];
    let ran = smol::block_on(tool::run_ok(&installer, &args, INSTALL_LIMIT));
    let _ = engine_fs::LocalFsProvider::new().delete_path(&installer);
    ran.map(drop).map_err(|error| error.to_string())
}

/// The pinned version, on a machine that has rustup.
fn toolchain_offer(rustup: PathBuf, channel: String) -> Install {
    Install::new(
        format!("Rust {channel}"),
        format!("rustup toolchain install {channel}"),
        0,
        "MIT or Apache-2.0",
        move |_| {
            let args = ["toolchain", "install", &channel, "--profile", "minimal"];
            smol::block_on(tool::run_ok(&rustup, &args, INSTALL_LIMIT))
                .map(drop)
                .map_err(|error| error.to_string())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(path: &str) -> Option<PathBuf> {
        Some(PathBuf::from(path))
    }

    #[test]
    fn without_cargo_the_build_cannot_start() {
        let found = judge(None, None, None, None, true);
        assert!(found.is_missing());
        assert!(found.install.is_some() || TargetPlatform::host().is_none());
    }

    #[test]
    fn a_pinned_version_still_to_come_stops_a_build_only_if_cargo_will_not_fetch_it() {
        let judged = |downloads| {
            judge(
                some("cargo"),
                some("rustup"),
                Some("1.99.1".into()),
                Some(false),
                downloads,
            )
        };
        assert!(!judged(true).is_missing());
        assert!(judged(true).install.is_some());
        assert!(judged(false).is_missing());
    }

    #[test]
    fn a_cargo_without_rustup_builds() {
        assert!(!judge(some("cargo"), None, Some("1.99.1".into()), None, true).is_missing());
    }

    #[test]
    fn the_channel_is_read_from_either_form_of_the_file() {
        let toml = "# Generated\n[toolchain]\nchannel = \"1.99.1\"\n";
        assert_eq!(channel_of(toml).as_deref(), Some("1.99.1"));
        assert_eq!(channel_of("nightly\n").as_deref(), Some("nightly"));
        assert_eq!(channel_of("[toolchain]\ncomponents = []\n"), None);
    }

    #[test]
    fn a_listed_toolchain_is_the_channel_with_its_host() {
        let listed = "1.99.1-x86_64-unknown-linux-gnu (default)\nnightly-2026-01-01-x86_64-unknown-linux-gnu\n";
        assert!(lists(listed, "1.99.1"));
        assert!(!lists(listed, "1.99"));
        assert!(!lists(listed, "nightly"));
        assert!(lists(listed, "nightly-2026-01-01"));
    }
}
