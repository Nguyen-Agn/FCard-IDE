//! Drawing a terminal snapshot: backgrounds, text runs, cursor (design 7.6).
//! Idea and layout of the run painting follow `gpui-terminal` (MIT/Apache), see NOTICE.

use std::{cell::Cell, rc::Rc};

use fcard_io::{
    pty::Pty,
    screen::{CursorShape, Hue, Run, Snapshot, Style},
};
use gpui_kit::{
    App, Bounds, Font, FontStyle, FontWeight, Hsla, Pixels, Point, Rgba, SharedString,
    StrikethroughStyle, TextAlign, TextRun, UnderlineStyle, Window, component::ActiveTheme as _,
    fill, font, point, px, size,
};

use crate::palette;

/// A column or row count as a pixel factor (counts are tiny).
#[expect(
    clippy::cast_precision_loss,
    reason = "screen counts are far below 2^23"
)]
fn n(count: usize) -> f32 {
    count as f32
}

/// Where the grid sits on screen; shared with the mouse handlers.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub origin: Point<Pixels>,
    pub cw: Pixels,
    pub ch: Pixels,
    pub cols: usize,
    pub lines: usize,
}

struct Colors {
    fg: Hsla,
    bg: Hsla,
    selection: Hsla,
    dark: bool,
}

fn rgb3((r, g, b): (u8, u8, u8)) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
    .into()
}

fn hue(color: Hue, dark: bool) -> Option<Hsla> {
    match color {
        Hue::Default => None,
        Hue::Indexed(i) => Some(rgb3(palette::indexed(i, dark))),
        Hue::Rgb(r, g, b) => Some(rgb3((r, g, b))),
    }
}

/// Foreground and optional background of a run (inverse, selection, dim applied).
fn resolve(s: &Style, c: &Colors) -> (Hsla, Option<Hsla>) {
    let (mut fg, mut bg) = (hue(s.fg, c.dark), hue(s.bg, c.dark));
    if s.inverse {
        (fg, bg) = (Some(bg.unwrap_or(c.bg)), Some(fg.unwrap_or(c.fg)));
    }
    if s.selected {
        bg = Some(c.selection);
    }
    let mut fg = fg.unwrap_or(c.fg);
    if s.dim {
        fg.a *= 0.6;
    }
    (fg, bg)
}

fn text_run(run: &Run, fg: Hsla, family: &SharedString) -> TextRun {
    let s = &run.style;
    let mut f: Font = font(family.clone());
    if s.bold {
        f.weight = FontWeight::BOLD;
    }
    if s.italic {
        f.style = FontStyle::Italic;
    }
    TextRun {
        len: run.text.len(),
        font: f,
        color: fg,
        background_color: None,
        underline: s.underline.then(|| UnderlineStyle {
            thickness: px(1.0),
            color: Some(fg),
            wavy: false,
        }),
        strikethrough: s.strike.then(|| StrikethroughStyle {
            thickness: px(1.0),
            color: Some(fg),
        }),
    }
}

/// Cell size of the theme's monospace font: `(cell width, cell height, family, font size)`.
fn cell_size(window: &Window, cx: &App) -> (Pixels, Pixels, SharedString, Pixels) {
    let theme = cx.theme();
    let (family, size) = (theme.mono_font_family.clone(), theme.mono_font_size);
    let ts = window.text_system();
    let id = ts.resolve_font(&font(family.clone()));
    let cw = ts.advance(id, size, 'm').map_or(size * 0.6, |a| a.width);
    (cw, (size * 1.4).round(), family, size)
}

/// A whole number of pixels as a PTY size field.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to u16 first"
)]
fn to_u16(v: f32) -> u16 {
    v.clamp(1.0, f32::from(u16::MAX)) as u16
}

/// Resize the PTY to the view (prepaint) and remember where the grid is.
pub fn prepaint(
    bounds: Bounds<Pixels>,
    pty: &Pty,
    metrics: &Cell<Option<Metrics>>,
    window: &Window,
    cx: &App,
) {
    let (cw, ch, _, _) = cell_size(window, cx);
    let cols = to_u16((f32::from(bounds.size.width) / f32::from(cw)).floor());
    let lines = to_u16((f32::from(bounds.size.height) / f32::from(ch)).floor());
    pty.resize(cols, lines, to_u16(f32::from(cw)), to_u16(f32::from(ch)));
    metrics.set(Some(Metrics {
        origin: bounds.origin,
        cw,
        ch,
        cols: usize::from(cols),
        lines: usize::from(lines),
    }));
}

/// Everything one frame needs besides the snapshot.
struct Frame {
    origin: Point<Pixels>,
    cw: Pixels,
    ch: Pixels,
    font_size: Pixels,
    family: SharedString,
    colors: Colors,
}

impl Frame {
    fn at(&self, row: usize, col: usize) -> Point<Pixels> {
        point(
            self.origin.x + self.cw * n(col),
            self.origin.y + self.ch * n(row),
        )
    }

    fn glyphs(
        &self,
        run: &Run,
        fg: Hsla,
        at: Point<Pixels>,
        (window, cx): (&mut Window, &mut App),
    ) {
        // Glyphs of a monospace font are one cell wide; force it so fallback fonts do not drift
        // (not for runs with wide chars).
        let force = (run.text.chars().count() == run.cells).then_some(self.cw);
        let line = window.text_system().shape_line(
            run.text.clone().into(),
            self.font_size,
            &[text_run(run, fg, &self.family)],
            force,
        );
        line.paint(at, self.ch, TextAlign::Left, None, window, cx)
            .ok();
    }
}

pub fn paint(
    bounds: Bounds<Pixels>,
    pty: &Rc<Pty>,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let (cw, ch, family, font_size) = cell_size(window, cx);
    let theme = cx.theme();
    let frame = Frame {
        origin: bounds.origin,
        cw,
        ch,
        font_size,
        family,
        colors: Colors {
            fg: theme.foreground,
            bg: theme.background,
            selection: theme.selection,
            dark: theme.is_dark(),
        },
    };
    let snap = pty.snapshot();
    for (row, runs) in snap.rows.iter().enumerate() {
        for run in runs {
            paint_run(&frame, row, run, window, cx);
        }
    }
    paint_cursor(&frame, &snap, focused, window, cx);
}

fn paint_run(f: &Frame, row: usize, run: &Run, window: &mut Window, cx: &mut App) {
    let (fg, bg) = resolve(&run.style, &f.colors);
    let origin = f.at(row, run.col);
    if let Some(bg) = bg {
        window.paint_quad(fill(
            Bounds::new(origin, size(f.cw * n(run.cells), f.ch)),
            bg,
        ));
    }
    if run.text.trim().is_empty() && !run.style.underline && !run.style.strike {
        return;
    }
    f.glyphs(run, fg, origin, (window, cx));
}

fn paint_cursor(f: &Frame, snap: &Snapshot, focused: bool, window: &mut Window, cx: &mut App) {
    let Some(cur) = snap.cursor else { return };
    let at = f.at(cur.row, cur.col);
    let cell = Bounds::new(at, size(f.cw, f.ch));
    if !focused {
        window.paint_quad(gpui_kit::outline(
            cell,
            f.colors.fg,
            gpui_kit::BorderStyle::Solid,
        ));
        return;
    }
    match cur.shape {
        CursorShape::Block => {
            window.paint_quad(fill(cell, f.colors.fg));
            let run = Run {
                col: cur.col,
                cells: 1,
                text: cur.ch.to_string(),
                style: Style::PLAIN,
            };
            if cur.ch != ' ' {
                f.glyphs(&run, f.colors.bg, at, (window, cx));
            }
        }
        CursorShape::Underline => {
            let b = Bounds::new(point(at.x, at.y + f.ch - px(2.0)), size(f.cw, px(2.0)));
            window.paint_quad(fill(b, f.colors.fg));
        }
        CursorShape::Beam => {
            window.paint_quad(fill(Bounds::new(at, size(px(2.0), f.ch)), f.colors.fg));
        }
    }
}
