//! The experimental rust-glancer server (<https://rust-glancer.github.io>): a
//! lighter Rust language server that runs in rust-analyzer's place, described
//! by `rust-glancer.toml`, whose `[download]` table is all Pulsar needs to
//! download it. It needs the `rust-src` component.

use pulsar_language::config_schema::ServerConfigSchema;
use pulsar_language::spec::LanguageServerSpec;
use pulsar_language::ServerAlternative;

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
            prepare_workspace: Some(crate::server::prepare_workspace),
            ..file.spec
        })),
    }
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
        let settings = cfg.list_settings("editor", &owner).expect("server group");
        let by_key: std::collections::HashMap<_, _> = settings
            .into_iter()
            .map(|setting| (setting.key.clone(), setting))
            .collect();
        let keys: Vec<_> = by_key
            .keys()
            .filter(|key| key.starts_with("rust-glancer_options."))
            .collect();
        assert_eq!(keys.len(), 15, "{keys:?}");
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
    fn it_is_downloaded_from_its_releases() {
        let spec = alternative().spec;
        let releases = spec.releases.expect("a [download] table")();
        assert_eq!(releases.name, "rust-glancer");
        assert_eq!(releases.download.github, "rust-glancer/rust-glancer");
        assert!(spec.installer.is_none());
    }
}
