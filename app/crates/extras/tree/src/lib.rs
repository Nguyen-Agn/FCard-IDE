//! Extra `tree`: lazy project tree in the left column (design 7.1).

mod pure;
mod view;

use fcard_core::{Command, Extra, ExtraHost};
use gpui_kit::{App, AppContext as _, actions};

use view::{Handle, TreeView};

actions!(
    fcard_tree,
    [NewFile, NewFolder, RenameEntry, MoveToTrash, CopyPath]
);

pub struct Tree;

fn always(_: &App) -> bool {
    true
}

impl Extra for Tree {
    fn id(&self) -> &'static str {
        "tree"
    }

    fn activate(&self, host: &mut ExtraHost, _: &mut App) -> anyhow::Result<()> {
        let cmd = |id, action: Box<dyn gpui_kit::Action>, title, icon, key| Command {
            id,
            action,
            title,
            icon,
            default_key: Some(key),
            hub: None,
            enabled: always,
        };
        host.command(cmd(
            "tree-new-file",
            Box::new(NewFile),
            "New File",
            "icons/file-plus.svg",
            "ctrl-n",
        ));
        host.command(cmd(
            "tree-new-folder",
            Box::new(NewFolder),
            "New Folder",
            "icons/folder-plus.svg",
            "ctrl-shift-n",
        ));
        host.command(cmd(
            "tree-rename",
            Box::new(RenameEntry),
            "Rename",
            "icons/pencil.svg",
            "f2",
        ));
        host.command(cmd(
            "tree-trash",
            Box::new(MoveToTrash),
            "Move to Trash",
            "icons/trash.svg",
            "delete",
        ));
        host.command(cmd(
            "tree-copy-path",
            Box::new(CopyPath),
            "Copy Path",
            "icons/copy.svg",
            "ctrl-shift-c",
        ));
        let exclude = host.global_settings().files_exclude.clone();
        host.left_view("Tree", "icons/folder-tree.svg", move |window, cx| {
            let view = cx.new(|cx| TreeView::new(exclude, window, cx));
            cx.set_global(Handle(view.clone()));
            view.into()
        });
        host.on_event(|ev, _, cx| {
            if let Some(view) = cx.try_global::<Handle>().map(|h| h.0.clone()) {
                view.update(cx, |v, cx| v.on_event(ev, cx));
            }
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
