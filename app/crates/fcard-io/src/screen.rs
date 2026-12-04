//! What a terminal shows, as plain data: styled runs per row. Pure (no PTY, no GPUI).

/// A color as the terminal program asked for it; the view maps it to the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hue {
    Default,
    /// ANSI 0..=15 or the xterm 256-color index.
    Indexed(u8),
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "one flag per SGR attribute")]
pub struct Style {
    pub fg: Hue,
    pub bg: Hue,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub dim: bool,
    pub inverse: bool,
    pub selected: bool,
}

impl Style {
    pub const PLAIN: Style = Style {
        fg: Hue::Default,
        bg: Hue::Default,
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        dim: false,
        inverse: false,
        selected: false,
    };

    /// Nothing to draw for a blank cell in this style.
    fn invisible_blank(self) -> bool {
        self.bg == Hue::Default && !(self.underline || self.strike || self.inverse || self.selected)
    }
}

/// One grid cell as read from the emulator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub row: usize,
    pub col: usize,
    pub ch: char,
    pub style: Style,
    /// Occupies two columns.
    pub wide: bool,
}

/// Neighbouring cells of one style: drawn as one text run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub col: usize,
    /// Width in columns.
    pub cells: usize,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Beam,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub row: usize,
    pub col: usize,
    pub ch: char,
    pub shape: CursorShape,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub rows: Vec<Vec<Run>>,
    pub cursor: Option<Cursor>,
    /// Lines scrolled back from the bottom (0 = live).
    pub display_offset: usize,
    pub app_cursor: bool,
    pub bracketed_paste: bool,
    pub alt_screen: bool,
}

/// Group `cells` (row-major, left to right; wide-char spacers already dropped) into runs.
/// Blank cells with no visible style are dropped; the view positions each run by column.
pub fn group_runs(cells: impl IntoIterator<Item = Cell>, lines: usize) -> Vec<Vec<Run>> {
    let mut rows: Vec<Vec<Run>> = vec![Vec::new(); lines];
    for c in cells {
        let Some(row) = rows.get_mut(c.row) else {
            continue;
        };
        let width = if c.wide { 2 } else { 1 };
        if c.ch == ' ' && c.style.invisible_blank() {
            continue;
        }
        match row.last_mut() {
            Some(r) if r.style == c.style && r.col + r.cells == c.col => {
                r.text.push(c.ch);
                r.cells += width;
            }
            _ => row.push(Run {
                col: c.col,
                cells: width,
                text: c.ch.to_string(),
                style: c.style,
            }),
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: usize, col: usize, ch: char, style: Style) -> Cell {
        Cell {
            row,
            col,
            ch,
            style,
            wide: false,
        }
    }

    #[test]
    fn same_style_neighbours_merge() {
        let red = Style {
            fg: Hue::Indexed(1),
            ..Style::PLAIN
        };
        let cells = [
            cell(0, 0, 'a', Style::PLAIN),
            cell(0, 1, 'b', Style::PLAIN),
            cell(0, 2, 'c', red),
            cell(0, 3, 'd', red),
        ];
        let rows = group_runs(cells, 1);
        let texts: Vec<_> = rows
            .iter()
            .flatten()
            .map(|r| (r.col, r.text.as_str()))
            .collect();
        assert_eq!(texts, [(0, "ab"), (2, "cd")]);
    }

    #[test]
    fn blanks_split_runs_and_background_blanks_stay() {
        let on = Style {
            bg: Hue::Indexed(4),
            ..Style::PLAIN
        };
        let cells = [
            cell(0, 0, 'a', Style::PLAIN),
            cell(0, 1, ' ', Style::PLAIN),
            cell(0, 2, 'b', Style::PLAIN),
            cell(1, 0, ' ', on),
        ];
        let rows = group_runs(cells, 2);
        assert_eq!(rows.first().map(Vec::len), Some(2));
        assert_eq!(rows.get(1).map(Vec::len), Some(1));
    }

    #[test]
    fn wide_chars_take_two_columns() {
        let w = Cell {
            wide: true,
            ..cell(0, 0, '界', Style::PLAIN)
        };
        let rows = group_runs([w, cell(0, 2, 'x', Style::PLAIN)], 1);
        let run = rows.first().and_then(|r| r.first());
        assert_eq!(run.map(|r| r.cells), Some(3));
    }
}
