//! What is on screen and how keys move it. Git work happens in `worker`; this only arranges it.

use std::path::PathBuf;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Rect};
use unicode_width::UnicodeWidthChar;

use crate::announce::{self, Announce};
use crate::diff::{self, Kind, Row};
use crate::docs::Doc;
use crate::git::{self, FileChange, Tree};
use crate::jira::{Ticket, TicketStatus};
use crate::pr::PrStatus;

#[derive(Clone)]
pub struct Group {
    pub root: PathBuf,
    pub tree: Result<Tree, String>,
    /// `None` until the first lookup answers.
    pub pr: Option<PrStatus>,
}

pub struct Snapshot {
    pub label: Option<String>,
    /// The Jira ticket the label names, if it names one.
    pub ticket: Option<Ticket>,
    /// The worktree this tab's chat is in.
    pub current: Option<PathBuf>,
    pub groups: Vec<Group>,
    /// The workspace's design documents; `None` when vaglio runs outside herdr.
    pub docs: Option<Vec<Doc>>,
    /// A group of the list is the pull request under review.
    pub review: bool,
}

/// What the cursor is on: a file, or the design documents row pinned under the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Sel {
    /// Kept as root + path so a refresh that reorders the list does not move it.
    File(PathBuf, String),
    Docs,
}

/// What the back button left, for the forward button to return to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// A diff, at the line it was scrolled to.
    Diff { root: PathBuf, path: String, full: bool, wrap: bool, scroll: usize },
    /// The design documents list, on the selected one.
    Docs(usize),
}

/// One line of the file list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Header(usize),
    /// The branch, under the header.
    Branch(usize),
    /// The pull request line under the branch.
    Pr(usize),
    /// A directory's name over its files, given by its first file.
    Dir(usize, usize),
    File(usize, usize),
    /// A worktree with nothing changed, or one git could not read.
    Empty(usize),
    /// A blank line, between a header and its files and between worktrees.
    Gap,
}

/// `libs/x/y.py` → `libs/x`; a file at the root → "".
pub fn dir_of(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

pub struct App {
    pub label: Option<String>,
    pub ticket: Option<Ticket>,
    pub current: Option<PathBuf>,
    pub groups: Vec<Group>,
    pub items: Vec<Item>,
    pub selected: Option<Sel>,
    pub list_scroll: usize,
    pub view: Option<DiffView>,
    pub docs: Option<Vec<Doc>>,
    /// The design documents list, open, with the index of the selected one.
    pub docs_view: Option<usize>,
    pub loaded: bool,
    pub review: bool,
    /// A short message in the footer, such as what `p` did.
    pub flash: Option<(String, std::time::Instant)>,
    /// A draft pull request `p` is creating: the push and the API call run off the UI thread.
    pub creating: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    /// Where the last frame drew the list, the documents row and the documents list (with the
    /// index of its top line), so a click can be told apart.
    pub list_area: Rect,
    pub docs_row_area: Option<Rect>,
    pub docs_area: Rect,
    pub docs_top: usize,
    /// The message to the team about the open pull requests, while its popup is open.
    pub announce: Option<Announce>,
    /// The text the popup was closed with, and the pull requests it was written for.
    pub announce_kept: Option<(Vec<String>, String)>,
    /// Where the last frame drew the button that opens the popup.
    pub announce_button: Option<Rect>,
    /// Where the forward button goes: the screen the back button (or Esc) last left.
    pub forward: Option<Place>,
    /// Where the last frame drew the back and forward buttons, enabled or not: a click on a faint
    /// one must not fall through to the title under it.
    pub back_button: Option<Rect>,
    pub forward_button: Option<Rect>,
}

impl App {
    pub fn new() -> App {
        App {
            label: None,
            ticket: None,
            current: None,
            groups: Vec::new(),
            items: Vec::new(),
            selected: None,
            list_scroll: 0,
            view: None,
            docs: None,
            docs_view: None,
            loaded: false,
            review: false,
            flash: None,
            creating: None,
            list_area: Rect::default(),
            docs_row_area: None,
            docs_area: Rect::default(),
            docs_top: 0,
            announce: None,
            announce_kept: None,
            announce_button: None,
            forward: None,
            back_button: None,
            forward_button: None,
        }
    }

    pub fn tree(&self, g: usize) -> Option<&Tree> {
        self.groups.get(g).and_then(|g| g.tree.as_ref().ok())
    }

    pub fn file(&self, item: Item) -> Option<(&Tree, &FileChange)> {
        let Item::File(g, f) = item else { return None };
        let tree = self.tree(g)?;
        Some((tree, tree.files.get(f)?))
    }

    pub fn apply(&mut self, snap: Snapshot) {
        self.loaded = true;
        self.review = snap.review;
        self.label = snap.label;
        self.ticket = snap.ticket;
        // The chat moved to another worktree: follow it there, as yazi does.
        let moved = snap.current.is_some() && snap.current != self.current;
        self.current = snap.current;
        self.groups = snap.groups;
        self.docs = snap.docs;
        match (&self.docs, self.docs_view) {
            (None, _) => self.docs_view = None,
            (Some(docs), Some(i)) => self.docs_view = Some(i.min(docs.len().saturating_sub(1))),
            _ => {}
        }
        self.items.clear();
        // Each worktree: its header, branch and pull request, then its files under their
        // directories, the files at the root first.
        for (g, group) in self.groups.iter().enumerate() {
            if g > 0 {
                self.items.push(Item::Gap);
            }
            self.items.push(Item::Header(g));
            let Ok(t) = &group.tree else {
                self.items.push(Item::Empty(g));
                continue;
            };
            self.items.extend([Item::Branch(g), Item::Pr(g)]);
            if t.files.is_empty() {
                self.items.push(Item::Empty(g));
                continue;
            }
            self.items.push(Item::Gap);
            let mut order: Vec<usize> = (0..t.files.len()).collect();
            order.sort_by_key(|&f| (dir_of(&t.files[f].path), &t.files[f].path));
            let mut last = None;
            for f in order {
                let dir = dir_of(&t.files[f].path);
                if !dir.is_empty() && last != Some(dir) {
                    self.items.push(Item::Dir(g, f));
                }
                last = Some(dir);
                self.items.push(Item::File(g, f));
            }
        }
        if moved {
            self.view = None;
            let root = self.current.clone();
            let first = self.files().find(|&i| self.file(i).is_some_and(|(t, _)| Some(&t.root) == root.as_ref()));
            self.selected = first.and_then(|i| self.key(i));
            self.list_scroll = 0;
        }
        if !self.selection_valid() {
            let first = self.files().next();
            self.selected = first.and_then(|i| self.key(i));
        }
        // The open file may have changed under Claude's hands: redraw it where it stands.
        if let Some(view) = &self.view {
            let current = self
                .groups
                .iter()
                .filter_map(|g| g.tree.as_ref().ok())
                .find(|t| t.root == view.root)
                .and_then(|t| t.files.iter().find(|f| f.path == view.file.path).map(|f| (t.clone(), f.clone())));
            if let Some((tree, file)) = current {
                if file != view.file || tree.merge_base != view.merge_base {
                    let (scroll, full, wrap) = (view.scroll, view.full, view.wrap);
                    let mut fresh = DiffView::open(&tree, &file, full, wrap);
                    fresh.scroll = scroll;
                    self.view = Some(fresh);
                }
            }
        }
    }

    fn key(&self, item: Item) -> Option<Sel> {
        self.file(item).map(|(t, f)| Sel::File(t.root.clone(), f.path.clone()))
    }

    fn files(&self) -> impl Iterator<Item = Item> + '_ {
        self.items.iter().copied().filter(|i| matches!(i, Item::File(..)))
    }

    /// Everything the cursor can stop on, top to bottom: the files, then the documents row.
    fn stops(&self) -> Vec<Sel> {
        let mut stops: Vec<Sel> = self.files().filter_map(|i| self.key(i)).collect();
        if self.docs.is_some() {
            stops.push(Sel::Docs);
        }
        stops
    }

    fn selection_valid(&self) -> bool {
        match &self.selected {
            Some(Sel::Docs) => self.docs.is_some(),
            Some(Sel::File(..)) => self.selected_index().is_some(),
            None => false,
        }
    }

    pub fn docs_selected(&self) -> bool {
        self.selected == Some(Sel::Docs)
    }

    /// The selected file's line in the list.
    pub fn selected_index(&self) -> Option<usize> {
        let Some(Sel::File(root, path)) = self.selected.as_ref() else { return None };
        self.items.iter().position(|&i| self.file(i).is_some_and(|(t, f)| &t.root == root && &f.path == path))
    }

    pub fn file_count(&self) -> usize {
        self.files().count()
    }

    /// Moves the selection by `delta` files, skipping headers; past the last file is the
    /// documents row.
    pub fn move_by(&mut self, delta: isize) {
        let stops = self.stops();
        if stops.is_empty() {
            return;
        }
        let at = self.selected.as_ref().and_then(|s| stops.iter().position(|x| x == s)).unwrap_or(0);
        let next = (at as isize + delta).clamp(0, stops.len() as isize - 1) as usize;
        self.selected = Some(stops[next].clone());
    }

    pub fn select_edge(&mut self, last: bool) {
        let files: Vec<Item> = self.files().collect();
        let pick = if last { files.last() } else { files.first() };
        self.selected = pick.and_then(|&i| self.key(i));
    }

    pub fn open(&mut self) {
        if self.docs_selected() {
            self.docs_view = Some(0);
            self.forward = None;
            return;
        }
        let Some(i) = self.selected_index() else { return };
        let Some((tree, file)) = self.file(self.items[i]) else { return };
        let (full, wrap) = self.view.as_ref().map_or((true, true), |v| (v.full, v.wrap));
        let mut view = DiffView::open(tree, file, full, wrap);
        view.jump_to_first_change = true;
        self.view = Some(view);
        self.forward = None;
    }

    /// The back button has somewhere to go: out of a diff or the documents list, to the list.
    pub fn can_go_back(&self) -> bool {
        self.view.is_some() || self.docs_view.is_some()
    }

    pub fn can_go_forward(&self) -> bool {
        self.forward.is_some() && !self.can_go_back()
    }

    /// Back to the list, from a diff or from the documents list, remembering where for
    /// `go_forward`. Nothing on the list itself.
    pub fn back(&mut self) {
        if let Some(view) = self.view.take() {
            let DiffView { root, file, full, wrap, scroll, .. } = view;
            self.forward = Some(Place::Diff { root, path: file.path, full, wrap, scroll });
        } else if let Some(i) = self.docs_view.take() {
            self.forward = Some(Place::Docs(i));
        }
    }

    /// Returns where the back button came from: the same diff at the same line, or the documents
    /// list on the same document.
    pub fn go_forward(&mut self) {
        if !self.can_go_forward() {
            return;
        }
        match self.forward.take() {
            Some(Place::Docs(i)) if self.docs.is_some() => {
                self.selected = Some(Sel::Docs);
                self.docs_view = Some(i);
                self.move_doc(0);
            }
            Some(Place::Diff { root, path, full, wrap, scroll }) => {
                let found = self
                    .groups
                    .iter()
                    .filter_map(|g| g.tree.as_ref().ok())
                    .find(|t| t.root == root)
                    .and_then(|t| t.files.iter().find(|f| f.path == path).map(|f| (t.clone(), f.clone())));
                let Some((tree, file)) = found else {
                    self.flash = Some((format!("{path} non è più tra i file cambiati"), std::time::Instant::now()));
                    return;
                };
                let mut view = DiffView::open(&tree, &file, full, wrap);
                view.scroll = scroll;
                self.view = Some(view);
                self.selected = Some(Sel::File(root, path));
            }
            _ => {}
        }
    }

    /// The group whose pull request `p` opens: the open diff's, or the selected file's.
    fn current_group_index(&self) -> Option<usize> {
        let root = match (&self.view, &self.selected) {
            (Some(view), _) => &view.root,
            (None, Some(Sel::File(root, _))) => root,
            (None, _) => return (!self.groups.is_empty()).then_some(0),
        };
        self.groups.iter().position(|g| &g.root == root)
    }

    pub fn open_pr(&mut self) {
        self.open_pr_of(self.current_group_index());
    }

    fn open_pr_of(&mut self, group: Option<usize>) {
        let msg = match self.groups.get(group.unwrap_or(usize::MAX)).map(|g| (g, g.pr.as_ref())) {
            None => "nessun worktree".to_string(),
            Some((_, None)) => "PR: sto ancora chiedendo".to_string(),
            Some((g, Some(status))) => match (status.web_url(), status) {
                (Some(url), PrStatus::Found(pr)) => {
                    if crate::pr::open(url) { format!("aperta #{}", pr.id) } else { format!("non riesco ad aprire {url}") }
                }
                (_, PrStatus::Missing { .. }) if self.creating.is_some() => "sto già creando la PR draft…".to_string(),
                (_, PrStatus::Missing { .. }) => {
                    let branch = g.tree.as_ref().map(|t| t.branch.clone()).unwrap_or_default();
                    let (root, (tx, rx)) = (g.root.clone(), std::sync::mpsc::channel());
                    let name = branch.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(crate::pr::create_draft(&root, &name, None, ""));
                    });
                    self.creating = Some(rx);
                    format!("push di {branch} e PR draft in corso…")
                }
                (Some(url), _) => {
                    if crate::pr::open(url) { "aperta".to_string() } else { format!("non riesco ad aprire {url}") }
                }
                (None, PrStatus::NoCredentials) => "PR: manca il token Bitbucket (vedi README)".to_string(),
                (None, PrStatus::OnBase) => "sei sul branch di integrazione: niente PR da aprire".to_string(),
                (None, PrStatus::NoHost) => "PR: origin non è né Bitbucket né GitHub".to_string(),
                (None, PrStatus::Error(e)) => e.clone(),
                (None, _) => String::new(),
            },
        };
        self.flash = Some((msg, std::time::Instant::now()));
    }

    /// The draft pull request `p` was creating, once it is there: opened in the browser. True when
    /// one was created, so the caller re-reads the pull requests.
    pub fn collect_created(&mut self) -> bool {
        let Some(rx) = &self.creating else { return false };
        let Ok(result) = rx.try_recv() else { return false };
        self.creating = None;
        let (msg, created) = match result {
            Ok(url) if crate::pr::open(&url) => ("PR draft creata e aperta".to_string(), true),
            Ok(url) => (format!("PR draft creata: {url}"), true),
            Err(e) => (e, false),
        };
        self.flash = Some((msg, std::time::Instant::now()));
        created
    }

    /// Opens the ticket the workspace is named after.
    pub fn open_ticket(&mut self) {
        let msg = match &self.ticket {
            None => "il nome del workspace non contiene un ticket".to_string(),
            Some(Ticket { url: Some(url), key, .. }) => {
                if crate::pr::open(url) { format!("aperto {key}") } else { format!("non riesco ad aprire {url}") }
            }
            Some(Ticket { status: Some(TicketStatus::Error(e)), .. }) => e.clone(),
            Some(_) => "Jira: manca il sito (vedi README)".to_string(),
        };
        self.flash = Some((msg, std::time::Instant::now()));
    }

    /// Copies the path of the selected (or open) file, relative to its worktree; in the
    /// documents list, the selected document's link or path.
    pub fn copy_path(&mut self) {
        let doc = self.docs_view.and_then(|i| self.docs.as_ref()?.get(i)).map(|d| d.target.clone());
        let path = match (&self.view, &self.selected) {
            _ if doc.is_some() => doc,
            (Some(view), _) => Some(view.file.path.clone()),
            (None, Some(Sel::File(_, path))) => Some(path.clone()),
            (None, _) => None,
        };
        let msg = match path {
            None => "nessun file selezionato".to_string(),
            Some(path) => match crate::clipboard::copy(&path) {
                true => format!("copiato {path}"),
                false => "non riesco a copiare negli appunti".to_string(),
            },
        };
        self.flash = Some((msg, std::time::Instant::now()));
    }

    /// Builds the open diff again where it stands, for its colours after a theme switch.
    pub fn repaint_view(&mut self) {
        let Some(view) = self.view.take() else { return };
        let tree = self.groups.iter().filter_map(|g| g.tree.as_ref().ok()).find(|t| t.root == view.root).cloned();
        let Some(tree) = tree else {
            self.view = Some(view);
            return;
        };
        let mut fresh = DiffView::open(&tree, &view.file, view.full, view.wrap);
        fresh.scroll = view.scroll;
        self.view = Some(fresh);
    }

    /// Switches the open diff between the whole file and the hunks alone.
    pub fn toggle_full(&mut self) {
        let Some(view) = self.view.take() else { return };
        let tree = self.groups.iter().filter_map(|g| g.tree.as_ref().ok()).find(|t| t.root == view.root).cloned();
        let Some(tree) = tree else {
            self.view = Some(view);
            return;
        };
        let mut fresh = DiffView::open(&tree, &view.file, !view.full, view.wrap);
        fresh.jump_to_first_change = true;
        self.view = Some(fresh);
    }

    /// Opens the next or previous file without going back to the list.
    pub fn step_file(&mut self, delta: isize) {
        self.move_by(delta);
        if self.docs_selected() {
            self.move_by(-1);
        }
        self.open();
    }

    /// A left click: selects what is under it, and opens it when it was already selected. On a
    /// pull request line, opens that pull request.
    pub fn click(&mut self, column: u16, row: u16) {
        let hit = |r: Rect| r.contains(Position { x: column, y: row });
        if let Some(a) = self.announce.as_mut() {
            if hit(a.close_button) {
                self.close_announce();
            } else if hit(a.send_button) {
                self.submit_announce();
            } else if hit(a.text_area) {
                a.editor.click(column - a.text_area.x, row - a.text_area.y, a.text_area.width);
            }
            return;
        }
        if self.announce_button.is_some_and(hit) {
            self.open_announce();
            return;
        }
        if self.back_button.is_some_and(hit) {
            return self.back();
        }
        if self.forward_button.is_some_and(hit) {
            return self.go_forward();
        }
        if self.docs_view.is_some() {
            let n = self.docs.as_ref().map_or(0, Vec::len);
            let i = self.docs_top + row.saturating_sub(self.docs_area.y) as usize;
            if !hit(self.docs_area) || i >= n {
                return;
            }
            if self.docs_view == Some(i) {
                self.open_doc();
            } else {
                self.docs_view = Some(i);
            }
            return;
        }
        if self.view.is_some() {
            return;
        }
        // The title line: the workspace's name, and the ticket it names.
        if row == 0 {
            if self.ticket.is_some() {
                self.open_ticket();
            }
            return;
        }
        if self.docs_row_area.is_some_and(hit) {
            if self.docs_selected() {
                self.open();
            } else {
                self.selected = Some(Sel::Docs);
            }
            return;
        }
        if !hit(self.list_area) {
            return;
        }
        let Some(&item) = self.items.get(self.list_scroll + (row - self.list_area.y) as usize) else { return };
        match item {
            Item::File(..) => {
                let key = self.key(item);
                if key.is_some() && key == self.selected {
                    self.open();
                } else {
                    self.selected = key;
                }
            }
            Item::Header(g) | Item::Branch(g) | Item::Pr(g) | Item::Empty(g) => {
                let first = self.files().find(|&i| matches!(i, Item::File(fg, _) if fg == g));
                if let Some(first) = first {
                    self.selected = self.key(first);
                }
                if matches!(item, Item::Pr(_)) {
                    self.open_pr_of(Some(g));
                }
            }
            Item::Dir(g, f) => self.selected = self.key(Item::File(g, f)),
            Item::Gap => {}
        }
    }

    /// Opens the popup with the message for the team, drafted from the open pull requests, or
    /// with the text it was closed with if they are still the same ones.
    pub fn open_announce(&mut self) {
        if self.announce.is_some() {
            return;
        }
        let msg = if self.groups.iter().any(|g| g.tree.is_ok() && g.pr.is_none()) {
            "PR: sto ancora chiedendo"
        } else {
            let prs = announce::open_prs(&self.groups);
            if !prs.is_empty() {
                let urls: Vec<String> = prs.iter().map(|p| p.url.clone()).collect();
                let text = match self.announce_kept.take() {
                    Some((kept, text)) if kept == urls => text,
                    _ => announce::draft(&prs),
                };
                self.announce = Some(Announce::new(urls, &text));
                return;
            }
            "nessuna PR aperta da mandare al team"
        };
        self.flash = Some((msg.to_string(), std::time::Instant::now()));
    }

    /// Closes the popup, keeping its text for the next time. Not while the message is going out.
    pub fn close_announce(&mut self) {
        if self.announce.as_ref().is_some_and(|a| a.sending.is_some()) {
            return;
        }
        if let Some(a) = self.announce.take() {
            self.announce_kept = Some((a.urls, a.editor.text()));
        }
    }

    /// The popup's main button: posts the message to Slack, or copies it when Slack is not set up.
    pub fn submit_announce(&mut self) {
        let Some(a) = self.announce.as_mut() else { return };
        if a.sending.is_some() {
            return;
        }
        if !a.can_send {
            return self.copy_announce();
        }
        let text = a.editor.text().trim().to_string();
        if text.is_empty() {
            a.error = Some("il messaggio è vuoto".into());
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::slack::send(&text));
        });
        a.sending = Some(rx);
        a.error = None;
    }

    pub fn copy_announce(&mut self) {
        let Some(a) = self.announce.as_mut() else { return };
        if crate::clipboard::copy(a.editor.text().trim()) {
            self.close_announce();
            self.flash = Some(("messaggio copiato: incollalo su Slack".into(), std::time::Instant::now()));
        } else {
            a.error = Some("non riesco a copiare negli appunti".into());
        }
    }

    /// A key while the popup is open: all of them go to the text, but closing, sending and copying.
    pub fn announce_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Esc => self.close_announce(),
            KeyCode::Char('c') if ctrl => self.close_announce(),
            KeyCode::Char('s') if ctrl => self.submit_announce(),
            KeyCode::Char('y') if ctrl => self.copy_announce(),
            _ => {
                if let Some(a) = self.announce.as_mut().filter(|a| a.sending.is_none()) {
                    a.editor.key(key, a.text_area.width);
                }
            }
        }
    }

    /// The message the popup was posting, once Slack answers: the popup closes, or shows why not.
    pub fn collect_sent(&mut self) {
        let Some(a) = self.announce.as_mut() else { return };
        let Some(rx) = &a.sending else { return };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("invio interrotto".into()),
        };
        a.sending = None;
        match result {
            Ok(()) => {
                let msg = format!("inviato su {}", a.channel);
                self.announce = None;
                self.announce_kept = None;
                self.flash = Some((msg, std::time::Instant::now()));
            }
            Err(e) => a.error = Some(e),
        }
    }

    pub fn move_doc(&mut self, delta: isize) {
        let (Some(i), Some(docs)) = (self.docs_view, &self.docs) else { return };
        let last = docs.len().saturating_sub(1) as isize;
        self.docs_view = Some((i as isize + delta).clamp(0, last) as usize);
    }

    /// Opens the selected document in its own app.
    pub fn open_doc(&mut self) {
        let (Some(i), Some(docs)) = (self.docs_view, &self.docs) else { return };
        let Some(doc) = docs.get(i) else { return };
        let msg = match crate::docs::open(doc) {
            Ok(()) => format!("aperto {}", doc.title),
            Err(e) => e,
        };
        self.flash = Some((msg, std::time::Instant::now()));
    }
}

/// One wrapped screen line of a diff.
pub struct VisualRow {
    pub row: usize,
    pub first: bool,
    pub segs: Vec<diff::Seg>,
}

pub struct DiffView {
    pub root: PathBuf,
    pub base: String,
    pub merge_base: String,
    pub file: FileChange,
    pub rows: Vec<Row>,
    pub error: Option<String>,
    /// The whole file with its changes, or only the hunks.
    pub full: bool,
    pub wrap: bool,
    pub scroll: usize,
    pub jump_to_first_change: bool,
    pending_top_row: Option<usize>,
    pub number_width: usize,
    layout_key: Option<(u16, bool)>,
    pub visual: Vec<VisualRow>,
    /// First visual row of every block of added or deleted lines.
    pub changes: Vec<usize>,
}

impl DiffView {
    pub fn open(tree: &Tree, file: &FileChange, full: bool, wrap: bool) -> DiffView {
        let context = if full { None } else { Some(3) };
        let (rows, error) = match git::diff(tree, file, context) {
            Ok(raw) => {
                let mut rows = diff::build(&raw, &tree.root, &file.path);
                if full {
                    rows.retain(|r| r.kind != Kind::Hunk);
                }
                (rows, None)
            }
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let widest = rows.iter().filter_map(|r| r.old.max(r.new)).max().unwrap_or(0);
        DiffView {
            root: tree.root.clone(),
            base: tree.base.clone(),
            merge_base: tree.merge_base.clone(),
            file: file.clone(),
            rows,
            error,
            full,
            wrap,
            scroll: 0,
            jump_to_first_change: false,
            pending_top_row: None,
            number_width: widest.to_string().len().max(3),
            layout_key: None,
            visual: Vec::new(),
            changes: Vec::new(),
        }
    }

    pub fn gutter_width(&self) -> usize {
        self.number_width * 2 + 4
    }

    /// Wraps the rows to the pane width; cheap to call on every frame.
    pub fn layout(&mut self, width: u16, height: u16) {
        if self.layout_key != Some((width, self.wrap)) {
            self.layout_key = Some((width, self.wrap));
            let text_width = (width as usize).saturating_sub(self.gutter_width()).max(10);
            self.visual.clear();
            self.changes.clear();
            let mut prev_changed = false;
            for (i, row) in self.rows.iter().enumerate() {
                let changed = matches!(row.kind, Kind::Added | Kind::Deleted);
                if changed && !prev_changed {
                    self.changes.push(self.visual.len());
                }
                prev_changed = changed;
                let chunks = if self.wrap { wrap(&row.segs, text_width) } else { vec![row.segs.clone()] };
                for (k, segs) in chunks.into_iter().enumerate() {
                    self.visual.push(VisualRow { row: i, first: k == 0, segs });
                }
            }
        }
        if let Some(row) = self.pending_top_row.take() {
            self.scroll = self.visual.iter().position(|v| v.row == row).unwrap_or(0);
        }
        if self.jump_to_first_change {
            self.jump_to_first_change = false;
            if let Some(&first) = self.changes.first() {
                self.scroll = first.saturating_sub(3);
            }
        }
        self.clamp(height);
    }

    fn clamp(&mut self, height: u16) {
        let max = self.visual.len().saturating_sub(height as usize);
        self.scroll = self.scroll.min(max);
    }

    pub fn toggle_wrap(&mut self) {
        // Keep the same source row at the top across the re-wrap.
        let top = self.visual.get(self.scroll).map(|v| v.row);
        self.wrap = !self.wrap;
        self.layout_key = None;
        self.pending_top_row = top;
    }

    pub fn scroll_by(&mut self, delta: isize) {
        self.scroll = (self.scroll as isize + delta).max(0) as usize;
    }

    /// Scrolls to the next (or previous) block of changes, a few lines of context above it.
    pub fn jump_change(&mut self, forward: bool) {
        let anchor = self.scroll + 3;
        let target = if forward {
            self.changes.iter().copied().find(|&c| c > anchor)
        } else {
            self.changes.iter().rev().copied().find(|&c| c < anchor)
        };
        if let Some(c) = target {
            self.scroll = c.saturating_sub(3);
        }
    }

    /// Which change block the top of the screen is in, for the title (1-based).
    pub fn change_position(&self) -> usize {
        self.changes.iter().filter(|&&c| c <= self.scroll + 3).count()
    }
}

fn wrap(segs: &[diff::Seg], width: usize) -> Vec<Vec<diff::Seg>> {
    let mut out = vec![Vec::new()];
    let mut used = 0;
    for seg in segs {
        let mut piece = String::new();
        for ch in seg.text.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > width && used > 0 {
                if !piece.is_empty() {
                    out.last_mut().unwrap().push(diff::Seg { text: std::mem::take(&mut piece), ..seg.clone() });
                }
                out.push(Vec::new());
                used = 0;
            }
            piece.push(ch);
            used += w;
        }
        if !piece.is_empty() {
            out.last_mut().unwrap().push(diff::Seg { text: piece, ..seg.clone() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::Status;

    fn app_with_two_files() -> App {
        app_with(&["a.rs", "b.rs"])
    }

    fn app_with(paths: &[&str]) -> App {
        let file = |path: &&str| FileChange { path: (*path).into(), old_path: None, status: Status::Modified, added: Some(1), deleted: Some(0) };
        let tree = Tree {
            root: PathBuf::from("/nowhere"),
            repo: "repo".into(),
            branch: "feature/x".into(),
            base: "origin/main".into(),
            merge_base: "HEAD".into(),
            head: None,
            files: paths.iter().map(file).collect(),
        };
        let group = Group { root: tree.root.clone(), tree: Ok(tree), pr: None };
        let mut app = App::new();
        app.apply(Snapshot { label: None, ticket: None, current: None, groups: vec![group], docs: None, review: false });
        app.list_area = Rect { x: 0, y: 1, width: 80, height: 10 };
        app
    }

    #[test]
    fn a_click_selects_and_a_second_click_opens() {
        let mut app = app_with_two_files();
        // Rows: header (y=1), branch (y=2), PR line (y=3), blank (y=4), a.rs (y=5), b.rs (y=6).
        app.click(5, 6);
        assert_eq!(app.selected, Some(Sel::File(PathBuf::from("/nowhere"), "b.rs".into())));
        assert!(app.view.is_none());
        app.click(5, 6);
        assert_eq!(app.view.as_ref().map(|v| v.file.path.as_str()), Some("b.rs"));
    }

    #[test]
    fn files_sit_under_their_directory_the_root_ones_first() {
        // In git's order a subdirectory's files split those of its parent.
        let mut app = app_with(&["src/a.rs", "src/ui/b.rs", "src/z.rs", "top.rs"]);
        let lines: Vec<String> = app
            .items
            .iter()
            .filter_map(|&i| match i {
                Item::Dir(g, f) => Some(format!("{}/", dir_of(&app.groups[g].tree.as_ref().unwrap().files[f].path))),
                Item::File(..) => app.file(i).map(|(_, f)| f.path.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(lines, ["top.rs", "src/", "src/a.rs", "src/z.rs", "src/ui/", "src/ui/b.rs"]);
        // The keys walk the files in the order they are drawn.
        app.select_edge(false);
        app.move_by(2);
        assert_eq!(app.selected, Some(Sel::File(PathBuf::from("/nowhere"), "src/z.rs".into())));
        // A click on a directory selects its first file.
        let dir = app.items.iter().position(|i| matches!(i, Item::Dir(..))).unwrap();
        app.click(5, app.list_area.y + dir as u16);
        assert_eq!(app.selected, Some(Sel::File(PathBuf::from("/nowhere"), "src/a.rs".into())));
    }

    #[test]
    fn the_team_popup_keeps_its_edits_until_the_pull_requests_change() {
        let mut app = app_with_two_files();
        app.open_announce();
        assert!(app.announce.is_none(), "the pull request is still being asked for");
        let pr = crate::pr::Pr { id: 7, title: "AB-1: Faster search".into(), state: "OPEN".into(), draft: true, url: "https://example.com/pr/7".into() };
        app.groups[0].pr = Some(PrStatus::Found(pr));
        app.open_announce();
        let text = |app: &App| app.announce.as_ref().map(|a| a.editor.text());
        assert_eq!(text(&app).as_deref(), Some("Faster search:\n- repo: https://example.com/pr/7"));
        app.announce_key(KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE));
        app.announce_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.announce.is_none());
        app.open_announce();
        assert!(text(&app).is_some_and(|t| t.ends_with("/pr/7!")));
        // The close button, where the last frame drew it.
        app.announce.as_mut().unwrap().close_button = Rect { x: 40, y: 9, width: 8, height: 1 };
        app.click(43, 9);
        assert!(app.announce.is_none());
        app.groups[0].pr = Some(PrStatus::Missing { new_url: String::new() });
        app.open_announce();
        assert!(app.announce.is_none(), "no open pull request, nothing to send");
    }

    #[test]
    fn the_footer_button_opens_the_team_popup() {
        let mut app = app_with_two_files();
        let pr = crate::pr::Pr { id: 7, title: "x".into(), state: "OPEN".into(), draft: false, url: "https://example.com/pr/7".into() };
        app.groups[0].pr = Some(PrStatus::Found(pr));
        app.announce_button = Some(Rect { x: 60, y: 11, width: 11, height: 1 });
        app.click(65, 11);
        assert!(app.announce.is_some());
    }

    #[test]
    fn the_team_button_wins_over_the_documents_row_on_the_same_line() {
        let mut app = app_with_two_files();
        let pr = crate::pr::Pr { id: 7, title: "x".into(), state: "OPEN".into(), draft: false, url: "https://example.com/pr/7".into() };
        app.groups[0].pr = Some(PrStatus::Found(pr));
        app.docs = Some(Vec::new());
        app.docs_row_area = Some(Rect { x: 0, y: 11, width: 71, height: 1 });
        app.announce_button = Some(Rect { x: 60, y: 11, width: 11, height: 1 });
        app.click(65, 11);
        assert!(app.announce.is_some());
        assert_ne!(app.selected, Some(Sel::Docs));
    }

    /// Back and forward at the start of the footer, the line under the list.
    fn nav_buttons(app: &mut App) {
        app.back_button = Some(Rect { x: 0, y: 11, width: 3, height: 1 });
        app.forward_button = Some(Rect { x: 4, y: 11, width: 3, height: 1 });
    }

    #[test]
    fn back_leaves_the_diff_and_forward_returns_to_the_same_line() {
        let mut app = app_with_two_files();
        nav_buttons(&mut app);
        assert!(!app.can_go_back() && !app.can_go_forward());
        app.move_by(1);
        app.open();
        app.view.as_mut().unwrap().scroll = 42;
        app.click(1, 11);
        assert!(app.view.is_none());
        assert_eq!(app.selected, Some(Sel::File(PathBuf::from("/nowhere"), "b.rs".into())));
        // Moving around the list keeps the way forward.
        app.move_by(-1);
        assert!(app.can_go_forward());
        app.click(5, 11);
        let view = app.view.as_ref().expect("forward reopens the diff");
        assert_eq!((view.file.path.as_str(), view.scroll), ("b.rs", 42));
        assert_eq!(app.selected, Some(Sel::File(PathBuf::from("/nowhere"), "b.rs".into())));
        assert!(app.forward.is_none());
    }

    #[test]
    fn back_and_forward_work_on_the_documents_list() {
        let mut app = app_with_two_files();
        let doc = |t: &str| crate::docs::Doc {
            kind: crate::docs::Kind::Markdown,
            title: t.into(),
            target: format!("/tmp/{t}.md"),
            at: 0,
        };
        app.docs = Some(vec![doc("one"), doc("two")]);
        app.selected = Some(Sel::Docs);
        app.open();
        app.move_doc(1);
        app.back();
        assert_eq!(app.docs_view, None);
        app.go_forward();
        assert_eq!(app.docs_view, Some(1));
    }

    #[test]
    fn a_faint_arrow_does_nothing() {
        let mut app = app_with_two_files();
        nav_buttons(&mut app);
        app.docs = Some(Vec::new());
        app.docs_row_area = Some(Rect { x: 7, y: 11, width: 17, height: 1 });
        let before = app.selected.clone();
        app.click(1, 11);
        app.click(5, 11);
        assert_eq!(app.selected, before);
        assert!(app.view.is_none() && app.docs_view.is_none());
    }

    #[test]
    fn a_click_outside_the_list_does_nothing() {
        let mut app = app_with_two_files();
        let before = app.selected.clone();
        app.click(5, 0);
        app.click(5, 30);
        assert_eq!(app.selected, before);
        assert!(app.view.is_none());
    }
}
