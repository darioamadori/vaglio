//! The message that tells the team which pull requests to look at: drafted from the open pull
//! requests on screen, edited in a popup, then posted to Slack, or copied when Slack is not set up.
//!
//! ```text
//! Rework checkout discounts:
//! - api: https://bitbucket.org/ws/api/pull-requests/128
//! - web: https://bitbucket.org/ws/web/pull-requests/57
//! ```

use std::sync::mpsc::Receiver;

use ratatui::layout::Rect;

use crate::app::Group;
use crate::editor::Editor;
use crate::pr::PrStatus;

/// An open pull request, as the message names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrLink {
    pub repo: String,
    pub title: String,
    pub url: String,
}

/// The open pull requests of the groups on screen, in their order.
pub fn open_prs(groups: &[Group]) -> Vec<PrLink> {
    let mut out: Vec<PrLink> = Vec::new();
    for group in groups {
        let Some(PrStatus::Found(pr)) = &group.pr else { continue };
        if pr.state != "OPEN" || pr.url.is_empty() || out.iter().any(|p| p.url == pr.url) {
            continue;
        }
        let repo = match &group.tree {
            Ok(tree) => tree.repo.clone(),
            Err(_) => group.root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        out.push(PrLink { repo, title: pr.title.clone(), url: pr.url.clone() });
    }
    out
}

/// The titles, without their ticket keys, as the description, then one line per pull request.
pub fn draft(prs: &[PrLink]) -> String {
    let mut titles: Vec<String> = Vec::new();
    for pr in prs {
        let title = strip_ticket(&pr.title);
        if !title.is_empty() && !titles.contains(&title) {
            titles.push(title);
        }
    }
    let mut out = titles.join("; ");
    if !out.is_empty() {
        if !out.ends_with([':', '.', '!', '?']) {
            out.push(':');
        }
        out.push('\n');
    }
    for pr in prs {
        out += &format!("- {}: {}\n", pr.repo, pr.url);
    }
    out.trim_end().to_string()
}

/// `AB-12: Rework checkout` → `Rework checkout`; `[AB-12] [AB-13] x` → `x`.
fn strip_ticket(title: &str) -> String {
    let mut rest = title.trim();
    loop {
        let body = rest.trim_start_matches('[');
        let word: String = body.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        if word.is_empty() || crate::review::ticket_keys(&word) != [word.clone()] {
            break;
        }
        rest = body[word.len()..].trim_start_matches(|c: char| "]:-–|/,".contains(c) || c.is_whitespace());
    }
    rest.to_string()
}

/// The popup, open.
pub struct Announce {
    pub editor: Editor,
    /// The pull requests the draft was written from: closing keeps the edits for these.
    pub urls: Vec<String>,
    /// Slack is set up: the button posts; otherwise it copies.
    pub can_send: bool,
    /// Where the message goes, as `#my-team`.
    pub channel: String,
    /// The post under way, off the UI thread.
    pub sending: Option<Receiver<Result<(), String>>>,
    pub error: Option<String>,
    /// Where the last frame drew the text and the two buttons, for clicks.
    pub text_area: Rect,
    pub close_button: Rect,
    pub send_button: Rect,
}

impl Announce {
    pub fn new(urls: Vec<String>, text: &str) -> Announce {
        Announce {
            editor: Editor::new(text),
            urls,
            can_send: crate::slack::configured(),
            channel: crate::slack::channel_label(),
            sending: None,
            error: None,
            text_area: Rect::default(),
            close_button: Rect::default(),
            send_button: Rect::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::git::Tree;
    use crate::pr::Pr;

    fn group(repo: &str, id: u64, title: &str, state: &str) -> Group {
        let tree = Tree {
            root: PathBuf::from(format!("/wt/{repo}/AB-12")),
            repo: repo.into(),
            branch: "feature/AB-12".into(),
            base: "origin/main".into(),
            merge_base: "HEAD".into(),
            head: None,
            files: Vec::new(),
        };
        let url = format!("https://bitbucket.org/ws/{repo}/pull-requests/{id}");
        let pr = Pr { id, title: title.into(), state: state.into(), draft: false, url };
        Group { root: tree.root.clone(), tree: Ok(tree), pr: Some(PrStatus::Found(pr)) }
    }

    #[test]
    fn drafts_one_description_and_a_line_per_open_pull_request() {
        let groups = vec![
            group("api", 128, "AB-12: Rework checkout discounts", "OPEN"),
            group("web", 57, "AB-12: Rework checkout discounts", "OPEN"),
            group("old", 9, "AB-3: Something merged", "MERGED"),
            Group { root: PathBuf::from("/wt/none"), tree: Err("x".into()), pr: None },
        ];
        let prs = open_prs(&groups);
        assert_eq!(prs.len(), 2);
        assert_eq!(
            draft(&prs),
            "Rework checkout discounts:\n\
             - api: https://bitbucket.org/ws/api/pull-requests/128\n\
             - web: https://bitbucket.org/ws/web/pull-requests/57"
        );
    }

    #[test]
    fn different_titles_are_joined() {
        let prs = open_prs(&[group("api", 1, "AB-1 - Faster search.", "OPEN"), group("web", 2, "Search box", "OPEN")]);
        assert!(draft(&prs).starts_with("Faster search.; Search box:\n"));
    }

    #[test]
    fn strips_ticket_keys_only_at_the_start() {
        assert_eq!(strip_ticket("AB-12: Rework"), "Rework");
        assert_eq!(strip_ticket("[AB-12] [CD-3] Rework"), "Rework");
        assert_eq!(strip_ticket("AB-12 / CD-3 – Rework AB-12"), "Rework AB-12");
        assert_eq!(strip_ticket("Rework AB-12"), "Rework AB-12");
        assert_eq!(strip_ticket("Fix-up of the cart"), "Fix-up of the cart");
    }
}
