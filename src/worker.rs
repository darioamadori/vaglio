//! Re-reads the worktrees in the background: at once when a file in them changes, and every
//! few seconds regardless, since commits land in git dirs that are not always watched. Pull
//! requests are asked for far less often, and never hold up the file list.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use notify::{EventKind, RecursiveMode, Watcher};

use crate::app::{Group, Snapshot};
use crate::jira::{self, Ticket};
use crate::pr::{self, PrStatus};
use crate::review::{self, Target};
use crate::source::Source;

/// Why the worker should look again.
pub enum Poke {
    /// A file changed.
    Files,
    /// The user asked: re-read the pull requests too.
    All,
}

const EVERY: Duration = Duration::from_secs(3);
/// Claude writes a file in several events: wait for the burst to end before reading.
const SETTLE: Duration = Duration::from_millis(200);
const PR_EVERY: Duration = Duration::from_secs(60);
/// How often a pane reads the answers every vaglio shares (`cache`). How often they are asked
/// for is up to `pr::status` and `jira::status`.
const ANSWERS_EVERY: Duration = Duration::from_secs(15);
/// A review whose branch was not found yet: the chat may be about to fetch it or check it out.
const REVIEW_RETRY: Duration = Duration::from_secs(20);

/// Directories whose churn never shows in a diff. `.git` too: commits are caught by the timer.
const NOISE: &[&str] = &[
    ".git", "node_modules", ".venv", "target", "__pycache__", ".ruff_cache", ".pytest_cache", ".mypy_cache", ".turbo", "dist",
];

fn is_noise(path: &Path) -> bool {
    path.components().any(|c| NOISE.contains(&c.as_os_str().to_string_lossy().as_ref()))
}

/// A group as its target stands now; the pull request is looked up separately.
pub fn load_group(target: &Target) -> Group {
    let (root, tree) = match target {
        Target::Live(root) => (root.clone(), crate::git::load(root).map_err(|e| e.to_string())),
        Target::Ref { root, head, base } => (root.clone(), crate::git::load_ref(root, head, base).map_err(|e| e.to_string())),
        Target::Missing { what, why } => (PathBuf::from(what), Err(why.clone())),
    };
    Group { root, tree, pr: None }
}

/// What to show: the workspace's worktrees, always, plus the pull request under review for a
/// repo the workspace has none in (one checkout per repo). The flag says a review group is shown.
/// `resolved` caches the review's resolution, which may fetch; `refresh` forces a new one.
pub fn targets(source: &Source, resolved: &mut Option<(String, Instant, Vec<Target>)>, refresh: bool) -> (Vec<Target>, Option<PathBuf>, bool) {
    let roots = source.roots();
    let list: Vec<Target> = roots.list.into_iter().map(Target::Live).collect();
    let Some(args) = source.review_args() else {
        return (list, roots.current, false);
    };
    let stale = match resolved.as_ref() {
        None => true,
        Some((prev, at, found)) => {
            *prev != args
                || refresh
                || (found.iter().any(Target::is_missing) && at.elapsed() > REVIEW_RETRY)
                // Re-fetch now and then: the pull request may get new commits during the review.
                || (found.iter().any(|t| matches!(t, Target::Ref { .. })) && at.elapsed() > PR_EVERY)
        }
    };
    if stale {
        let found = review::resolve(&args);
        *resolved = Some((args, Instant::now(), found));
    }
    let review = resolved.as_ref().map(|(_, _, found)| found.as_slice()).unwrap_or_default();
    let (list, in_review) = with_review(list, review);
    (list, roots.current, in_review)
}

/// The workspace's targets followed by the review's for the repos they leave out. A review
/// that found nothing shows only in a workspace with nothing else to show.
fn with_review(mut list: Vec<Target>, review: &[Target]) -> (Vec<Target>, bool) {
    let shown: Vec<_> = list.iter().filter_map(review::repo_of).collect();
    let empty = list.is_empty();
    let extra: Vec<Target> = review
        .iter()
        .filter(|t| match review::repo_of(t) {
            Some(repo) => !shown.contains(&repo),
            None => empty,
        })
        .cloned()
        .collect();
    let in_review = !extra.is_empty();
    list.extend(extra);
    (list, in_review)
}

pub fn spawn(source: Source, out: Sender<Snapshot>, poke: Sender<Poke>, pokes: Receiver<Poke>) {
    std::thread::spawn(move || run(source, out, poke, pokes));
}

fn run(source: Source, out: Sender<Snapshot>, poke: Sender<Poke>, pokes: Receiver<Poke>) {
    let mut watcher = {
        let poke = poke.clone();
        notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            let Ok(event) = res else { return };
            if matches!(event.kind, EventKind::Access(_)) || event.paths.iter().all(|p| is_noise(p)) {
                return;
            }
            let _ = poke.send(Poke::Files);
        })
        .ok()
    };
    let mut watched: Vec<PathBuf> = Vec::new();
    if let Some(w) = watcher.as_mut() {
        // The directories, not the files: the hook replaces them, and a new one must count too.
        for file in source.state_files() {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
                let _ = w.watch(dir, RecursiveMode::NonRecursive);
            }
        }
    }

    let mut ticket: Option<(Instant, Ticket)> = None;
    let mut prs: HashMap<(PathBuf, String), (Instant, PrStatus)> = HashMap::new();
    let mut resolved = None;
    let mut refresh = false;
    loop {
        let force = std::mem::take(&mut refresh);
        let (targets, current, in_review) = targets(&source, &mut resolved, force);
        let roots: Vec<PathBuf> =
            targets.iter().filter_map(|t| if let Target::Live(p) = t { Some(p.clone()) } else { None }).collect();
        if let Some(w) = watcher.as_mut() {
            for gone in watched.iter().filter(|p| !roots.contains(p)) {
                let _ = w.unwatch(gone);
            }
            for root in roots.iter().filter(|r| !watched.contains(r)) {
                let _ = w.watch(root, RecursiveMode::Recursive);
            }
        }
        watched = roots.clone();

        // Every round: a rename in herdr must show, and asking herdr takes a few milliseconds.
        let label = source.label();
        let key = label.as_deref().and_then(jira::key_in);
        if ticket.as_ref().map(|(_, t)| &t.key) != key.as_ref() {
            ticket = key.map(|key| (Instant::now(), Ticket { url: None, status: None, key }));
        }
        let mut groups: Vec<Group> = targets
            .iter()
            .map(|target| {
                let mut group = load_group(target);
                let key = group.tree.as_ref().ok().map(|t| (group.root.clone(), t.branch.clone()));
                group.pr = key.and_then(|k| prs.get(&k)).map(|(_, s)| s.clone());
                group
            })
            .collect();
        let docs = source.docs();
        let snapshot = |groups: Vec<Group>, docs, ticket: &Option<(Instant, Ticket)>| Snapshot {
            label: label.clone(),
            ticket: ticket.as_ref().map(|(_, t)| t.clone()),
            current: current.clone(),
            groups,
            docs,
            review: in_review,
        };
        if out.send(snapshot(groups.clone(), docs.clone(), &ticket)).is_err() {
            return;
        }

        // `None` from a lookup: another vaglio is asking right now, and its answer is read next round.
        let mut changed = false;
        if let Some((at, t)) = ticket.as_mut() {
            if force || t.status.is_none() || at.elapsed() > ANSWERS_EVERY {
                if let Some(status) = jira::status(&t.key, force) {
                    changed |= t.status.as_ref() != Some(&status);
                    t.status = Some(status);
                    *at = Instant::now();
                }
                if t.url.is_none() {
                    t.url = jira::browse_url(&t.key);
                    changed |= t.url.is_some();
                }
            }
        }
        for group in groups.iter_mut() {
            let Ok(tree) = &group.tree else { continue };
            let key = (group.root.clone(), tree.branch.clone());
            if !force && prs.get(&key).is_some_and(|(at, _)| at.elapsed() < ANSWERS_EVERY) {
                continue;
            }
            let Some(status) = pr::status(&group.root, &tree.branch, force) else { continue };
            changed |= group.pr.as_ref() != Some(&status);
            prs.insert(key, (Instant::now(), status.clone()));
            group.pr = Some(status);
        }
        if changed && out.send(snapshot(groups, docs, &ticket)).is_err() {
            return;
        }

        let mut on_poke = |poke: Poke| {
            if matches!(poke, Poke::All) {
                refresh = true;
            }
        };
        match pokes.recv_timeout(EVERY) {
            Ok(poke) => {
                on_poke(poke);
                std::thread::sleep(SETTLE);
                while let Ok(poke) = pokes.try_recv() {
                    on_poke(poke);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::worktrees_dir;

    #[test]
    fn a_review_never_hides_the_workspace() {
        let wt = |repo: &str, name: &str| Target::Live(worktrees_dir().join(repo).join(name));
        let space = vec![wt("api", "AB-1-x"), wt("web", "AB-2-y")];
        let other = Target::Ref { root: PathBuf::from("/src/docs"), head: "origin/AB-4".into(), base: "origin/main".into() };
        let missing = Target::Missing { what: "AB-9".into(), why: "?".into() };

        // The pull request written here: nothing changes.
        assert_eq!(with_review(space.clone(), &[wt("web", "AB-2-y")]), (space.clone(), false));
        // Another pull request of a repo already shown: the workspace's worktree stays the one.
        assert_eq!(with_review(space.clone(), &[wt("web", "AB-3-z")]), (space.clone(), false));
        // A repo the workspace has no worktree in joins the list, after the workspace's.
        assert_eq!(with_review(space.clone(), &[other.clone()]), ([space.clone(), vec![other.clone()]].concat(), true));
        // A workspace opened just to review shows the review, or why it is missing.
        assert_eq!(with_review(Vec::new(), &[other.clone()]), (vec![other], true));
        assert_eq!(with_review(Vec::new(), &[missing.clone()]), (vec![missing.clone()], true));
        assert_eq!(with_review(space.clone(), &[missing]), (space, false));
    }
}
