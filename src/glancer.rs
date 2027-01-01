//! The experimental rust-glancer server (<https://rust-glancer.github.io>): a
//! lighter Rust language server that runs in rust-analyzer's place, described
//! by `rust-glancer.toml`. It needs the `rust-src` component.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{anyhow, Result};
use pulsar_language::config_schema::ServerConfigSchema;
use pulsar_language::spec::{InstallContext, LanguageServerSpec, LocateError, ServerInstaller};
use pulsar_language::ServerAlternative;

use crate::discovery;

/// rust-glancer's VS Code settings schema, with the TOML's starting options as defaults.
pub fn settings_schema() -> ServerConfigSchema {
    let file = pulsar_language::server_file!("../rust-glancer.toml");
    let starting = file.initialization_options();
    ServerConfigSchema {
        origin: pulsar_plugins::origin!(),
        server: crate::server::ID,
        schema: include_str!("../rust-glancer-settings.schema.json"),
        section: "rust-glancer",
        starting,
        alternative: Some(file.name),
    }
}

pub fn alternative() -> ServerAlternative {
    let file = pulsar_language::server_file!("../rust-glancer.toml");
    ServerAlternative {
        origin: pulsar_plugins::origin!(),
        name: file.name,
        label: file.label,
        description: file.description,
        spec: Box::leak(Box::new(LanguageServerSpec {
            id: crate::server::ID,
            eager: true,
            installer: Some(&INSTALLER),
            prepare_workspace: Some(crate::server::prepare_workspace),
            ..file.spec
        })),
    }
}

static INSTALLER: ServerInstaller = ServerInstaller {
    label: "Install rust-glancer",
    describe,
    install,
};

fn executable_name() -> &'static str {
    if cfg!(windows) {
        "rust-glancer.exe"
    } else {
        "rust-glancer"
    }
}

/// Where the managed install puts it: beside rust-analyzer's.
fn installed_path() -> PathBuf {
    discovery::get_engine_deps_analyzer_path().with_file_name(executable_name())
}

fn runs(path: &Path) -> bool {
    Command::new(path)
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
}

/// The release the managed install downloads. Bump it with the digests
/// (`gh api repos/rust-glancer/rust-glancer/releases/tags/<tag>
/// --jq '.assets[] | "\(.name) \(.digest)"'`) and `rust-glancer-settings.schema.json`.
const RELEASE_TAG: &str = "v0.5.0";

/// `(target, sha256)` of every platform the release has an archive for.
const RELEASE_ASSETS: [(&str, &str); 5] = [
    (
        "x86_64-pc-windows-msvc",
        "3a4dc83234f8cb792979df589c6efcb0eaa3ea91d4a9966ba01b0aad47bac8be",
    ),
    (
        "x86_64-unknown-linux-gnu",
        "13d35164eb9a1be5a1352851b771adec8d95a6b2a6ea42ed561995387f27463b",
    ),
    (
        "aarch64-unknown-linux-gnu",
        "4ea607a660dd04bf955bd26435e87bd4b6179f34493d16836303f3362d4c4d41",
    ),
    (
        "x86_64-apple-darwin",
        "a36e37f209621d229a00f82692499f2cb03585205032d19b387785acdca81f4f",
    ),
    (
        "aarch64-apple-darwin",
        "432bc5d778289d83f072dd3416581ea1f0fd509c98b829d107300e9d3f0c168b",
    ),
];

/// This platform's archive name, download URL and pinned sha256.
fn pinned_asset() -> Result<(String, String, &'static str)> {
    let (os, arch) = (std::env::consts::OS, std::env::consts::ARCH);
    let suffix = match os {
        "windows" => "pc-windows-msvc",
        "linux" => "unknown-linux-gnu",
        "macos" => "apple-darwin",
        _ => os,
    };
    let target = format!("{arch}-{suffix}");
    let (_, digest) = RELEASE_ASSETS
        .iter()
        .find(|(name, _)| *name == target)
        .ok_or_else(|| anyhow!("rust-glancer has no release for {os}/{arch}"))?;
    let name = format!("rust-glancer-{target}.tar.gz");
    let url = format!(
        "https://github.com/rust-glancer/rust-glancer/releases/download/{RELEASE_TAG}/{name}"
    );
    Ok((name, url, digest))
}

fn describe() -> String {
    match pinned_asset() {
        Ok((_, url, _)) => format!(
            "Downloads rust-glancer {RELEASE_TAG} from {url}, checks it against the sha256 \
             pinned in the Rust plugin, and unpacks it to {}.",
            installed_path().display()
        ),
        Err(error) => error.to_string(),
    }
}

/// The file called `name`, in whatever directory of the `.tar.gz` it is.
fn file_in_tar_gz(bytes: &[u8], name: &str) -> Result<Vec<u8>> {
    let unreadable = |error: std::io::Error| anyhow!("the download is not a tar.gz file: {error}");
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(bytes));
    for entry in archive.entries().map_err(unreadable)? {
        let mut entry = entry.map_err(unreadable)?;
        let is_it = entry.header().entry_type().is_file()
            && entry
                .path()
                .map_err(unreadable)?
                .file_name()
                .is_some_and(|file| file == name);
        if is_it {
            let mut out = Vec::new();
            entry.read_to_end(&mut out).map_err(unreadable)?;
            return Ok(out);
        }
    }
    Err(anyhow!("the download has no {name}"))
}

// Real machine: installs the binary into the engine's deps dir, outside any
// project, so the machine's disk is used through the local provider.
fn download(ctx: &InstallContext) -> Result<()> {
    let (name, url, digest) = pinned_asset()?;
    ctx.report(&format!("Downloading {name}..."));
    let bytes = pulsar_download::fetch(&url).map_err(|error| anyhow!(error))?;
    discovery::verify_sha256(&bytes, digest)?;
    ctx.report("Unpacking rust-glancer...");
    let executable = file_in_tar_gz(&bytes, executable_name())?;
    let path = installed_path();
    use engine_fs::FsProvider as _;
    let disk = engine_fs::LocalFsProvider::new();
    if let Some(dir) = path.parent() {
        disk.create_dir_all(dir)?;
    }
    // A binary of an earlier install is replaced; the new one becomes
    // executable only once it is whole.
    if disk.exists(&path)? {
        disk.delete_path(&path)?;
    }
    disk.create_executable_file(&path, &executable)?;
    if !runs(&path) {
        return Err(anyhow!("the downloaded rust-glancer does not run"));
    }
    Ok(())
}

fn install(ctx: &InstallContext) -> Result<(), LocateError> {
    download(ctx).map_err(LocateError::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulsar_config::ConfigValue;

    #[test]
    fn it_loads_the_toml_and_keeps_rust_analyzers_id() {
        assert_eq!(alternative().spec.id, crate::server::ID);
    }

    #[test]
    fn its_seven_settings_and_starting_values_show() {
        let (_guard, cfg) = crate::test_settings::configured();
        let owner = pulsar_settings::plugin::owner_of(pulsar_plugins::origin!(), crate::server::ID);
        let settings = cfg.list_settings("plugin", &owner).expect("server group");
        let by_key: std::collections::HashMap<_, _> = settings
            .into_iter()
            .map(|setting| (setting.key.clone(), setting))
            .collect();
        let keys: Vec<_> = by_key
            .keys()
            .filter(|key| key.starts_with("rust-glancer_options."))
            .collect();
        assert_eq!(keys.len(), 7, "{keys:?}");
        let expected = [
            (
                "rust-glancer_options.inlayHints.maxLength",
                ConfigValue::Int(25),
            ),
            (
                "rust-glancer_options.cargo.allFeatures",
                ConfigValue::Bool(true),
            ),
            (
                "rust-glancer_options.cargo.noDefaultFeatures",
                ConfigValue::Bool(false),
            ),
            ("rust-glancer_options.cfg.test", ConfigValue::Bool(true)),
            (
                "rust-glancer_options.diagnostics.onStartup",
                ConfigValue::Bool(true),
            ),
            (
                "rust-glancer_options.diagnostics.onSave",
                ConfigValue::Bool(true),
            ),
            (
                "rust-glancer_options.diagnostics.command",
                ConfigValue::String("clippy".into()),
            ),
        ];
        for (key, default) in expected {
            assert_eq!(by_key[key].default_value, default, "{key}");
        }
    }

    #[test]
    fn every_pinned_digest_is_a_sha256() {
        for (target, digest) in RELEASE_ASSETS {
            assert_eq!(digest.len(), 64, "{target}");
            assert!(digest.chars().all(|c| c.is_ascii_hexdigit()), "{target}");
        }
    }

    #[test]
    fn the_executable_is_taken_from_a_directory_in_the_archive() {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "some-dir/rust-glancer", &b"abc"[..])
            .unwrap();
        let bytes = builder.into_inner().unwrap().finish().unwrap();

        assert_eq!(file_in_tar_gz(&bytes, "rust-glancer").unwrap(), b"abc");
        assert!(file_in_tar_gz(&bytes, "other").is_err());
        assert!(file_in_tar_gz(b"not an archive", "rust-glancer").is_err());
    }
}
