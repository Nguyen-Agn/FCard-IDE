//! Function focus plumbing (design 6.3 step 3): show only line 0 and a range, by folding.

use std::{ops::RangeInclusive, path::Path, rc::Rc, sync::Arc, time::Duration};

use fcard_logic::focus::{LineEdit, folds_for, map_lines};
use gpui_kit::{
    App, Context, Entity, Window,
    component::input::{EditorState, FoldRange, RopeExt as _, Spacer, SpacerProvider},
};

use crate::workspace::Workspace;

type Range = RangeInclusive<u32>;

/// A blank row (not in the file) between line 0 and the focused member.
struct Gap(usize);

impl SpacerProvider for Gap {
    fn spacers(&self, _: std::ops::Range<usize>, _: &App) -> Vec<Spacer> {
        vec![Spacer::above(self.0, 1)]
    }
}

/// Candidates = the highlighter's plus ours; fold ours. Gutter arrows of other candidates stay.
fn apply(state: &Entity<EditorState>, range: Option<&Range>, force: bool, cx: &mut App) {
    state.update(cx, |s, cx| {
        let lines = u32::try_from(s.text().lines_len()).unwrap_or(u32::MAX);
        let folds = range.map_or_default(|r| folds_for(r, lines));
        let current: Vec<(usize, usize)> = s
            .display_map()
            .folded_ranges()
            .iter()
            .map(|f| (f.start_line, f.end_line))
            .collect();
        let want: Vec<(usize, usize)> = folds
            .iter()
            .map(|&(a, b)| (a as usize, b as usize))
            .collect();
        if !force && current == want {
            return;
        }
        s.unfold_all(cx);
        let gap = range.map(|r| *r.start() as usize).filter(|&a| a > 0);
        s.set_spacer_provider(gap.map(|a| Rc::new(Gap(a)) as Rc<dyn SpacerProvider>), cx);
        if want.is_empty() {
            return;
        }
        let mut cands: Vec<FoldRange> = s
            .fold_candidates()
            .iter()
            .filter(|c| !want.iter().any(|w| w.0 == c.start_line))
            .map(|c| FoldRange {
                start_line: c.start_line,
                end_line: c.end_line,
            })
            .collect();
        cands.extend(want.iter().map(|&(a, b)| FoldRange {
            start_line: a,
            end_line: b,
        }));
        cands.sort_by_key(|c| c.start_line);
        s.apply_highlighter_fold_candidates(cands, cx);
        for (a, _) in want {
            s.set_folded(a, true, cx);
        }
    });
}

impl Workspace {
    /// The lines the focus currently shows; `None` = everything.
    pub fn visible_lines(&self, path: &Path) -> Option<Range> {
        self.document(path)?.visible.clone()
    }

    /// Show only line 0 and `range` (`None` = show all). Cheap: two folds.
    pub fn set_visible_lines(
        &mut self,
        path: &Path,
        range: Option<Range>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        doc.visible = range;
        self.refold(path, window, cx);
    }

    /// Edits before/inside the range move it; the editor may have dropped folds touching the edit.
    pub(crate) fn map_visible(
        &mut self,
        path: &Path,
        edits: &Arc<[LineEdit]>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        if let Some(r) = doc.visible.take() {
            doc.visible = Some(map_lines(r, edits));
            self.refold(path, window, cx);
        }
    }

    /// Fold now, and check again shortly: the highlighter may replace candidates after a parse.
    pub(crate) fn refold(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        if !doc.is_ready() {
            return; // applied when the load finishes
        }
        apply(&doc.state, doc.visible.as_ref(), true, cx);
        let id = path.to_path_buf();
        doc.fold_task = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            this.update(cx, |ws, cx| ws.recheck_folds(&id, cx)).ok();
        }));
        cx.notify();
    }

    /// While focused the folds are ours: undo a click on a gutter arrow. No-op when they match.
    pub(crate) fn keep_folds(&self, editor: &Entity<EditorState>, cx: &mut App) {
        let doc = self.docs.iter().find(|d| d.state == *editor);
        if let Some(d) = doc.filter(|d| d.is_ready() && d.visible.is_some()) {
            apply(&d.state, d.visible.as_ref(), false, cx);
        }
    }

    fn recheck_folds(&self, path: &Path, cx: &mut App) {
        if let Some(d) = self.document(path) {
            apply(&d.state, d.visible.as_ref(), false, cx);
        }
    }
}
