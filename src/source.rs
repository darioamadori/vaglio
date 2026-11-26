//! Which worktrees vaglio shows.
//!
//! Inside herdr it follows the chat of its tab. A herdr plugin and its Claude Code hook write the worktree that tab's Claude is working in to `<state>/tabs/<tab id>` (the file
//! yazi follows too), and append every worktree any chat of the workspace works in to
//! `<state>/spaces/<workspace id>`. The tab's worktree comes first and is where the selection
//! lands; the rest of the workspace follows, for a task spread over several repos. With neither,
//! the list is empty until a chat starts one: a main checkout is not a task's work. The design
//! documents the workspace's chats wrote are listed in `<state>/docs/<workspace id>` (see `docs`).
//! A workspace where `/pr-review` ran has `<state>/review/<workspace id>`: its pull request joins
//! the list for a repo the workspace has no worktree in (see `review`).
//!
//! In the Terminal panel of the Claude desktop app it follows the chat it was opened beside (see
//! `claude_app`): the workspace is the sidebar Section that chat is filed under, and the `ws` tool
//! keeps its state in `<worktrees>/.workspaces/<section id>.json`, `{"name", "worktrees": [{"path",
//! …}], "current"}`, `current` being the worktree a chat of the Section wrote in last. Every chat
//! of the Section writes to that one list, so vaglio shows the work of all of them. Beside it,
//! `<section id>.docs` lists the design documents (as `docs` reads them) and `<section id>.review`
//! holds what `/pr-review` was last run with. `VAGLIO_CHAT=<chat id>` names the chat instead.
//!
//! Paths given on the command line replace all of that. Anywhere else, with no paths, vaglio
//! shows the repo it was started in.

use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

use crate::claude_app;

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

pub fn worktrees_dir() -> PathBuf {
    crate::config::get().worktrees.clone()
}

fn state_dir() -> PathBuf {
    crate::config::get().state_dir.clone()
}

/// Where `ws` keeps the state of every Section of the Claude desktop app.
fn workspaces_dir() -> PathBuf {
    worktrees_dir().join(".workspaces")
}

#[derive(Clone, Debug)]
pub enum Source {
    Paths(Vec<PathBuf>),
    Workspace { id: String, tab: Option<PathBuf>, space: PathBuf, docs: PathBuf, review: PathBuf, cwd: PathBuf },
    /// A chat of the Claude desktop app, by its `local_…` id.
    Chat(String),
    Cwd(PathBuf),
}

impl Source {
    pub fn from_env(args: Vec<String>) -> Source {
        let cwd = std::env::current_dir().unwrap_or_default();
        if !args.is_empty() {
            return Source::Paths(args.into_iter().map(|a| cwd.join(a)).collect());
        }
        match std::env::var("HERDR_WORKSPACE_ID") {
            Ok(id) if !id.is_empty() => {
                let state = state_dir();
                let space = state.join("spaces").join(id.replace(':', "_"));
                let docs = state.join("docs").join(id.replace(':', "_"));
                let review = state.join("review").join(id.replace(':', "_"));
                let tab = std::env::var("HERDR_TAB_ID").ok().filter(|t| !t.is_empty());
                let tab = tab.map(|t| state.join("tabs").join(t.replace(':', "_")));
                Source::Workspace { id, tab, space, docs, review, cwd }
            }
            _ => {
                let named = std::env::var("VAGLIO_CHAT").ok().filter(|c| !c.is_empty());
                match named.or_else(|| claude_app::inside().then(claude_app::focused_chat).flatten()) {
                    Some(chat) => Source::Chat(chat),
                    None => Source::Cwd(cwd),
                }
            }
        }
    }

    /// The Section of a desktop chat, read again every time: the chat may be filed or moved.
    fn section(&self) -> Option<claude_app::Section> {
        let Source::Chat(chat) = self else { return None };
        claude_app::section_of(chat)
    }

    /// The state files to watch besides the worktrees themselves.
    pub fn state_files(&self) -> Vec<PathBuf> {
        match self {
            Source::Workspace { tab, space, docs, review, .. } => tab.iter().chain([space, docs, review]).cloned().collect(),
            // Its directory is what gets watched: `ws` replaces the files, and other Sections'
            // files changing only cost a round.
            Source::Chat(_) => vec![workspaces_dir().join("section.json")],
            _ => Vec::new(),
        }
    }

    pub fn roots(&self) -> Roots {
        let mut roots = Roots::default();
        match self {
            Source::Paths(paths) => paths.iter().filter_map(|p| crate::git::toplevel(p)).for_each(|p| roots.push(p)),
            Source::Cwd(cwd) => roots.list.extend(crate::git::toplevel(cwd)),
            Source::Workspace { tab, space, cwd, .. } => {
                let tab_wt = tab.as_ref().and_then(|f| read_list(f).into_iter().next());
                // A pane opened straight on a worktree is that chat's until the hook says otherwise.
                let own = tab_wt.or_else(|| crate::git::toplevel(cwd).filter(|t| t.starts_with(worktrees_dir())));
                if let Some(own) = own {
                    roots.current = Some(own.clone());
                    roots.push(own);
                }
                read_list(space).into_iter().for_each(|p| roots.push(p));
            }
            Source::Chat(_) => {
                let Some(section) = self.section() else { return roots };
                let state = read_json(&workspaces_dir().join(format!("{}.json", section.id)));
                let (list, current) = section_worktrees(&state);
                if let Some(current) = current {
                    roots.current = Some(current.clone());
                    roots.push(current);
                }
                list.into_iter().for_each(|p| roots.push(p));
            }
        }
        roots
    }

    /// What `/pr-review` was last run with in this workspace; `None` if it never was.
    pub fn review_args(&self) -> Option<String> {
        match self {
            Source::Workspace { review, .. } => std::fs::read_to_string(review).ok(),
            Source::Chat(_) => std::fs::read_to_string(workspaces_dir().join(format!("{}.review", self.section()?.id))).ok(),
            _ => None,
        }
    }

    /// The workspace's design documents; `None` outside herdr, where there is no list to read.
    pub fn docs(&self) -> Option<Vec<crate::docs::Doc>> {
        match self {
            Source::Workspace { docs, .. } => Some(crate::docs::read(docs)),
            Source::Chat(_) => Some(crate::docs::read(&workspaces_dir().join(format!("{}.docs", self.section()?.id)))),
            _ => None,
        }
    }

    /// The herdr workspace label or the Section name, for the header.
    pub fn label(&self) -> Option<String> {
        if let Source::Chat(_) = self {
            return self.section().map(|s| s.name).filter(|n| !n.is_empty());
        }
        let Source::Workspace { id, .. } = self else { return None };
        let herdr = std::env::var("HERDR_BIN_PATH").unwrap_or_else(|_| "herdr".into());
        let out = Command::new(herdr).args(["workspace", "list"]).output().ok()?;
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
        json["result"]["workspaces"]
            .as_array()?
            .iter()
            .find(|w| w["workspace_id"] == id.as_str())?["label"]
            .as_str()
            .map(str::to_string)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roots {
    pub list: Vec<PathBuf>,
    /// The worktree this tab's chat is working in, when it has one.
    pub current: Option<PathBuf>,
}

impl Roots {
    fn push(&mut self, p: PathBuf) {
        if !self.list.contains(&p) {
            self.list.push(p);
        }
    }
}

fn read_json(file: &PathBuf) -> Value {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

/// A Section's worktrees, in the order they joined, and the one written in last; worktrees
/// removed since drop out.
fn section_worktrees(state: &Value) -> (Vec<PathBuf>, Option<PathBuf>) {
    let list: Vec<PathBuf> = state["worktrees"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["path"].as_str())
        .map(PathBuf::from)
        .filter(|p| p.join(".git").exists())
        .collect();
    let current = state["current"].as_str().map(PathBuf::from).filter(|c| list.contains(c));
    (list, current)
}

/// A state file's paths, one per line; worktrees removed since they were written drop out.
fn read_list(file: &PathBuf) -> Vec<PathBuf> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.join(".git").exists())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_section_lists_its_live_worktrees_and_the_one_written_last() {
        let dir = std::env::temp_dir().join(format!("vaglio-section-{}", std::process::id()));
        let (a, b, gone) = (dir.join("api/AB-1"), dir.join("web/AB-2"), dir.join("web/AB-3"));
        for wt in [&a, &b] {
            std::fs::create_dir_all(wt).unwrap();
            std::fs::write(wt.join(".git"), "gitdir: x").unwrap();
        }
        let state = serde_json::json!({
            "worktrees": [{"path": a}, {"path": gone}, {"path": b}],
            "current": b,
        });
        assert_eq!(section_worktrees(&state), (vec![a.clone(), b.clone()], Some(b.clone())));
        // A worktree written in last but removed since is not the current one.
        let state = serde_json::json!({"worktrees": [{"path": a}], "current": gone});
        assert_eq!(section_worktrees(&state), (vec![a.clone()], None));
        assert_eq!(section_worktrees(&Value::Null), (Vec::new(), None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
