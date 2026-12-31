//! The Rust plugin's editor settings: how a person wants rust-analyzer to
//! work for them. They are the options it starts with; a project's own server
//! settings (its initialization options) still override them.

use pulsar_config::{ConfigValue, DropdownOption, FieldType, NamespaceSchema, SchemaEntry};

const CHECK_ON_SAVE: &str = "check_on_save";
const CHECK_COMMAND: &str = "check_command";
const ALL_FEATURES: &str = "all_features";
const BUILD_SCRIPTS: &str = "build_scripts";
const PROC_MACROS: &str = "proc_macros";
const INLAY_HINTS: &str = "inlay_hints";
const AUTO_IMPORT: &str = "auto_import";

/// What rust-analyzer's options are made from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RustSettings {
    pub check_on_save: bool,
    /// The cargo subcommand a check runs: `clippy` or `check`.
    pub check_command: &'static str,
    pub all_features: bool,
    pub build_scripts: bool,
    pub proc_macros: bool,
    pub inlay_hints: bool,
    pub auto_import: bool,
}

impl Default for RustSettings {
    fn default() -> Self {
        Self {
            check_on_save: true,
            check_command: "clippy",
            all_features: true,
            build_scripts: true,
            proc_macros: true,
            inlay_hints: true,
            auto_import: true,
        }
    }
}

impl RustSettings {
    /// The settings `value` holds, defaults where it has none.
    fn from_values(value: impl Fn(&str) -> Option<ConfigValue>) -> Self {
        let defaults = Self::default();
        let on =
            |key: &str, default: bool| value(key).and_then(|v| v.as_bool().ok()).unwrap_or(default);
        Self {
            check_on_save: on(CHECK_ON_SAVE, defaults.check_on_save),
            check_command: match value(CHECK_COMMAND).as_ref().map(ConfigValue::as_str) {
                Some(Ok("check")) => "check",
                _ => defaults.check_command,
            },
            all_features: on(ALL_FEATURES, defaults.all_features),
            build_scripts: on(BUILD_SCRIPTS, defaults.build_scripts),
            proc_macros: on(PROC_MACROS, defaults.proc_macros),
            inlay_hints: on(INLAY_HINTS, defaults.inlay_hints),
            auto_import: on(AUTO_IMPORT, defaults.auto_import),
        }
    }
}

fn switch(description: &str, label: &str, page: &str) -> SchemaEntry {
    SchemaEntry::new(
        format!("{description}. Applies when rust-analyzer next starts"),
        true,
    )
    .label(label)
    .page(page)
    .field_type(FieldType::Checkbox)
}

pub(crate) fn schema() -> NamespaceSchema {
    NamespaceSchema::new(
        "Rust",
        "How rust-analyzer works for you",
    )
    .setting(
        CHECK_ON_SAVE,
        switch(
            "Check the project with cargo each time a file is saved. Off, only rust-analyzer's own diagnostics show",
            "Check on Save",
            "Checks",
        ),
    )
    .setting(
        CHECK_COMMAND,
        SchemaEntry::new(
            "What a check runs. Clippy adds its lints and takes longer. Applies when rust-analyzer next starts",
            "clippy",
        )
        .label("Check With")
        .page("Checks")
        .field_type(FieldType::Dropdown {
            options: vec![
                DropdownOption::new("cargo clippy", "clippy"),
                DropdownOption::new("cargo check", "check"),
            ],
        }),
    )
    .setting(
        ALL_FEATURES,
        switch(
            "Analyse the crates with every cargo feature on. Off, only their default features, which loads faster",
            "All Cargo Features",
            "Project",
        ),
    )
    .setting(
        BUILD_SCRIPTS,
        switch(
            "Run build scripts, so the code they generate is understood",
            "Run Build Scripts",
            "Project",
        ),
    )
    .setting(
        PROC_MACROS,
        switch(
            "Expand procedural macros. Off uses less memory, and what macros generate is unknown",
            "Procedural Macros",
            "Project",
        ),
    )
    .setting(
        INLAY_HINTS,
        switch(
            "Show types, parameter names and chain types inside the code",
            "Inlay Hints",
            "Editing",
        ),
    )
    .setting(
        AUTO_IMPORT,
        switch(
            "Offer completions of items not yet imported, adding the use",
            "Complete with Imports",
            "Editing",
        ),
    )
}

/// The person's settings now (the defaults while the group is not registered).
pub(crate) fn current() -> RustSettings {
    pulsar_settings::plugin::editor_handle(pulsar_plugins::origin!(), "")
        .map(|handle| RustSettings::from_values(|key| handle.value(key)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{options_for, CheckScope};
    use pulsar_config::{ConfigManager, OwnerHandle};
    use serde_json::json;

    fn registered() -> (ConfigManager, OwnerHandle) {
        let config = ConfigManager::new();
        let handle = config.register("editor", "rust", schema()).unwrap();
        (config, handle)
    }

    fn options(settings: &RustSettings) -> serde_json::Value {
        options_for(settings, &CheckScope::Workspace, None)
    }

    fn read(handle: &OwnerHandle) -> RustSettings {
        RustSettings::from_values(|key| handle.get(key).ok())
    }

    #[test]
    fn the_schemas_defaults_are_the_options_rust_analyzer_started_with() {
        let (_config, handle) = registered();
        assert_eq!(read(&handle), RustSettings::default());
        assert_eq!(
            options(&RustSettings::default()),
            json!({
                "checkOnSave": true,
                "check": { "command": "clippy" },
                "cargo": { "buildScripts": { "enable": true }, "features": "all" },
                "procMacro": { "enable": true },
                "completion": {
                    "autoimport": { "enable": true },
                    "autoself": { "enable": true },
                    "callable": { "snippets": "add_parentheses" },
                    "limit": null
                },
                "inlayHints": {
                    "enable": true,
                    "renderColons": true,
                    "typeHints": { "enable": true },
                    "parameterHints": { "enable": true },
                    "chainingHints": { "enable": true }
                }
            })
        );
    }

    #[test]
    fn every_setting_changes_the_options_rust_analyzer_is_given() {
        let defaults = options(&RustSettings::default());
        let cases: &[(&str, &str, ConfigValue, serde_json::Value)] = &[
            (CHECK_ON_SAVE, "/checkOnSave", false.into(), json!(false)),
            (
                CHECK_COMMAND,
                "/check/command",
                "check".to_string().into(),
                json!("check"),
            ),
            (ALL_FEATURES, "/cargo/features", false.into(), json!([])),
            (
                BUILD_SCRIPTS,
                "/cargo/buildScripts/enable",
                false.into(),
                json!(false),
            ),
            (PROC_MACROS, "/procMacro/enable", false.into(), json!(false)),
            (
                INLAY_HINTS,
                "/inlayHints/typeHints/enable",
                false.into(),
                json!(false),
            ),
            (
                AUTO_IMPORT,
                "/completion/autoimport/enable",
                false.into(),
                json!(false),
            ),
        ];
        assert_eq!(cases.len(), 7, "one per setting");
        for (key, pointer, value, expected) in cases {
            let (_config, handle) = registered();
            handle.set(key, value.clone()).unwrap();
            let options = options(&read(&handle));
            assert_eq!(options.pointer(pointer), Some(expected), "{key}");
            assert_ne!(options, defaults, "{key}");
        }
    }

    fn game(leave_out: &[&str]) -> CheckScope {
        CheckScope::Game {
            leave_out: leave_out.iter().map(|name| (*name).to_owned()).collect(),
        }
    }

    /// The check alone: the analysis keeps the features the person chose.
    #[test]
    fn a_game_is_checked_with_default_features() {
        let settings = RustSettings::default();
        let mut expected = options(&settings);
        expected["check"]["features"] = json!([]);
        assert_eq!(options_for(&settings, &game(&[]), None), expected);
    }

    #[test]
    fn a_game_s_check_leaves_out_the_crates_only_the_editor_has() {
        let settings = RustSettings {
            check_command: "check",
            ..RustSettings::default()
        };
        let command = |overlay: Option<&serde_json::Value>| {
            let options = options_for(&settings, &game(&["a_editor", "b_editor"]), overlay);
            let words = options["check"]["overrideCommand"].as_array().unwrap();
            // Which cargo depends on the machine.
            let words: Vec<_> = words[1..].iter().filter_map(|w| w.as_str()).collect();
            words.join(" ")
        };
        let from = |subcommand: &str| {
            format!(
                "{subcommand} --workspace --exclude a_editor --exclude b_editor --all-targets \
                 --keep-going --message-format=json"
            )
        };
        assert_eq!(command(None), from("check"));
        // rust-analyzer reads neither beside a whole command.
        let overlay = json!({ "check": { "command": "clippy", "extraArgs": ["--", "-Wfoo"] } });
        assert_eq!(command(Some(&overlay)), from("clippy") + " -- -Wfoo");
    }
}
