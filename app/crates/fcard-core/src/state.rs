//! Open-folder dialog and emergency-copy recovery at startup (design 6.5).

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use fcard_io::backup::{self, Backup};
use gpui_kit::{AppContext as _, Context, PathPromptOptions, Window};

use crate::{
    documents::{Cont, Document},
    notify::{Choice, Level, ask, notify},
    workspace::Workspace,
};

impl Workspace {
    /// Ctrl+O: native folder picker, then open it (asking about unsaved files first).
    pub fn open_folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let picked = rx.await.ok().and_then(Result::ok).flatten();
            let Some(dir) = picked.and_then(|v| v.into_iter().next()) else {
                return;
            };
            this.update_in(cx, |ws, window, cx| {
                ws.confirm_dirty(Cont::OpenProject(dir), window, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Offer Restore / Discard for every emergency copy left by a crash.
    pub(crate) fn check_backups(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.persist {
            return;
        }
        let task = cx.background_spawn(async move { backup::list() });
        cx.spawn_in(window, async move |this, cx| match task.await {
            Ok(list) => {
                this.update_in(cx, |_, window, cx| Self::restore_next(list, window, cx))
                    .ok();
            }
            Err(e) => log::warn!("cannot list backups: {e}"),
        })
        .detach();
    }

    pub(crate) fn restore_next(mut list: Vec<Backup>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(b) = list.pop() else { return };
        let ws = cx.weak_entity();
        let rest = Rc::new(RefCell::new(list));
        let (rest1, rest2) = (rest.clone(), rest);
        let (path, text) = (b.original.clone(), b.text);
        let p2 = path.clone();
        let choices = vec![
            Choice::act("Restore", &ws, move |ws, window, cx| {
                ws.restore_doc(path.clone(), text.clone(), window, cx);
                Self::restore_next(rest1.take(), window, cx);
            }),
            Choice::act("Discard", &ws, move |_, window, cx| {
                let p = p2.clone();
                cx.background_spawn(async move { backup::remove(&p).ok() })
                    .detach();
                Self::restore_next(rest2.take(), window, cx);
            }),
        ];
        let body = format!(
            "FCard found unsaved changes for {} from a previous session.",
            b.original.display()
        );
        ask(window, cx, "Restore unsaved changes?".into(), body, choices);
    }

    fn restore_doc(
        &mut self,
        path: PathBuf,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.index_of(&path) {
            Some(ix) if self.docs.get(ix).is_some_and(Document::is_ready) => {
                notify(
                    window,
                    cx,
                    Level::Warn,
                    format!(
                        "{} is already open; its saved copy was kept.",
                        path.display()
                    ),
                );
            }
            _ => {
                let ix = self
                    .index_of(&path)
                    .unwrap_or_else(|| self.add_doc(path, window, cx));
                if let Some(d) = self.docs.get_mut(ix) {
                    d.restore = Some(text);
                }
                self.activate(ix, true, window, cx);
            }
        }
    }
}
