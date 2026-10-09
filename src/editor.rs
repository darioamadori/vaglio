//! A small multi-line text box: typing, arrows, a click to place the cursor, and lines wrapped
//! at word boundaries to the box's width, so a long link never runs off a narrow pane.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use unicode_width::UnicodeWidthChar;

pub struct Editor {
    chars: Vec<char>,
    /// Index into `chars`: the cursor sits before that character.
    pub cursor: usize,
    /// First visual row on screen.
    pub scroll: usize,
    /// The column up and down aim for, kept across short rows.
    goal: Option<usize>,
}

/// One screen row: the characters `start..end`. `last` when it ends its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VRow {
    pub start: usize,
    pub end: usize,
    pub last: bool,
}

impl Editor {
    pub fn new(text: &str) -> Editor {
        let chars: Vec<char> = text.chars().collect();
        Editor { cursor: chars.len(), chars, scroll: 0, goal: None }
    }

    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }

    /// The rows the text takes at `width` columns. One column is kept free, so the cursor fits
    /// after the last character of a full row.
    pub fn rows(&self, width: u16) -> Vec<VRow> {
        let room = (width as usize).saturating_sub(1).max(1);
        let mut rows = Vec::new();
        let mut line_start = 0;
        for (i, &c) in self.chars.iter().chain(std::iter::once(&'\n')).enumerate() {
            if c != '\n' {
                continue;
            }
            let line_end = i;
            let mut start = line_start;
            loop {
                let (mut end, mut used) = (start, 0);
                while end < line_end {
                    let w = self.chars[end].width().unwrap_or(0);
                    if used + w > room {
                        break;
                    }
                    used += w;
                    end += 1;
                }
                if end >= line_end {
                    rows.push(VRow { start, end: line_end, last: true });
                    break;
                }
                // Break after the last space that fits; a word longer than the row is cut.
                let space = (start..end).rev().find(|&k| self.chars[k] == ' ');
                let end = match space {
                    Some(k) if k > start => k + 1,
                    _ => end.max(start + 1),
                };
                rows.push(VRow { start, end, last: false });
                start = end;
            }
            line_start = i + 1;
        }
        rows
    }

    pub fn row_text(&self, row: VRow) -> String {
        self.chars[row.start..row.end].iter().collect()
    }

    fn width_of(&self, from: usize, to: usize) -> usize {
        self.chars[from..to].iter().map(|c| c.width().unwrap_or(0)).sum()
    }

    /// The row and column the cursor is drawn at.
    pub fn cursor_at(&self, rows: &[VRow]) -> (usize, usize) {
        let row = rows
            .iter()
            .position(|r| self.cursor >= r.start && (self.cursor < r.end || (r.last && self.cursor == r.end)))
            .unwrap_or(rows.len().saturating_sub(1));
        let start = rows.get(row).map_or(0, |r| r.start);
        (row, self.width_of(start, self.cursor.max(start)))
    }

    /// The character index at `col` on `row`: past the end of a wrapped row is its last character,
    /// past the end of a line is the line's end.
    fn index_at(&self, row: VRow, col: usize) -> usize {
        let limit = if row.last { row.end } else { row.end.saturating_sub(1).max(row.start) };
        let mut used = 0;
        for i in row.start..limit {
            let w = self.chars[i].width().unwrap_or(0);
            if used + w > col {
                return i;
            }
            used += w;
        }
        limit
    }

    /// Keeps the cursor's row on screen.
    pub fn follow(&mut self, rows: &[VRow], height: usize) {
        let (row, _) = self.cursor_at(rows);
        if row < self.scroll {
            self.scroll = row;
        } else if height > 0 && row >= self.scroll + height {
            self.scroll = row + 1 - height;
        }
        self.scroll = self.scroll.min(rows.len().saturating_sub(height.max(1)));
    }

    /// A click at `(col, row)` inside the box, the box drawn `width` columns wide.
    pub fn click(&mut self, col: u16, row: u16, width: u16) {
        let rows = self.rows(width);
        let Some(&r) = rows.get(self.scroll + row as usize).or(rows.last()) else { return };
        self.cursor = self.index_at(r, col as usize);
        self.goal = None;
    }

    /// Applies an editing key. Returns false for keys it does not use.
    pub fn key(&mut self, key: KeyEvent, width: u16) -> bool {
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let vertical = matches!(key.code, KeyCode::Up | KeyCode::Down);
        match key.code {
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(),
            KeyCode::Char('u') if ctrl => {
                let start = self.line_start();
                self.chars.drain(start..self.cursor);
                self.cursor = start;
            }
            KeyCode::Char('w') if ctrl => self.delete_word_back(),
            KeyCode::Char(_) if ctrl => return false,
            KeyCode::Char(c) => self.insert(c),
            KeyCode::Enter => self.insert('\n'),
            KeyCode::Tab => self.insert(' '),
            KeyCode::Backspace if alt => self.delete_word_back(),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.chars.len() {
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Left if alt => self.cursor = self.word_back(),
            KeyCode::Right if alt => self.cursor = self.word_forward(),
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.chars.len()),
            KeyCode::Home => self.cursor = self.line_start(),
            KeyCode::End => self.cursor = self.line_end(),
            KeyCode::Up | KeyCode::Down => {
                let rows = self.rows(width);
                let (row, col) = self.cursor_at(&rows);
                let goal = *self.goal.get_or_insert(col);
                let target = if key.code == KeyCode::Up { row.checked_sub(1) } else { Some(row + 1).filter(|&r| r < rows.len()) };
                match target {
                    Some(t) => self.cursor = self.index_at(rows[t], goal),
                    None if key.code == KeyCode::Up => self.cursor = 0,
                    None => self.cursor = self.chars.len(),
                }
            }
            _ => return false,
        }
        if !vertical {
            self.goal = None;
        }
        true
    }

    fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }

    fn line_start(&self) -> usize {
        self.chars[..self.cursor].iter().rposition(|&c| c == '\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.chars[self.cursor..].iter().position(|&c| c == '\n').map_or(self.chars.len(), |i| self.cursor + i)
    }

    fn word_back(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && !self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        while i > 0 && self.chars[i - 1].is_alphanumeric() {
            i -= 1;
        }
        i
    }

    fn word_forward(&self) -> usize {
        let mut i = self.cursor;
        let n = self.chars.len();
        while i < n && !self.chars[i].is_alphanumeric() {
            i += 1;
        }
        while i < n && self.chars[i].is_alphanumeric() {
            i += 1;
        }
        i
    }

    fn delete_word_back(&mut self) {
        let from = self.word_back();
        self.chars.drain(from..self.cursor);
        self.cursor = from;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(e: &mut Editor, code: KeyCode, width: u16) {
        e.key(KeyEvent::new(code, KeyModifiers::NONE), width);
    }

    #[test]
    fn wraps_at_the_last_space_that_fits_and_cuts_long_words() {
        let e = Editor::new("abc def ghi\nhttps://example.com/x");
        // Width 9 leaves 8 columns of text.
        let rows: Vec<String> = e.rows(9).iter().map(|&r| e.row_text(r)).collect();
        assert_eq!(rows, ["abc def ", "ghi", "https://", "example.", "com/x"]);
    }

    #[test]
    fn an_empty_text_and_a_trailing_newline_still_have_a_row() {
        assert_eq!(Editor::new("").rows(10), [VRow { start: 0, end: 0, last: true }]);
        let e = Editor::new("ab\n");
        assert_eq!(e.rows(10).len(), 2);
        assert_eq!(e.cursor_at(&e.rows(10)), (1, 0));
    }

    #[test]
    fn typing_and_deleting_edit_at_the_cursor() {
        let mut e = Editor::new("helo");
        press(&mut e, KeyCode::Left, 20);
        press(&mut e, KeyCode::Char('l'), 20);
        assert_eq!(e.text(), "hello");
        press(&mut e, KeyCode::End, 20);
        press(&mut e, KeyCode::Enter, 20);
        press(&mut e, KeyCode::Char('x'), 20);
        press(&mut e, KeyCode::Backspace, 20);
        press(&mut e, KeyCode::Backspace, 20);
        assert_eq!(e.text(), "hello");
        e.key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT), 20);
        assert_eq!(e.text(), "");
    }

    #[test]
    fn up_and_down_keep_the_column_across_a_short_line() {
        let mut e = Editor::new("abcdef\nab\nabcdef");
        e.cursor = 5; // after "abcde"
        press(&mut e, KeyCode::Down, 20);
        assert_eq!(e.cursor, 9, "end of the short line");
        press(&mut e, KeyCode::Down, 20);
        assert_eq!(e.cursor, 15, "back to column 5");
        press(&mut e, KeyCode::Down, 20);
        assert_eq!(e.cursor, 16, "past the last row is the end");
    }

    #[test]
    fn a_click_places_the_cursor_on_the_wrapped_row() {
        let mut e = Editor::new("abc def ghi");
        e.click(1, 1, 9); // second row is "ghi"
        assert_eq!(e.cursor, 9);
        e.click(30, 0, 9); // past the end of a wrapped row: before its last character
        assert_eq!(e.cursor, 7);
        e.click(30, 1, 9); // past the end of the line: the end
        assert_eq!(e.cursor, 11);
    }
}
