//! Drawing, in the look of the Claude desktop app: text on the panel's own background, a quiet
//! hierarchy of greys, Claude's clay for what is current and for the one button, pills for states.
//! Colours come from `theme`, light or dark like the app.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, DiffView, Item, dir_of};
use crate::diff::Kind;
use crate::docs::{self, Kind as DocKind};
use crate::git::{Status, Tree};
use crate::jira::TicketStatus;
use crate::pr::PrStatus;
use crate::theme::p;

fn fg(c: Color) -> Style {
    Style::new().fg(c)
}

fn bold(c: Color) -> Style {
    Style::new().fg(c).add_modifier(Modifier::BOLD)
}

/// A state on a tinted background: ` Draft `, ` In Progress `.
fn pill(text: &str, color: Color, bg: Color) -> Span<'static> {
    Span::styled(format!(" {text} "), Style::new().fg(color).bg(bg))
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    if area.height < 4 {
        return;
    }
    if app.flash.as_ref().is_some_and(|(_, at)| at.elapsed().as_secs() >= 4) {
        app.flash = None;
    }
    let flash = app.flash.as_ref().map(|(msg, _)| Line::from(Span::styled(format!(" {msg}"), fg(p().accent))));
    // The back and forward buttons and the title, a rule under them like the app's pane headers,
    // the body, the footer.
    let title = draw_nav(f, app, Rect { height: 1, ..area });
    f.render_widget(Paragraph::new(rule(area.width)), Rect { y: area.y + 1, height: 1, ..area });
    let body = Rect { y: area.y + 2, height: area.height - 3, ..area };
    let footer = Rect { y: area.bottom() - 1, height: 1, ..area };
    if app.docs_view.is_some() {
        f.render_widget(Paragraph::new(docs_title(app, title.width)), title);
        draw_docs(f, app, body);
        let hints = keys(&[("j/k", "muovi"), ("⏎", "apri"), ("y", "copia link"), ("esc", "lista")]);
        draw_footer(f, app, flash.unwrap_or(hints).spans, None, footer);
    } else if let Some(view) = app.view.as_mut() {
        view.layout(body.width, body.height);
        let view = app.view.as_ref().unwrap();
        f.render_widget(Paragraph::new(diff_title(view, &review_badge(app), title.width)), title);
        draw_diff(f, view, body);
        let hints = keys(&[
            ("j/k", "scorri"),
            ("n/N", "modifica"),
            ("f", if view.full { "solo hunk" } else { "file intero" }),
            ("w", "a capo"),
            ("[/]", "file"),
            ("p", "PR"),
            ("y", "copia path"),
            ("esc", "lista"),
        ]);
        draw_footer(f, app, flash.unwrap_or(hints).spans, None, footer);
    } else {
        f.render_widget(Paragraph::new(list_title(app, title.width)), title);
        // No key legend under the list: the footer holds the documents row, the last message
        // after it, and the team's button on the right.
        let list = if app.docs.is_some() && body.height > 2 { Rect { height: body.height - 1, ..body } } else { body };
        app.list_area = list;
        draw_list(f, app, list);
        let (mut left, bg) = if app.docs.is_some() { docs_row(app) } else { (Vec::new(), None) };
        app.docs_row_area = app.docs.is_some().then_some(footer);
        if let Some(flash) = flash {
            left.push(Span::raw(" "));
            left.extend(flash.spans);
        }
        draw_footer(f, app, left, bg, footer);
    }
    if app.announce.is_some() {
        draw_announce(f, app, area);
    }
}

fn rule(w: u16) -> Line<'static> {
    Line::from(Span::styled("─".repeat(w as usize), fg(p().rule)))
}

const ANNOUNCE_BUTTON: &str = " PR → team ";
const BACK_BUTTON: &str = " ← ";
const FORWARD_BUTTON: &str = " → ";

/// Back and forward, at the start of the title line like the app's own arrows, for moving around
/// with the mouse alone: the app keeps the mouse's side buttons for switching chats. A button with
/// nowhere to go is drawn faint, and a click on it does nothing. Returns what is left of the line
/// for the title.
fn draw_nav(f: &mut Frame, app: &mut App, line: Rect) -> Rect {
    let c = p();
    let w = BACK_BUTTON.width() as u16;
    app.back_button = None;
    app.forward_button = None;
    if line.width < 2 * w + 30 {
        return line;
    }
    let button = |text: &'static str, enabled: bool| {
        Span::styled(text, if enabled { Style::new().fg(c.text).bg(c.selected).add_modifier(Modifier::BOLD) } else { fg(c.muted) })
    };
    let (back, forward) = (app.can_go_back(), app.can_go_forward());
    let spans = vec![button(BACK_BUTTON, back), Span::raw(" "), button(FORWARD_BUTTON, forward)];
    f.render_widget(Paragraph::new(Line::from(spans)), line);
    app.back_button = Some(Rect { x: line.x, width: w, ..line });
    app.forward_button = Some(Rect { x: line.x + w + 1, width: w, ..line });
    let used = 2 * w + 1;
    Rect { x: line.x + used, width: line.width - used, ..line }
}

/// The footer: `left` (hints, the documents row, the last message), the button for the team's
/// message on the right, the line on `bg` when given.
fn draw_footer(f: &mut Frame, app: &mut App, left: Vec<Span<'static>>, bg: Option<Color>, area: Rect) {
    let w = ANNOUNCE_BUTTON.width() as u16;
    app.announce_button = None;
    let right = if area.width < w + 20 {
        Vec::new()
    } else {
        app.announce_button = Some(Rect { x: area.right() - w, width: w, ..area });
        vec![Span::styled(ANNOUNCE_BUTTON, Style::new().fg(p().on_button).bg(p().button).add_modifier(Modifier::BOLD))]
    };
    f.render_widget(Paragraph::new(split_line(left, right, area.width, bg)), area);
}

/// The popup with the message for the team, over the whole pane: the text, editable, then what
/// is happening and the buttons.
fn draw_announce(f: &mut Frame, app: &mut App, popup: Rect) {
    let Some(a) = app.announce.as_mut() else { return };
    let c = p();
    let hints = if a.can_send {
        keys(&[("esc", "chiudi"), ("^s", "invia"), ("^y", "copia")])
    } else {
        keys(&[("esc", "chiudi"), ("^s", "copia")])
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(c.border))
        .title(Span::styled(format!(" Messaggio per {} ", a.channel), bold(c.text)))
        .title_bottom(hints);
    let inner = block.inner(popup);
    f.render_widget(Clear, popup);
    f.render_widget(block, popup);
    if inner.height < 3 || inner.width < 10 {
        return;
    }
    let text_area = Rect { x: inner.x + 1, width: inner.width - 1, height: inner.height - 2, ..inner };
    a.text_area = text_area;
    let rows = a.editor.rows(text_area.width);
    a.editor.follow(&rows, text_area.height as usize);
    let lines: Vec<Line> = rows
        .iter()
        .skip(a.editor.scroll)
        .take(text_area.height as usize)
        .map(|&r| Line::from(Span::styled(a.editor.row_text(r), fg(c.text))))
        .collect();
    f.render_widget(Paragraph::new(lines), text_area);
    if a.sending.is_none() {
        let (row, col) = a.editor.cursor_at(&rows);
        if row >= a.editor.scroll && row < a.editor.scroll + text_area.height as usize {
            f.set_cursor_position((text_area.x + col as u16, text_area.y + (row - a.editor.scroll) as u16));
        }
    }

    // The bottom line: what is going on on the left, the two buttons on the right.
    let bottom = Rect { y: inner.bottom() - 1, height: 1, ..inner };
    let status = match (&a.sending, &a.error) {
        (Some(_), _) => Span::styled(format!(" invio su {}…", a.channel), fg(c.muted)),
        (None, Some(e)) => Span::styled(format!(" {e}"), fg(c.red)),
        (None, None) if !a.can_send => Span::styled(" Slack non configurato", fg(c.muted)),
        (None, None) => Span::raw(""),
    };
    let close = " Chiudi ";
    let send = if a.can_send { format!(" Invia su {} ", a.channel) } else { " Copia testo ".to_string() };
    let send_style = if a.sending.is_some() {
        Style::new().fg(c.muted).bg(c.selected)
    } else {
        Style::new().fg(c.on_button).bg(c.button).add_modifier(Modifier::BOLD)
    };
    let buttons = vec![
        Span::styled(close, Style::new().fg(c.text).bg(c.selected)),
        Span::raw("  "),
        Span::styled(send.clone(), send_style),
        Span::raw(" "),
    ];
    f.render_widget(Paragraph::new(split_line(vec![status], buttons, bottom.width, None)), bottom);
    let (cw, sw) = (close.width() as u16, send.width() as u16);
    let send_x = bottom.right().saturating_sub(sw + 1);
    a.send_button = Rect { x: send_x, width: sw, ..bottom };
    a.close_button = Rect { x: send_x.saturating_sub(cw + 2), width: cw, ..bottom };
}

fn keys(pairs: &[(&str, &str)]) -> Line<'static> {
    let c = p();
    let mut spans = vec![Span::raw(" ")];
    for (i, (k, what)) in pairs.iter().enumerate() {
        if i > 0 {
            spans.push(Span::styled(" · ", fg(c.muted)));
        }
        spans.push(Span::styled(k.to_string(), bold(c.text2)));
        spans.push(Span::styled(format!(" {what}"), fg(c.muted)));
    }
    Line::from(spans)
}

fn counts(added: Option<u32>, deleted: Option<u32>) -> Vec<Span<'static>> {
    let c = p();
    match (added, deleted) {
        (None, _) | (_, None) => vec![Span::styled("bin", fg(c.muted))],
        (Some(a), Some(d)) => {
            let mut s = Vec::new();
            if a > 0 {
                s.push(Span::styled(format!("+{a}"), fg(c.green)));
            }
            if d > 0 {
                if a > 0 {
                    s.push(Span::raw(" "));
                }
                s.push(Span::styled(format!("−{d}"), fg(c.red)));
            }
            s
        }
    }
}

fn width(spans: &[Span]) -> usize {
    spans.iter().map(|s| s.content.width()).sum()
}

/// Left and right parts on one line, the left one cut to make room.
fn split_line(mut left: Vec<Span<'static>>, right: Vec<Span<'static>>, total: u16, bg: Option<Color>) -> Line<'static> {
    let total = total as usize;
    let rw = width(&right);
    let room = total.saturating_sub(rw + 1);
    let mut used = 0;
    let mut cut = Vec::new();
    for span in left.drain(..) {
        let w = span.content.width();
        if used + w <= room {
            used += w;
            cut.push(span);
        } else {
            let mut s = String::new();
            for ch in span.content.chars() {
                let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if used + cw + 1 > room {
                    break;
                }
                s.push(ch);
                used += cw;
            }
            s.push('…');
            used += 1;
            cut.push(Span::styled(s, span.style));
            break;
        }
    }
    cut.push(Span::raw(" ".repeat(total.saturating_sub(used + rw))));
    cut.extend(right);
    let line = Line::from(cut);
    match bg {
        Some(bg) => line.style(Style::new().bg(bg)),
        None => line,
    }
}

/// The badge on every screen while the list shows a pull request under review.
fn review_badge(app: &App) -> Vec<Span<'static>> {
    if !app.review {
        return Vec::new();
    }
    let badge = pill("Review", p().yellow, p().yellow_bg);
    vec![Span::raw(" "), Span::styled(badge.content, badge.style.add_modifier(Modifier::BOLD))]
}

fn list_title(app: &App, w: u16) -> Line<'static> {
    let c = p();
    let name = app.label.clone().unwrap_or_else(|| "vaglio".into());
    let n = app.file_count();
    let right = vec![Span::styled(format!("{n} file "), fg(c.muted))];
    let mut left = review_badge(app);
    let title = bold(c.text);
    // The ticket key is underlined: a click on the title opens it.
    match app.ticket.as_ref().and_then(|t| Some((name.find(t.key.as_str())?, t.key.len()))) {
        Some((at, len)) => {
            left.push(Span::styled(format!(" {}", &name[..at]), title));
            left.push(Span::styled(name[at..at + len].to_string(), title.add_modifier(Modifier::UNDERLINED)));
            left.push(Span::styled(name[at + len..].to_string(), title));
        }
        None => left.push(Span::styled(format!(" {name}"), title)),
    }
    if let Some(ticket) = &app.ticket {
        left.push(Span::raw("  "));
        left.push(ticket_badge(ticket.status.as_ref()));
    }
    split_line(left, right, w, None)
}

/// The ticket's status next to the name: neutral to do, blue in progress, green done.
fn ticket_badge(status: Option<&TicketStatus>) -> Span<'static> {
    let c = p();
    match status {
        None => Span::styled("…", fg(c.muted)),
        Some(TicketStatus::NoCredentials) => Span::styled("jira: nessun token", fg(c.muted)),
        Some(TicketStatus::Error(_)) => Span::styled("jira ?", fg(c.red)),
        Some(TicketStatus::Found { name, category }) => match category.as_str() {
            "done" => pill(name, c.green, c.green_bg),
            "indeterminate" => pill(name, c.blue, c.blue_bg),
            _ => pill(name, c.text2, c.selected),
        },
    }
}

/// `libs/ai-agents/…/deferral.py`, cut from the left so the file name always shows.
fn path_spans(path: &str, room: usize) -> Vec<Span<'static>> {
    let (dir, name) = match path.rfind('/') {
        Some(i) => (&path[..=i], &path[i + 1..]),
        None => ("", path),
    };
    let mut dir = dir.to_string();
    if dir.width() + name.width() > room {
        let keep = room.saturating_sub(name.width() + 1);
        let chars: Vec<char> = dir.chars().collect();
        let mut tail = String::new();
        for &c in chars.iter().rev() {
            if tail.width() + 1 > keep {
                break;
            }
            tail.insert(0, c);
        }
        dir = format!("…{tail}");
    }
    vec![Span::styled(dir, fg(p().muted)), Span::styled(name.to_string(), fg(p().text))]
}

fn draw_list(f: &mut Frame, app: &mut App, area: Rect) {
    let c = p();
    if !app.loaded {
        f.render_widget(Paragraph::new(Span::styled(" leggo i worktree…", fg(c.muted))), area);
        return;
    }
    if app.groups.is_empty() {
        let msg = vec![
            Line::from(Span::styled(" Nessun worktree in questo workspace", fg(c.text2))),
            Line::from(Span::styled(
                format!(" compare appena Claude scrive in {}", crate::config::tilde(&crate::config::get().worktrees)),
                fg(c.muted),
            )),
        ];
        f.render_widget(Paragraph::new(msg), area);
        return;
    }
    let height = area.height as usize;
    if let Some(sel) = app.selected_index() {
        let mut top = sel;
        // Keep what heads the selected file in view: its directory, and the worktree's header
        // when it is the first.
        while top > 0 && !matches!(app.items[top - 1], Item::File(..)) && !matches!(app.items[top], Item::Header(_)) {
            top -= 1;
        }
        if top < app.list_scroll {
            app.list_scroll = top;
        } else if sel >= app.list_scroll + height {
            app.list_scroll = sel + 1 - height;
        }
    }
    app.list_scroll = app.list_scroll.min(app.items.len().saturating_sub(height));
    let selected = app.selected_index();
    let lines: Vec<Line> = app
        .items
        .iter()
        .enumerate()
        .skip(app.list_scroll)
        .take(height)
        .map(|(i, &item)| list_line(app, item, selected == Some(i), area.width))
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn list_line(app: &App, item: Item, selected: bool, w: u16) -> Line<'static> {
    let c = p();
    match item {
        Item::Gap => Line::default(),
        Item::Header(g) => {
            let group = &app.groups[g];
            match &group.tree {
                Ok(t) => {
                    let (a, d) = t.totals();
                    // The worktree a chat wrote in last: Claude's clay, like the app's active chat.
                    let own = app.current.as_ref() == Some(&t.root);
                    let left = vec![
                        Span::styled(if own { " ● " } else { "   " }, fg(c.accent)),
                        Span::styled(t.repo.clone(), bold(c.text)),
                    ];
                    let right = if t.files.is_empty() { Vec::new() } else { count_cols(Some(a), Some(d), count_widths(t)) };
                    split_line(left, right, w, None)
                }
                Err(_) => Line::from(Span::styled(format!("   {}", group.root.display()), bold(c.text))),
            }
        }
        Item::Branch(g) => {
            let Some(t) = app.tree(g) else { return Line::default() };
            let mut left = vec![Span::styled(format!("   {}", t.branch), fg(c.muted))];
            if !t.base.ends_with("main") {
                left.push(Span::styled(format!(" → {}", t.base.trim_start_matches("origin/")), fg(c.muted)));
            }
            split_line(left, Vec::new(), w, None)
        }
        Item::Pr(g) => pr_line(app.groups[g].pr.as_ref(), w),
        Item::Dir(g, f) => {
            let Some(file) = app.tree(g).and_then(|t| t.files.get(f)) else { return Line::default() };
            let room = (w as usize).saturating_sub(4);
            Line::from(Span::styled(format!("   {}", short_dir(dir_of(&file.path), room)), fg(c.muted)))
        }
        Item::Empty(g) => match &app.groups[g].tree {
            Ok(_) => Line::from(Span::styled("   nessuna modifica rispetto alla base", fg(c.muted))),
            Err(e) => Line::from(Span::styled(format!("   {e}"), fg(c.red))),
        },
        Item::File(..) => {
            let Some((tree, file)) = app.file(item) else { return Line::default() };
            // Only what is not a plain change gets a letter: new, deleted, renamed.
            let (letter, color) = match file.status {
                Status::Added | Status::Untracked => ('A', c.green),
                Status::Deleted => ('D', c.red),
                Status::Renamed => ('R', c.blue),
                Status::Modified => (' ', c.text),
            };
            // A file at the root sits level with the directories, the others under theirs.
            let indent = if dir_of(&file.path).is_empty() { " " } else { "   " };
            let name = file.path.rsplit('/').next().unwrap_or(&file.path).to_string();
            let left = vec![
                Span::styled(if selected { " ›" } else { "  " }, bold(c.accent)),
                Span::raw(indent),
                Span::styled(format!("{letter} "), bold(color)),
                Span::styled(name, if selected { bold(c.text) } else { fg(c.text) }),
            ];
            let right = count_cols(file.added, file.deleted, count_widths(tree));
            split_line(left, right, w, selected.then_some(c.selected))
        }
    }
}

/// The widths of a worktree's `+added` and `−deleted` columns, its totals included, so that every
/// number lines up under the header's.
fn count_widths(t: &Tree) -> (usize, usize) {
    let (a, d) = t.totals();
    let w = |n: Option<u32>| n.filter(|&n| n > 0).map_or(0, |n| n.to_string().len() + 1);
    let mut aw = t.files.iter().map(|f| w(f.added)).chain([w(Some(a))]).max().unwrap_or(0);
    let dw = t.files.iter().map(|f| w(f.deleted)).chain([w(Some(d))]).max().unwrap_or(0);
    // Room for "bin" when a binary file is there.
    let both = aw + dw + usize::from(aw > 0 && dw > 0);
    if both < 3 && t.files.iter().any(|f| f.added.is_none() || f.deleted.is_none()) {
        aw += 3 - both;
    }
    (aw, dw)
}

/// `+48  −9`, each number right-aligned in its column; `bin` across both for a binary file.
fn count_cols(added: Option<u32>, deleted: Option<u32>, (aw, dw): (usize, usize)) -> Vec<Span<'static>> {
    let c = p();
    let (Some(a), Some(d)) = (added, deleted) else {
        let both = aw + dw + usize::from(aw > 0 && dw > 0);
        return vec![Span::styled(format!("{:>both$} ", "bin"), fg(c.muted))];
    };
    let num = |n: u32, sign: char| if n > 0 { format!("{sign}{n}") } else { String::new() };
    let mut spans = Vec::new();
    if aw > 0 {
        spans.push(Span::styled(format!("{:>aw$}", num(a, '+')), fg(c.green)));
    }
    if dw > 0 {
        if aw > 0 {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(format!("{:>dw$}", num(d, '−')), fg(c.red)));
    }
    spans.push(Span::raw(" "));
    spans
}

/// A directory over its files: whole when it fits, else its first two parts (or the first), `…`
/// and as much of its end as fits: `libs/ai-agents/…/order_updates_summary`.
fn short_dir(dir: &str, room: usize) -> String {
    if dir.width() <= room {
        return dir.to_string();
    }
    let parts: Vec<&str> = dir.split('/').collect();
    for keep in [2, 1] {
        if parts.len() <= keep + 1 {
            continue;
        }
        let head = format!("{}/…", parts[..keep].join("/"));
        let mut tail = String::new();
        for part in parts[keep..].iter().rev() {
            let longer = format!("/{part}{tail}");
            if head.width() + longer.width() > room {
                break;
            }
            tail = longer;
        }
        if !tail.is_empty() {
            return format!("{head}{tail}");
        }
    }
    // Not even the last part fits after the first: the end alone, cut from the left.
    let mut end = String::new();
    for ch in dir.chars().rev() {
        if end.width() + 2 > room {
            break;
        }
        end.insert(0, ch);
    }
    format!("…{end}")
}

fn pr_line(status: Option<&PrStatus>, w: u16) -> Line<'static> {
    let c = p();
    let dim = |t: &str| Line::from(Span::styled(format!("   {t}"), fg(c.muted)));
    match status {
        None => dim("PR …"),
        Some(PrStatus::NoHost) => dim("PR: origin non è su Bitbucket né su GitHub"),
        Some(PrStatus::OnBase) => dim("branch di integrazione: niente PR"),
        Some(PrStatus::NoCredentials) => dim("PR: nessun token Bitbucket (vedi README)"),
        Some(PrStatus::Error(e)) => Line::from(Span::styled(format!("   {e}"), fg(c.red))),
        Some(PrStatus::Missing { .. }) => Line::from(vec![
            Span::raw("   "),
            pill("Nessuna PR", c.text2, c.selected),
            Span::styled("  ", fg(c.muted)),
            Span::styled("p", bold(c.text2)),
            Span::styled(" per crearla", fg(c.muted)),
        ]),
        Some(PrStatus::Found(pr)) => {
            let (badge, color, bg) = match (pr.draft, pr.state.as_str()) {
                (true, "OPEN") => ("Draft", c.text2, c.selected),
                (_, "OPEN") => ("Open", c.green, c.green_bg),
                (_, "MERGED") => ("Merged", c.purple, c.purple_bg),
                (_, other) => (if other == "CLOSED" { "Closed" } else { "Declined" }, c.red, c.red_bg),
            };
            split_line(
                vec![
                    Span::raw("   "),
                    pill(badge, color, bg),
                    Span::styled(format!("  #{}", pr.id), fg(c.muted)),
                    Span::styled(format!("  {}", pr.title), fg(c.text2)),
                ],
                Vec::new(),
                w,
                None,
            )
        }
    }
}

/// The documents row, at the start of the footer: its name and count, and the footer's background
/// when it is selected.
fn docs_row(app: &App) -> (Vec<Span<'static>>, Option<Color>) {
    let c = p();
    let n = app.docs.as_ref().map_or(0, Vec::len);
    let selected = app.docs_selected();
    let spans = vec![
        Span::styled(if selected { " › " } else { "   " }, bold(c.accent)),
        Span::styled("Design doc", bold(c.text2)),
        Span::styled(format!("  {n}"), if n > 0 { bold(c.accent) } else { fg(c.muted) }),
    ];
    (spans, selected.then_some(c.selected))
}

fn docs_title(app: &App, w: u16) -> Line<'static> {
    let n = app.docs.as_ref().map_or(0, Vec::len);
    split_line(
        vec![Span::styled(" Design doc", bold(p().text))],
        vec![Span::styled(format!("{n} "), fg(p().muted))],
        w,
        None,
    )
}

fn draw_docs(f: &mut Frame, app: &mut App, area: Rect) {
    let c = p();
    app.docs_area = area;
    app.docs_top = 0;
    let docs = app.docs.as_deref().unwrap_or_default();
    if docs.is_empty() {
        let msg = vec![
            Line::from(Span::styled(" Nessun documento in questo workspace", fg(c.text2))),
            Line::from(Span::styled(" compare quando Claude pubblica un artifact, crea una pagina Notion", fg(c.muted))),
            Line::from(Span::styled(" o un Claude Doc, o scrive un file .md", fg(c.muted))),
        ];
        f.render_widget(Paragraph::new(msg), area);
        return;
    }
    let sel = app.docs_view.unwrap_or(0);
    let height = area.height as usize;
    let top = sel.saturating_sub(height.saturating_sub(1));
    app.docs_top = top;
    let docs = app.docs.as_deref().unwrap_or_default();
    let lines: Vec<Line> = docs
        .iter()
        .enumerate()
        .skip(top)
        .take(height)
        .map(|(i, doc)| {
            let selected = i == sel;
            let color = match doc.kind {
                DocKind::Artifact | DocKind::ClaudeDoc => c.accent,
                DocKind::Notion => c.text2,
                DocKind::Markdown => c.blue,
            };
            let left = vec![
                Span::styled(if selected { " ›  " } else { "    " }, bold(c.accent)),
                Span::styled(format!("{:<9}", doc.kind.label()), fg(color)),
                Span::styled(doc.title.clone(), fg(c.text)),
            ];
            let right = vec![Span::styled(format!("{} ", docs::age(doc.at)), fg(c.muted))];
            split_line(left, right, area.width, selected.then_some(c.selected))
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

fn diff_title(view: &DiffView, badge: &[Span<'static>], w: u16) -> Line<'static> {
    let c = p();
    let mut left = badge.to_vec();
    let color = match view.file.status {
        Status::Added | Status::Untracked => c.green,
        Status::Deleted => c.red,
        Status::Renamed => c.blue,
        Status::Modified => c.yellow,
    };
    left.push(Span::styled(format!(" {} ", view.file.status.letter()), bold(color)));
    let mut path = path_spans(&view.file.path, (w as usize).saturating_sub(30));
    if let Some(name) = path.last_mut() {
        name.style = bold(c.text);
    }
    left.extend(path);
    let mut right = counts(view.file.added, view.file.deleted);
    let n = view.changes.len();
    if n > 0 {
        right.push(Span::styled(format!("   {}/{n}", view.change_position().max(1)), fg(c.muted)));
    }
    right.push(Span::raw(" "));
    split_line(left, right, w, None)
}

fn draw_diff(f: &mut Frame, view: &DiffView, area: Rect) {
    let c = p();
    if let Some(e) = &view.error {
        f.render_widget(Paragraph::new(Span::styled(format!(" {e}"), fg(c.red))), area);
        return;
    }
    if view.rows.is_empty() {
        let msg = format!(" nessuna differenza con {}", view.base);
        f.render_widget(Paragraph::new(Span::styled(msg, fg(c.muted))), area);
        return;
    }
    let nw = view.number_width;
    let total = area.width as usize;
    let lines: Vec<Line> = view
        .visual
        .iter()
        .skip(view.scroll)
        .take(area.height as usize)
        .map(|vr| {
            let row = &view.rows[vr.row];
            if matches!(row.kind, Kind::Hunk | Kind::Note) {
                let text: String = row.segs.iter().map(|s| s.text.as_str()).collect();
                if row.kind == Kind::Note {
                    return Line::from(Span::styled(format!(" {text}"), fg(c.muted)));
                }
                // A hunk: a faint rule through the gutter, then where it starts.
                return Line::from(vec![
                    Span::styled("─".repeat(nw * 2 + 2), fg(c.rule)),
                    Span::styled(format!(" {text}"), fg(c.muted)),
                ]);
            }
            let (bg, emph, num_fg) = match row.kind {
                Kind::Added => (Some(c.plus_bg), c.plus_emph, c.green),
                Kind::Deleted => (Some(c.minus_bg), c.minus_emph, c.red),
                _ => (None, Color::Reset, c.muted),
            };
            let num = |n: Option<u32>| match (vr.first, n) {
                (true, Some(n)) => format!("{n:>nw$}"),
                _ => " ".repeat(nw),
            };
            let num_style = match bg {
                Some(bg) => Style::new().fg(num_fg).bg(bg),
                None => fg(num_fg),
            };
            let bar = match bg {
                Some(bg) => Style::new().fg(c.rule).bg(bg),
                None => fg(c.rule),
            };
            let mut spans = vec![
                Span::styled(format!("{} {}", num(row.old), num(row.new)), num_style),
                Span::styled(if vr.first { " │ " } else { " ┆ " }, bar),
            ];
            let mut used = view.gutter_width();
            for seg in &vr.segs {
                let mut style = fg(seg.fg.unwrap_or(c.text));
                if let Some(bg) = bg {
                    style = style.bg(if seg.emph { emph } else { bg });
                }
                used += seg.text.width();
                spans.push(Span::styled(seg.text.clone(), style));
            }
            if let Some(bg) = bg {
                spans.push(Span::styled(" ".repeat(total.saturating_sub(used)), Style::new().bg(bg)));
            }
            Line::from(spans)
        })
        .collect();
    f.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_directory_keeps_its_start_and_its_end() {
        assert_eq!(short_dir("libs/ai-agents/ai_agents", 40), "libs/ai-agents/ai_agents");
        let dir = "libs/ai-agents/tests/unit/test_agents/test_order_updates_summary";
        assert_eq!(short_dir(dir, 45), "libs/ai-agents/…/test_order_updates_summary");
        assert_eq!(short_dir(dir, 33), "libs/…/test_order_updates_summary");
        assert_eq!(short_dir(dir, 12), "…tes_summary");
    }
}
