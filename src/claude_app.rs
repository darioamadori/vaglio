//! The Claude desktop app, for a vaglio started in the Terminal panel beside a chat.
//!
//! That shell is a child of the app, not of the chat, so nothing in its environment names the
//! chat. The app records when each chat last had the focus (`lastFocusedAt` in
//! `claude-code-sessions/*/*/<chat id>.json`): when vaglio starts, the chat on screen is the one
//! focused last, and vaglio stays with it. The sidebar Section the chat is filed under is its
//! workspace (`dframe-group-scopes` in `claude_desktop_config.json`), read again every round: a
//! chat filed or moved while vaglio runs takes its new Section's worktrees. A chat started from
//! another one sits nested under it, with no Section of its own: it takes its parent's
//! (`spawnedFrom.sessionId` in its metadata).

use std::path::PathBuf;

use serde_json::Value;

use crate::source::home;

const BUNDLE: &str = "com.anthropic.claudefordesktop";

fn app_dir() -> PathBuf {
    home().join("Library/Application Support/Claude")
}

/// Started from the app's Terminal panel: macOS hands the app's bundle id down to its children.
pub fn inside() -> bool {
    std::env::var("__CFBundleIdentifier").is_ok_and(|id| id == BUNDLE)
}

/// The app's theme (Settings → Appearance): "light", "dark" or "system".
pub fn theme_setting() -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(app_dir().join("config.json")).ok()?).ok()?;
    v["userThemeMode"].as_str().map(str::to_string)
}

/// The metadata file of every chat, `claude-code-sessions/<account>/<org>/local_<uuid>.json`.
fn chat_files() -> impl Iterator<Item = PathBuf> {
    std::fs::read_dir(app_dir().join("claude-code-sessions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|account| std::fs::read_dir(account.path()).ok())
        .flat_map(|orgs| orgs.flatten().filter_map(|org| std::fs::read_dir(org.path()).ok()))
        .flat_map(|chats| chats.flatten().map(|chat| chat.path()))
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("local_")) && p.extension().is_some_and(|e| e == "json"))
}

fn read_chat(path: &std::path::Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// The chat that had the focus last, as `local_<uuid>`.
pub fn focused_chat() -> Option<String> {
    chat_files()
        .filter_map(|p| {
            let v = read_chat(&p)?;
            Some((v["lastFocusedAt"].as_u64()?, v["sessionId"].as_str()?.to_string()))
        })
        .max()
        .map(|(_, id)| id)
}

/// The chat this one was started from, for a chat nested under another in the sidebar.
fn parent_of(chat: &str) -> Option<String> {
    let path = chat_files().find(|p| p.file_stem().is_some_and(|n| n == chat))?;
    read_chat(&path)?["spawnedFrom"]["sessionId"].as_str().map(str::to_string)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub id: String,
    pub name: String,
}

/// The sidebar Section the chat is filed under, or the one of the chat it was started from;
/// `None` for a chat outside any.
pub fn section_of(chat: &str) -> Option<Section> {
    let config: Value = serde_json::from_slice(&std::fs::read(app_dir().join("claude_desktop_config.json")).ok()?).ok()?;
    climb(&config, chat, parent_of)
}

/// The Section of the chat or of the nearest chat above it, a few levels up at most.
fn climb(config: &Value, chat: &str, parent: impl Fn(&str) -> Option<String>) -> Option<Section> {
    let mut chat = chat.to_string();
    for _ in 0..5 {
        if let Some(section) = find_section(config, &chat) {
            return Some(section);
        }
        chat = parent(&chat)?;
    }
    None
}

fn find_section(config: &Value, chat: &str) -> Option<Section> {
    let scopes = &config["preferences"]["epitaxyPrefs"]["dframe-group-scopes"];
    let scopes: Vec<&Value> = match scopes {
        Value::Object(map) => map.values().collect(),
        Value::Array(list) => list.iter().collect(),
        _ => return None,
    };
    let key = format!("code:{chat}");
    scopes.iter().find_map(|scope| {
        let id = scope["assignments"][key.as_str()].as_str()?;
        let name = scope["groups"]
            .as_array()
            .and_then(|groups| groups.iter().find(|g| g["id"] == id))
            .and_then(|g| g["name"].as_str())
            .unwrap_or_default();
        Some(Section { id: id.to_string(), name: name.to_string() })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_section_of_a_chat() {
        let config: Value = serde_json::from_str(
            r#"{"preferences":{"epitaxyPrefs":{"dframe-group-scopes":{"scope-a":{
                "groups":[{"id":"cg-1","name":"Task one"},{"id":"cg-2","name":"Task two"}],
                "assignments":{"code:local_a":"cg-2","code:local_b":"cg-1"},
                "order":[]}}}}}"#,
        )
        .unwrap();
        assert_eq!(find_section(&config, "local_a"), Some(Section { id: "cg-2".into(), name: "Task two".into() }));
        assert_eq!(find_section(&config, "local_b").map(|s| s.name), Some("Task one".into()));
        assert_eq!(find_section(&config, "local_c"), None);
        assert_eq!(find_section(&Value::Null, "local_a"), None);
    }

    #[test]
    fn a_nested_chat_takes_the_section_of_the_chat_it_came_from() {
        let config: Value = serde_json::from_str(
            r#"{"preferences":{"epitaxyPrefs":{"dframe-group-scopes":{"scope-a":{
                "groups":[{"id":"cg-1","name":"Task one"}],
                "assignments":{"code:local_a":"cg-1"}}}}}}"#,
        )
        .unwrap();
        let parent = |chat: &str| match chat {
            "local_child" => Some("local_a".to_string()),
            "local_grandchild" => Some("local_child".to_string()),
            "local_loop" => Some("local_loop".to_string()),
            _ => None,
        };
        assert_eq!(climb(&config, "local_child", parent).map(|s| s.id), Some("cg-1".into()));
        assert_eq!(climb(&config, "local_grandchild", parent).map(|s| s.id), Some("cg-1".into()));
        assert_eq!(climb(&config, "local_orphan", parent), None);
        assert_eq!(climb(&config, "local_loop", parent), None);
    }
}
