//! File watching and reaction to outside changes (design 6.6, F7, F8).

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use fcard_io::{
    fs::{self, FileStamp, Loaded},
    watch::{self, FsChange},
};
use fcard_logic::focus::LineEdit;
use gpui_kit::{
    AppContext as _, AsyncWindowContext, Context, WeakEntity, Window,
    component::input::RopeExt as _,
};

use crate::{
    contracts::{TextChange, WorkspaceEvent},
    documents::Disk,
    notify::{Level, notify},
    workspace::Workspace,
};

#[derive(Clone, Copy)]
enum Source {
    Project,
    Config,
}

impl Source {
    fn wrap(self, changes: Vec<FsChange>) -> Batch {
        match self {
            Self::Project => Batch::Project(changes),
            Self::Config => Batch::Config(changes),
        }
    }
}

async fn pump(
    rx: async_channel::Receiver<Batch>,
    this: WeakEntity<Workspace>,
    cx: &mut AsyncWindowContext,
) {
    while let Ok(batch) = rx.recv().await {
        if this
            .update_in(cx, |ws, window, cx| ws.on_batch(batch, window, cx))
            .is_err()
        {
            break;
        }
    }
}

/// A batch from one of the two watchers.
pub(crate) enum Batch {
    Project(Vec<FsChange>),
    Config(Vec<FsChange>),
}

fn path_of(change: &FsChange) -> Option<&Path> {
    match change {
        FsChange::Created(p) | FsChange::Modified(p) | FsChange::Removed(p) => Some(p),
        FsChange::Rescan => None,
    }
}

impl Workspace {
    /// Forward watcher batches (they arrive on the watcher's thread) to the main thread.
    pub(crate) fn start_pump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, rx) = async_channel::unbounded();
        self.tx = tx;
        self.pump = Some(cx.spawn_in(window, async move |this, cx| {
            pump(rx, this, cx).await;
        }));
    }

    pub(crate) fn watch_project(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        let exclude = self.settings.files_exclude.clone();
        self.spawn_watcher(Source::Project, root, exclude, cx);
    }

    pub(crate) fn watch_config(&mut self, cx: &mut Context<Self>) {
        if self.persist {
            self.spawn_watcher(Source::Config, self.config_dir.clone(), Vec::new(), cx);
        }
    }

    /// Starting a recursive watch walks the tree: do it off the main thread.
    fn spawn_watcher(
        &mut self,
        source: Source,
        root: PathBuf,
        exclude: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let tx = self.tx.clone();
        let task = cx.background_spawn(async move {
            let shown = root.clone();
            watch::watch(&root, exclude, move |b| {
                tx.try_send(source.wrap(b)).ok();
            })
            .map_err(|e| log::warn!("cannot watch {}: {e}", shown.display()))
            .ok()
        });
        cx.spawn(async move |this, cx| {
            let Some(w) = task.await else { return };
            this.update(cx, |ws, _| match source {
                Source::Project => ws.project_watcher = Some(w),
                Source::Config => ws.config_watcher = Some(w),
            })
            .ok();
        })
        .detach();
    }

    fn on_batch(&mut self, batch: Batch, window: &mut Window, cx: &mut Context<Self>) {
        let (changes, project) = match batch {
            Batch::Project(c) => (c, true),
            Batch::Config(c) => (c, false),
        };
        let rescan = changes.iter().any(|c| matches!(c, FsChange::Rescan));
        let touched: Vec<PathBuf> = self
            .docs
            .iter()
            .filter(|d| !d.virtual_doc)
            .filter(|d| rescan || changes.iter().any(|c| path_of(c) == Some(d.path.as_path())))
            .map(|d| d.path.clone())
            .collect();
        for path in touched {
            self.recheck(path, window, cx);
        }
        let settings_path = self.config_dir.join("settings.json");
        if changes
            .iter()
            .any(|c| path_of(c) == Some(settings_path.as_path()))
        {
            self.reload_settings(window, cx);
        }
        let theme_path = self.config_dir.join("theme.json");
        if changes
            .iter()
            .any(|c| path_of(c) == Some(theme_path.as_path()))
        {
            self.reload_theme(window, cx);
        }
        if project {
            self.emit(WorkspaceEvent::FilesChanged(changes.into()), window, cx);
        }
    }

    /// Compare an open document with the disk and react (clean: reload; dirty: banner; gone: Deleted).
    pub(crate) fn recheck(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .document(&path)
            .is_some_and(|d| d.is_ready() && !d.virtual_doc)
        {
            return;
        }
        let probe = path.clone();
        let task = cx.background_spawn(async move { fs::stamp(&probe) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |ws, window, cx| ws.rechecked(&path, result, window, cx))
                .ok();
        })
        .detach();
    }

    fn rechecked(
        &mut self,
        path: &Path,
        result: std::io::Result<FileStamp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|d| d.path == path) else {
            return;
        };
        match result {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                doc.disk = Disk::Deleted;
                cx.notify();
            }
            Err(e) => log::warn!("cannot stat {}: {e}", path.display()),
            Ok(stamp) if doc.stamp == Some(stamp) => {
                if doc.disk == Disk::Deleted {
                    doc.disk = Disk::InSync;
                    cx.notify();
                }
            }
            Ok(_) if doc.is_dirty() => {
                doc.disk = Disk::Changed;
                cx.notify();
            }
            Ok(_) => Self::reload(path, window, cx),
        }
    }

    /// Replace the buffer with the file on disk, keeping the cursor (banner "Reload", clean docs).
    pub(crate) fn reload(path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let (read, id) = (path.to_path_buf(), path.to_path_buf());
        let task = cx.background_spawn(async move { fs::load(&read) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |ws, window, cx| match result {
                Ok(loaded) => ws.reloaded(&id, loaded, window, cx),
                Err(e) => {
                    notify(
                        window,
                        cx,
                        Level::Error,
                        format!("Cannot reload {}: {e}", id.display()),
                    );
                }
            })
            .ok();
        })
        .detach();
    }

    fn reloaded(
        &mut self,
        path: &Path,
        loaded: Loaded,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ix) = self.index_of(path) else {
            return;
        };
        let is_active = self.active == Some(ix);
        let Some(doc) = self.docs.get_mut(ix) else {
            return;
        };
        let (old_len, new_len) = (doc.state.read(cx).text().len(), loaded.text.len());
        let old_lines = doc.state.read(cx).text().lines_len();
        let new_lines = loaded.text.lines().count();
        let cursor = doc.state.read(cx).cursor_position();
        doc.state.update(cx, |s, cx| {
            s.set_value(loaded.text, window, cx);
            if is_active {
                s.set_cursor_position(cursor, window, cx);
            }
        });
        doc.version += 1;
        doc.saved = doc.version;
        doc.format = loaded.format;
        doc.stamp = Some(loaded.stamp);
        doc.disk = Disk::InSync;
        doc.backup = None;
        let version = doc.version;
        let change = TextChange {
            start_byte: 0,
            old_end_byte: old_len,
            new_end_byte: new_len,
        };
        let id = path.to_path_buf();
        let lines = Arc::from([LineEdit {
            start: 0,
            removed: u32::try_from(old_lines).unwrap_or(u32::MAX),
            inserted: u32::try_from(new_lines).unwrap_or(u32::MAX),
        }]);
        self.schedule_outline(&id, Duration::ZERO, window, cx);
        self.emit(
            WorkspaceEvent::DocumentEdited {
                id,
                version,
                changes: Arc::from([change]),
                lines,
            },
            window,
            cx,
        );
        cx.notify();
    }

    /// Banner "Keep mine": accept the disk's current stamp so the next save may overwrite it.
    fn stamp_accepted(&mut self, path: &Path, stamp: Option<FileStamp>, cx: &mut Context<Self>) {
        if let Some(d) = self.docs.iter_mut().find(|d| d.path == path) {
            d.stamp = stamp;
            d.disk = Disk::InSync;
            cx.notify();
        }
    }

    pub(crate) fn keep_mine(path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let probe = path.to_path_buf();
        let id = path.to_path_buf();
        let task = cx.background_spawn(async move { fs::stamp(&probe) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |ws, _, cx| ws.stamp_accepted(&id, result.ok(), cx))
                .ok();
        })
        .detach();
    }
}
