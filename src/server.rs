//! The rust-analyzer spec: everything that is rust-analyzer's and not the
//! generic client's, as the [`LanguageServerSpec`] the plugin's `Language`
//! carries.
//!
//! * discovery (`discovery.rs`): `PULSAR_RUST_ANALYZER_PATH`, `rustup`,
//!   `~/.cargo/bin`, the engine deps directory, a GitHub release download;
//! * its initialization options, from the person's settings (`settings.rs`);
//! * `rust-analyzer/serverStatus` (`quiescent` is its "ready" signal) and the
//!   progress wording for cargo and rustc;
//! * the quick fixes it ships inside diagnostics;
//! * the requests only it understands (`ServerCommandSpec`).

use std::path::PathBuf;
use std::time::Duration;

use pulsar_language::config_schema::ServerConfigSchema;
use pulsar_language::lsp_edits::{edits_in_workspace_edit, uri_to_path};
use pulsar_language::spec::{
    section_of, CommandContext, CommandResult, LanguageServerSpec, LocateContext, LocateError,
    ProgressEvent, ProgressKind, ProgressText, QuickFix, QuickFixEdit, ReadinessRule, RootStrategy,
    ServerCommand, ServerCommandSpec, ServerContext, ServerHooks, ServerSignal,
};
use serde_json::{json, Value};

use crate::discovery;
use crate::settings::{self, RustSettings};

/// The spec's id: status, log, settings and diagnostics name it.
pub const ID: &str = "rust-analyzer";

/// Settings Pulsar writes itself (the seven editor settings in `settings.rs`).
const PULSAR_OWNED: &[&str] = &[
    "checkOnSave",
    "check.command",
    "cargo.buildScripts.enable",
    "procMacro.enable",
    "completion.autoimport.enable",
    "completion.callable.snippets",
    "inlayHints.typeHints.enable",
    "inlayHints.parameterHints.enable",
    "inlayHints.chainingHints.enable",
];

/// rust-analyzer's schema without the settings Pulsar sets itself.
pub(crate) fn settings_schema() -> ServerConfigSchema {
    let mut sections: Value =
        serde_json::from_str(include_str!("../rust-analyzer-settings.schema.json"))
            .expect("rust-analyzer settings schema");
    for section in sections.as_array_mut().into_iter().flatten() {
        if let Some(properties) = section.get_mut("properties").and_then(Value::as_object_mut) {
            properties.retain(|key, _| {
                key.strip_prefix("rust-analyzer.")
                    .is_none_or(|name| !PULSAR_OWNED.contains(&name))
            });
        }
    }
    let schema = Box::leak(sections.to_string().into_boxed_str());
    ServerConfigSchema {
        origin: pulsar_plugins::origin!(),
        server: ID,
        schema,
        section: "rust-analyzer",
        starting: options_for(&RustSettings::default()),
        alternative: None,
    }
}

pub static SPEC: LanguageServerSpec = LanguageServerSpec {
    id: ID,
    display_name: "rust-analyzer",
    find,
    locate,
    // The workspace's root, not each member's: a Cargo workspace is one
    // rust-analyzer.
    roots: RootStrategy::OutermostMarker(&["Cargo.toml"]),
    initialization_options,
    configuration,
    client_capabilities,
    hooks: ServerHooks {
        progress,
        notification,
        quick_fixes,
    },
    readiness: ReadinessRule::Signal,
    // A large workspace's first index takes minutes; this only bounds a
    // server that never says it is done.
    max_indexing: Duration::from_secs(20 * 60),
    eager: true,
    commands: COMMANDS,
    prepare_workspace: Some(prepare_workspace),
    installer: None,
};

/// A project's Rust is a crate the engine generates, so until it has been
/// generated (the first Play) there is nothing for the server to load.
fn prepare_workspace(context: &ServerContext) -> Result<(), String> {
    let project = &context.project_root;
    if !engine_fs::virtual_fs::is_file(&project.join(pulsar_plugins::PROJECT_FILE))
        || !pulsar_project::has_code(project)
    {
        return Ok(());
    }
    if let Err(error) = pulsar_project::sync(project) {
        // The server still starts: it serves whatever crates there are.
        tracing::warn!("could not generate the project's crates: {error}");
    }
    Ok(())
}

/// How `program` is started as the server: rustup, which the server's own
/// cargo goes through, downloads nothing for it.
fn command(program: impl Into<PathBuf>) -> ServerCommand {
    let mut command = ServerCommand::new(program);
    let (name, value) = discovery::NO_AUTO_INSTALL;
    command.env.push((name.into(), value.into()));
    command
}

/// The configured path as it runs for this project: as rustup's proxy it uses
/// the toolchain the project pins.
fn check_configured(ctx: &LocateContext, path: &PathBuf) -> anyhow::Result<String> {
    let folder = Some(ctx.project_root).filter(|folder| engine_fs::virtual_fs::is_dir(folder));
    discovery::verify_rust_analyzer_executable_in(path, folder)
}

/// The executable if it is there and runs: the configured path (never
/// replaced by another binary), else what discovery finds. Installs nothing.
fn find(ctx: &LocateContext) -> Option<ServerCommand> {
    if let Some(path) = &ctx.configured_path {
        return check_configured(ctx, path)
            .ok()
            .map(|_| command(path.clone()));
    }
    let found = discovery::find_or_use_bundled_analyzer();
    discovery::verify_rust_analyzer_executable(&found)
        .ok()
        .map(|_| command(found))
}

fn locate(ctx: &LocateContext) -> Result<ServerCommand, LocateError> {
    ctx.report("Looking for rust-analyzer...");
    if let Some(command) = find(ctx) {
        return Ok(command);
    }
    if let Some(path) = &ctx.configured_path {
        let why = check_configured(ctx, path).err();
        return Err(LocateError::new(format!(
            "the configured rust-analyzer path {} does not work{}",
            path.display(),
            why.map(|why| format!(": {why}")).unwrap_or_default()
        )));
    }
    ctx.report("Installing rust-analyzer...");
    Ok(command(discovery::install_rust_analyzer_to_deps()?))
}

fn initialization_options(_: &ServerContext) -> Value {
    options_for(&settings::current())
}

/// rust-analyzer's options for a person's settings.
pub(crate) fn options_for(settings: &RustSettings) -> Value {
    // No features named: each crate's default ones.
    let features = if settings.all_features {
        json!("all")
    } else {
        json!([])
    };
    let hints = settings.inlay_hints;
    json!({
        "checkOnSave": settings.check_on_save,
        "check": { "command": settings.check_command },
        "cargo": {
            "buildScripts": { "enable": settings.build_scripts },
            "features": features
        },
        "procMacro": { "enable": settings.proc_macros },
        "completion": {
            "autoimport": { "enable": settings.auto_import },
            // Parentheses only: the editor cannot step between argument
            // placeholders, and signature help shows the parameters.
            "callable": { "snippets": "add_parentheses" }
        },
        "inlayHints": {
            "typeHints": { "enable": hints },
            "parameterHints": { "enable": hints },
            "chainingHints": { "enable": hints }
        }
    })
}

/// rust-analyzer asks for the `rust-analyzer` section (and subsections of
/// it); its configuration is the initialization options object.
fn configuration(context: &ServerContext, section: &str) -> Value {
    let options = SPEC.effective_initialization_options(context);
    match section.strip_prefix("rust-analyzer") {
        Some("") => options,
        Some(rest) => section_of(&options, rest.trim_start_matches('.')),
        None => Value::Null,
    }
}

fn client_capabilities() -> Value {
    json!({ "experimental": { "serverStatusNotification": true } })
}

/// cargo's and rustc's wording for what rust-analyzer is doing.
fn progress(event: &ProgressEvent) -> Option<ProgressText> {
    match event.kind {
        ProgressKind::Begin => {
            let title = event.title;
            let text = if title.contains("Fetching") || title.contains("Loading") {
                "Loading metadata...".to_string()
            } else if title.contains("Indexing") || title.contains("Building") {
                "Indexing crates...".to_string()
            } else if title.is_empty() {
                "Processing".to_string()
            } else {
                title.to_string()
            };
            Some(ProgressText {
                text,
                fraction: Some(0.0),
            })
        }
        ProgressKind::Report => {
            let message = event.message.unwrap_or("");
            let percentage = event.percentage.unwrap_or(0);
            let text = if message.is_empty() {
                format!("{percentage}%")
            } else if message.contains('/') {
                format!("Analyzing ({message})...")
            } else {
                message.to_string()
            };
            Some(ProgressText {
                text,
                fraction: Some(percentage.min(100) as f32 / 100.0),
            })
        }
        ProgressKind::End => None,
    }
}

/// `rust-analyzer/serverStatus`: `quiescent` means every background job is
/// done, which is exactly its "ready"; a `health` other than `ok` means
/// something (usually loading the workspace) failed, so completion is partial.
fn notification(method: &str, params: &Value) -> Option<ServerSignal> {
    if method != "rust-analyzer/serverStatus" {
        return None;
    }
    let ready = params.get("quiescent").and_then(Value::as_bool)?;
    let health = params.get("health").and_then(Value::as_str);
    let problem = health.filter(|health| *health != "ok").map(|health| {
        params
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| format!("rust-analyzer reports {health}"), str::to_owned)
    });
    Some(ServerSignal::Status { ready, problem })
}

/// Code actions that arrive inside a diagnostic's `data.fixes`
/// (`{ title, edit }`), a convention of rust-analyzer's.
fn fixes_in_data(raw: &Value) -> Vec<QuickFix> {
    raw.get("data")
        .and_then(|data| data.get("fixes"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|fix| {
            let title = fix.get("title")?.as_str()?.to_string();
            let edits = edits_in_workspace_edit(fix.get("edit")?);
            (!edits.is_empty()).then_some(QuickFix { title, edits })
        })
        .collect()
}

/// Quick fixes rust-analyzer ships inside a diagnostic: `data.fixes`, and
/// "remove ..." hints in its related information.
fn quick_fixes(raw: &Value, file_path: &str) -> Vec<QuickFix> {
    let mut fixes = fixes_in_data(raw);
    fixes.extend(removals_in_related_information(raw, file_path));
    fixes
}

fn removals_in_related_information(raw: &Value, file_path: &str) -> Vec<QuickFix> {
    let mut actions = Vec::new();
    for info in raw
        .get("relatedInformation")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(message) = info.get("message").and_then(Value::as_str) else {
            continue;
        };
        if !message.to_lowercase().contains("remove") {
            continue;
        }
        let Some(location) = info.get("location") else {
            continue;
        };
        let Some(range) = location.get("range") else {
            continue;
        };
        let (Some(start), Some(end)) = (range.get("start"), range.get("end")) else {
            continue;
        };
        let number = |value: &Value, field: &str| {
            value.get(field).and_then(Value::as_u64).unwrap_or(0) as usize + 1
        };
        let file = location
            .get("uri")
            .and_then(Value::as_str)
            .map(|uri| uri_to_path(uri).to_string_lossy().into_owned())
            .unwrap_or_else(|| file_path.to_string());
        actions.push(QuickFix {
            title: message.trim_end_matches('.').to_string(),
            edits: vec![QuickFixEdit {
                file_path: file,
                start_line: number(start, "line"),
                start_column: number(start, "character"),
                end_line: number(end, "line"),
                end_column: number(end, "character"),
                new_text: String::new(),
            }],
        });
    }
    actions
}

fn position_params(context: &CommandContext) -> Value {
    json!({
        "textDocument": { "uri": context.uri },
        "position": { "line": context.line, "character": context.column },
    })
}

fn document_params(context: &CommandContext) -> Value {
    json!({ "textDocument": { "uri": context.uri } })
}

/// The macro name and expansion of a `rust-analyzer/expandMacro` result.
fn macro_expansion(result: &Value) -> Option<(String, String)> {
    Some((
        result.get("name")?.as_str()?.to_owned(),
        result.get("expansion")?.as_str()?.to_owned(),
    ))
}

const COMMANDS: &[ServerCommandSpec] = &[
    ServerCommandSpec {
        id: "parent-module",
        label: "Go to Parent Module",
        method: "experimental/parentModule",
        needs_position: true,
        needs_document: true,
        params: position_params,
        result: CommandResult::OpenLocation,
        scratch_extension: "",
        text: |_| None,
    },
    ServerCommandSpec {
        id: "open-cargo-toml",
        label: "Open Cargo.toml",
        method: "experimental/openCargoToml",
        needs_position: false,
        needs_document: true,
        params: document_params,
        result: CommandResult::OpenLocation,
        scratch_extension: "",
        text: |_| None,
    },
    ServerCommandSpec {
        id: "expand-macro",
        label: "Expand Macro Recursively",
        method: "rust-analyzer/expandMacro",
        needs_position: true,
        needs_document: true,
        params: position_params,
        result: CommandResult::ShowText,
        scratch_extension: "rs",
        text: macro_expansion,
    },
    ServerCommandSpec {
        id: "reload-workspace",
        label: "Reload Cargo Workspace",
        method: "rust-analyzer/reloadWorkspace",
        needs_position: false,
        needs_document: false,
        params: |_| Value::Null,
        result: CommandResult::None,
        scratch_extension: "",
        text: |_| None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use pulsar_language::settings::ServerSettings;
    use std::path::PathBuf;

    fn context() -> ServerContext {
        ServerContext {
            root: PathBuf::from("/p"),
            project_root: PathBuf::from("/p"),
            settings: ServerSettings::default(),
        }
    }

    fn event<'a>(
        kind: ProgressKind,
        title: &'a str,
        message: Option<&'a str>,
        pct: Option<u32>,
    ) -> ProgressEvent<'a> {
        ProgressEvent {
            token: "t",
            kind,
            title,
            message,
            percentage: pct,
        }
    }

    /// The names rust-analyzer answers to (its `lsp::ext`): three of the four
    /// are under `experimental/` or `rust-analyzer/`, and a wrong prefix is
    /// answered with "unknown request".
    /// A stand-in for rustup's proxy: it answers only when told to download
    /// nothing, and only for a project whose toolchain "is installed".
    #[cfg(unix)]
    #[test]
    fn a_configured_proxy_is_asked_about_the_project_and_downloads_nothing() {
        use engine_fs::FsProvider as _;
        let folder = tempfile::tempdir().unwrap();
        let disk = engine_fs::LocalFsProvider::new();
        let proxy = folder.path().join("rust-analyzer");
        disk.create_executable_file(
            &proxy,
            b"#!/bin/sh\n[ \"$RUSTUP_AUTO_INSTALL\" = 0 ] || exit 9\n\
              [ -f pinned ] && { echo \"error: toolchain 'x' is not installed\" >&2; exit 1; }\n\
              echo rust-analyzer 1\n",
        )
        .unwrap();
        let project = folder.path().join("project");
        disk.create_dir_all(&project).unwrap();
        let progress = |_: &str| {};
        let ask = || LocateContext::new(&project, Some(proxy.clone()), &progress);

        let started = find(&ask()).expect("the proxy answers");
        assert_eq!(started.env, [("RUSTUP_AUTO_INSTALL".into(), "0".into())]);

        disk.create_executable_file(&project.join("pinned"), b"")
            .unwrap();
        assert!(find(&ask()).is_none());
        let error = locate(&ask()).expect_err("no server").to_string();
        assert!(error.contains("toolchain 'x' is not installed"), "{error}");
    }

    #[test]
    fn each_command_asks_for_the_request_rust_analyzer_has() {
        let asked: Vec<(&str, &str)> = COMMANDS.iter().map(|c| (c.id, c.method)).collect();
        assert_eq!(
            asked,
            [
                ("parent-module", "experimental/parentModule"),
                ("open-cargo-toml", "experimental/openCargoToml"),
                ("expand-macro", "rust-analyzer/expandMacro"),
                ("reload-workspace", "rust-analyzer/reloadWorkspace"),
            ]
        );
    }

    #[test]
    fn cargo_and_rustc_titles_get_their_own_wording() {
        assert_eq!(
            progress(&event(ProgressKind::Begin, "Fetching", None, None))
                .unwrap()
                .text,
            "Loading metadata..."
        );
        assert_eq!(
            progress(&event(ProgressKind::Begin, "Indexing", None, None))
                .unwrap()
                .text,
            "Indexing crates..."
        );
        assert_eq!(
            progress(&event(ProgressKind::Begin, "cargo check", None, None))
                .unwrap()
                .text,
            "cargo check"
        );
        let report = progress(&event(ProgressKind::Report, "", Some("3/10"), Some(30))).unwrap();
        assert_eq!(report.text, "Analyzing (3/10)...");
        assert_eq!(report.fraction, Some(0.3));
        assert_eq!(
            progress(&event(ProgressKind::Report, "", None, Some(7)))
                .unwrap()
                .text,
            "7%"
        );
        assert!(progress(&event(ProgressKind::End, "", None, None)).is_none());
    }

    #[test]
    fn quiescent_server_status_is_the_ready_signal() {
        assert_eq!(
            notification("rust-analyzer/serverStatus", &json!({ "quiescent": true })),
            Some(ServerSignal::Status {
                ready: true,
                problem: None
            })
        );
        // Still working, and a failure it reports: both are passed on.
        assert_eq!(
            notification("rust-analyzer/serverStatus", &json!({ "quiescent": false })),
            Some(ServerSignal::Status {
                ready: false,
                problem: None
            })
        );
        let failed = json!({ "quiescent": true, "health": "error", "message": "no workspace" });
        assert_eq!(
            notification("rust-analyzer/serverStatus", &failed),
            Some(ServerSignal::Status {
                ready: true,
                problem: Some("no workspace".into())
            })
        );
        assert_eq!(notification("other", &json!({ "quiescent": true })), None);
    }

    #[test]
    fn the_owned_list_is_in_the_schema_and_absent_from_the_page() {
        let raw: Value =
            serde_json::from_str(include_str!("../rust-analyzer-settings.schema.json")).unwrap();
        let names: Vec<&str> = raw
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|part| part["properties"].as_object().unwrap().keys())
            .map(String::as_str)
            .collect();
        for name in PULSAR_OWNED {
            let key = format!("rust-analyzer.{name}");
            assert!(
                names.contains(&key.as_str()),
                "{name} is missing from the schema"
            );
        }

        let (_guard, cfg) = crate::test_settings::configured();
        let owner = pulsar_settings::plugin::owner_of(pulsar_plugins::origin!(), ID);
        let settings = cfg.list_settings("plugin", &owner).expect("server group");
        let keys: Vec<&str> = settings
            .iter()
            .filter_map(|setting| setting.key.strip_prefix("options."))
            .collect();
        assert_eq!(keys.len(), 127, "{keys:?}");
        for name in PULSAR_OWNED {
            assert!(!keys.contains(name), "{name} appears twice");
        }
    }

    #[test]
    fn a_changed_page_setting_reaches_the_options_next_to_a_person_setting() {
        let (_guard, cfg) = crate::test_settings::configured();
        let origin = pulsar_plugins::origin!();
        let owner = pulsar_settings::plugin::owner_of(origin, ID);
        let handle = cfg.owner_handle("plugin", &owner).expect("server group");
        handle.set("options.diagnostics.enable", false).unwrap();
        let settings = ServerSettings::read(origin, ID);
        let mut ctx = context();
        ctx.settings = settings;
        let options = SPEC.effective_initialization_options(&ctx);
        assert_eq!(options["diagnostics"]["enable"], false);
        assert_eq!(options["checkOnSave"], true);
        handle.set("options.diagnostics.enable", true).unwrap();
    }

    #[test]
    fn the_configuration_section_is_the_options_object() {
        let options = configuration(&context(), "rust-analyzer");
        assert_eq!(options["check"]["command"], "clippy");
        assert_eq!(
            configuration(&context(), "rust-analyzer.check.command"),
            json!("clippy")
        );
        assert_eq!(configuration(&context(), "something-else"), Value::Null);
    }

    #[test]
    fn the_persons_overlay_reaches_the_options() {
        let mut ctx = context();
        ctx.settings.initialization_options = Some(json!({ "check": { "command": "check" } }));
        let options = SPEC.effective_initialization_options(&ctx);
        assert_eq!(options["check"]["command"], "check");
        assert_eq!(
            options["procMacro"]["enable"], true,
            "the rest is untouched"
        );
    }

    #[test]
    fn it_announces_the_status_extension() {
        assert_eq!(
            client_capabilities()["experimental"]["serverStatusNotification"],
            true
        );
    }

    #[test]
    fn it_is_started_eagerly_and_is_ready_on_its_own_signal() {
        assert!(SPEC.eager);
        assert_eq!(SPEC.readiness, ReadinessRule::Signal);
        assert_eq!(SPEC.id, ID);
        let ids: Vec<_> = SPEC.commands.iter().map(|command| command.id).collect();
        assert_eq!(
            ids,
            [
                "parent-module",
                "open-cargo-toml",
                "expand-macro",
                "reload-workspace"
            ]
        );
    }

    #[test]
    fn fixes_inside_diagnostic_data_become_code_actions() {
        let raw = json!({ "data": { "fixes": [{
            "title": "Remove it",
            "edit": { "changes": { "file:///p/a.rs": [{
                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                "newText": ""
            }]}}
        }]}});
        let fixes = fixes_in_data(&raw);
        assert_eq!(fixes.len(), 1);
        assert_eq!(fixes[0].title, "Remove it");
        assert_eq!(quick_fixes(&raw, "/p/a.rs").len(), 1);
    }

    #[test]
    fn macro_expansions_carry_a_name_and_text() {
        let result = json!({ "name": "vec", "expansion": "<[_]>::into_vec(...)" });
        assert_eq!(
            macro_expansion(&result),
            Some(("vec".into(), "<[_]>::into_vec(...)".into()))
        );
        assert_eq!(macro_expansion(&Value::Null), None);
    }

    #[test]
    fn related_information_removals_become_quick_fixes() {
        let raw = json!({ "relatedInformation": [{
            "message": "Remove the unused import.",
            "location": { "uri": "file:///p/a.rs", "range": {
                "start": { "line": 1, "character": 0 }, "end": { "line": 1, "character": 12 } } }
        }]});
        let actions = removals_in_related_information(&raw, "/p/a.rs");
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].title, "Remove the unused import");
        assert_eq!(
            (
                actions[0].edits[0].start_line,
                actions[0].edits[0].end_column
            ),
            (2, 13)
        );
    }
}
