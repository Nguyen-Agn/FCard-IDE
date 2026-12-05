//! Editor providers: completion with auto-import, hover and go to definition.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::Result;
use fcard_core::{Location, Workspace, lsp_pos};
use fcard_logic::lsp::{path_to_uri, uri_to_path};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Entity, Task, Window,
    component::input::{
        CompletionProvider, DefinitionProvider, EditorState, HoverProvider, InputEditsEvent, Rope,
        RopeExt as _, ShowDocumentHandler,
    },
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionResponse, CompletionTextEdit,
    GotoDefinitionResponse, Hover, LocationLink, ShowDocumentParams, TextEdit,
};
use serde_json::{Value, json};

use crate::lsp;

/// A listed completion: where it starts, what it inserts, the item as the server sent it.
struct Offer {
    start: usize,
    new_text: String,
    item: CompletionItem,
}

type Offers = Rc<RefCell<Vec<Offer>>>;

struct Provider {
    path: PathBuf,
    offers: Offers,
}

impl Provider {
    fn at(&self, text: &Rope, offset: usize) -> Value {
        json!({
            "textDocument": {"uri": lsp::uri(&self.path)},
            "position": lsp_pos::offset_to_lsp(text, offset),
        })
    }
}

/// Put the providers on the editor of a freshly opened document.
pub fn install(path: &Path, cx: &mut App) {
    let ws = Workspace::global(cx);
    let Some(editor) = ws.read(cx).document(path).map(|d| d.editor().clone()) else {
        return;
    };
    let offers = Offers::default();
    watch_imports(path.to_path_buf(), &editor, offers.clone(), cx);
    let p = Rc::new(Provider {
        path: path.to_path_buf(),
        offers,
    });
    let own = path.to_path_buf();
    let show: ShowDocumentHandler =
        Rc::new(move |params, window, cx| show(&own, params, window, cx));
    editor.update(cx, |s, _| {
        let lsp = s.lsp_mut();
        lsp.completion_provider = Some(p.clone());
        lsp.completion_menu.max_width = gpui_kit::px(600.);
        lsp.hover_provider = Some(p.clone());
        lsp.definition_provider = Some(p);
        lsp.show_document = Some(show);
    });
}

/// Another file: open it at the line. Same file: let the editor move.
fn show(own: &Path, params: &ShowDocumentParams, window: &mut Window, cx: &mut App) -> bool {
    let Some(path) = uri_to_path(params.uri.as_str()).map(PathBuf::from) else {
        return false;
    };
    if path == own {
        return false;
    }
    let line = params.selection.map_or(0, |r| r.start.line);
    let ws = Workspace::global(cx);
    window.defer(cx, move |window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_location(&Location::line(path, line), true, window, cx);
        });
    });
    true
}

fn offers_of(text: &Rope, resp: &CompletionResponse) -> Vec<Offer> {
    let items = match resp {
        CompletionResponse::Array(items) => items,
        CompletionResponse::List(list) => &list.items,
    };
    items
        .iter()
        .filter_map(|item| {
            let (range, new_text) = match item.text_edit.as_ref()? {
                CompletionTextEdit::Edit(e) => (e.range, &e.new_text),
                CompletionTextEdit::InsertAndReplace(e) => (e.replace, &e.new_text),
            };
            Some(Offer {
                start: text.position_to_offset(&lsp_pos::to_editor(text, range.start)),
                new_text: new_text.clone(),
                item: item.clone(),
            })
        })
        .collect()
}

/// The editor has no hook after a completion is inserted: recognise the insertion by its start
/// and text, then add the item's `additionalTextEdits` (the import).
fn watch_imports(path: PathBuf, editor: &Entity<EditorState>, offers: Offers, cx: &mut App) {
    cx.subscribe(editor, move |editor, ev: &InputEditsEvent, cx| {
        for (edit, after) in ev.edits() {
            let Ok(inserted) = after.try_slice(edit.start_byte..edit.new_end_byte) else {
                continue;
            };
            let inserted = inserted.to_string();
            let items: Vec<CompletionItem> = offers
                .borrow()
                .iter()
                .filter(|o| o.start == edit.start_byte && o.new_text == inserted)
                .take(8)
                .map(|o| o.item.clone())
                .collect();
            if items.is_empty() {
                continue;
            }
            offers.borrow_mut().clear();
            let (path, text, editor) = (path.clone(), after.clone(), editor.clone());
            cx.spawn(async move |cx| import(&path, &text, items, &editor, cx).await)
                .detach();
        }
    })
    .detach();
}

async fn import(
    path: &Path,
    text: &Rope,
    items: Vec<CompletionItem>,
    editor: &Entity<EditorState>,
    cx: &mut AsyncApp,
) {
    let mut found: Vec<Vec<TextEdit>> = Vec::new();
    for item in items {
        let mut edits = item.additional_text_edits.clone();
        if edits.is_none() {
            // rust-analyzer computes the import only when asked.
            let params = json!(item);
            let rx =
                cx.update(|cx| lsp::request(path, text, ("completionItem/resolve", &params), cx));
            if let Some(rx) = rx {
                let v = lsp::value(rx).await;
                let resolved = serde_json::from_value::<CompletionItem>(v).ok();
                edits = resolved.and_then(|i| i.additional_text_edits);
            }
        }
        found.push(edits.unwrap_or_default());
    }
    let Some(first) = found.first().filter(|f| !f.is_empty()) else {
        return;
    };
    // Same inserted text from different packages: the editor does not say which was chosen.
    if found.iter().any(|f| f != first) {
        return;
    }
    cx.update(|cx| {
        if let Some(handle) = cx.active_window().or_else(|| cx.windows().first().copied()) {
            handle
                .update(cx, |_, window, cx| {
                    lsp_pos::apply_edits(editor, first, window, cx);
                })
                .ok();
        }
    });
}

fn empty() -> CompletionResponse {
    CompletionResponse::Array(Vec::new())
}

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        trigger: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let mut params = self.at(text, offset);
        if let Some(obj) = params.as_object_mut() {
            obj.insert("context".into(), json!(trigger));
        }
        let Some(rx) = lsp::request(&self.path, text, ("textDocument/completion", &params), cx)
        else {
            return Task::ready(Ok(empty()));
        };
        let text = text.clone();
        let parse = cx.background_spawn(async move {
            let v = lsp::value(rx).await;
            let raw = serde_json::from_value::<Option<CompletionResponse>>(v)
                .ok()
                .flatten();
            let offers = raw.as_ref().map_or_else(Vec::new, |r| offers_of(&text, r));
            let resp = raw.map_or_else(empty, |r| lsp_pos::completions(&text, r));
            (resp, offers)
        });
        let last = self.offers.clone();
        cx.spawn(async move |_| {
            let (resp, offers) = parse.await;
            *last.borrow_mut() = offers;
            Ok(resp)
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| matches!(c, '.' | '_' | ':') || c.is_alphanumeric())
    }
}

impl HoverProvider for Provider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Option<Hover>>> {
        let params = self.at(text, offset);
        let Some(rx) = lsp::request(&self.path, text, ("textDocument/hover", &params), cx) else {
            return Task::ready(Ok(None));
        };
        cx.background_spawn(async move {
            let v = lsp::value(rx).await;
            let hover = serde_json::from_value::<Option<Hover>>(v).ok().flatten();
            // The editor anchors the popup itself.
            Ok(hover
                .filter(|h| !lsp_pos::is_blank(&h.contents))
                .map(|h| Hover { range: None, ..h }))
        })
    }
}

impl DefinitionProvider for Provider {
    fn definitions(
        &self,
        text: &Rope,
        offset: usize,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<Vec<LocationLink>>> {
        let params = self.at(text, offset);
        let method = ("textDocument/definition", &params);
        let Some(rx) = lsp::request(&self.path, text, method, cx) else {
            return Task::ready(Ok(Vec::new()));
        };
        let own = path_to_uri(&self.path.to_string_lossy());
        let text = text.clone();
        cx.background_spawn(async move {
            let v = lsp::value(rx).await;
            let resp = serde_json::from_value::<Option<GotoDefinitionResponse>>(v)
                .ok()
                .flatten();
            Ok(lsp_pos::links(resp, &own, &text))
        })
    }
}
