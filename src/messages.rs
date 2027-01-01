//! What only rust-analyzer understands: its status notification, client
//! capability and commands.

use pulsar_language::spec::{CommandContext, CommandResult, ServerCommandSpec, ServerSignal};
use serde_json::{json, Value};

/// `rust-analyzer/serverStatus`: `quiescent` means every background job is
/// done, which is exactly its "ready"; a `health` other than `ok` means
/// something (usually loading the workspace) failed, so completion is partial.
pub(crate) fn notification(method: &str, params: &Value) -> Option<ServerSignal> {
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

pub(crate) fn client_capabilities() -> Value {
    json!({
        "experimental": { "serverStatusNotification": true },
        "workspace": { "didChangeWatchedFiles": { "dynamicRegistration": false } }
    })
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

pub(crate) const COMMANDS: &[ServerCommandSpec] = &[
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

    /// The names rust-analyzer answers to (its `lsp::ext`): three of the four
    /// are under `experimental/` or `rust-analyzer/`, and a wrong prefix is
    /// answered with "unknown request".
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
    fn it_announces_the_status_extension() {
        assert_eq!(
            client_capabilities()["experimental"]["serverStatusNotification"],
            true
        );
    }

    #[test]
    fn rust_analyzer_keeps_watching_files_itself() {
        assert_eq!(
            client_capabilities()["workspace"]["didChangeWatchedFiles"]["dynamicRegistration"],
            false
        );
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
}
