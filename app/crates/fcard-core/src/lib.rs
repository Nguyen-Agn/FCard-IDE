//! Core: workspace, documents, editor host, contracts for extras.

mod commands;
mod contracts;
mod documents;
mod editor;
mod extensions;
mod folding;
mod hub;
mod keys;
pub mod lsp_pos;
mod motion;
mod nav;
mod notify;
mod settings;
mod settings_page;
mod state;
mod structure;
mod theme;
mod watch;
mod workspace;

pub use commands::{
    Back, CloseTab, Commands, CycleTheme, Forward, OpenFolder, OpenSettings, ResetZoom, Save,
    ZoomIn, ZoomOut,
};
pub use contracts::{
    Command, DocumentId, Extra, ExtraHost, Location, Package, Slot, Source, StructureProvider,
    SymbolHit, SymbolSearch, TaskHost, TaskId, TaskSpec, TaskState, TextChange, WorkspaceEvent,
    section, set_symbol_search, set_task_host, symbol_search, task_host,
};
pub use documents::{Document, VirtualDoc};
pub use editor::{Banner, BannerAction};
pub use hub::render_hub;
pub use motion::{Highlight, appear, fade};
pub use notify::{Choice, Level, ask, notify};
pub use theme::{GraphPalette, graph_palette};
pub use workspace::{Boot, ROW_REM, Workspace, open_workspace};

/// Run the app: opens the window and blocks until quit.
pub fn run(boot: Boot) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(e) = open_workspace(cx, boot) {
                log::error!("cannot open window: {e}");
                cx.quit();
            }
        });
}
