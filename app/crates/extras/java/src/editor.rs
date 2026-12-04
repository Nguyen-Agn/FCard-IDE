//! Editor providers backed by jdtls: completion, hover, go to definition.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use anyhow::Result;
use fcard_core::{Location, VirtualDoc, Workspace};
use fcard_logic::lsp::{path_to_uri, uri_to_path};
use gpui_kit::{
    App, AppContext as _, Task, Window,
    component::input::{
        CompletionProvider, DefinitionProvider, HoverProvider, Rope, ShowDocumentHandler,
    },
};
use lsp_types::{
    CompletionContext, CompletionResponse, GotoDefinitionResponse, Hover, HoverContents,
    LocationLink, MarkedString, ShowDocumentParams,
};
use serde_json::{Value, json};

use crate::{actions, convert, server};

struct Provider {
    path: PathBuf,
    /// What the last completion request offered (for auto-import).
    last: actions::Last,
}

impl Provider {
    /// `{textDocument, position}` for a byte offset.
    fn at(&self, text: &Rope, offset: usize) -> Value {
        json!({
            "textDocument": {"uri": path_to_uri(&self.path.to_string_lossy())},
            "position": convert::offset_to_lsp(text, offset),
        })
    }

    /// Send a request and parse its result on the background executor.
    fn ask<T: Send + 'static>(
        &self,
        text: &Rope,
        (method, params): (&str, &Value),
        cx: &App,
        parse: impl FnOnce(Value, Rope) -> T + Send + 'static,
    ) -> Option<Task<T>> {
        let rx = server::request(&self.path, text, (method, params), cx)?;
        let text = text.clone();
        Some(cx.background_spawn(async move { parse(server::value(rx).await, text) }))
    }
}

/// Put the providers on the editor of a freshly opened document.
pub fn install(path: &Path, cx: &mut App) {
    let ws = Workspace::global(cx);
    let Some(editor) = ws.read(cx).document(path).map(|d| d.editor().clone()) else {
        return;
    };
    let last = actions::Last::default();
    let p = Rc::new(Provider {
        path: path.to_path_buf(),
        last: last.clone(),
    });
    actions::watch_imports(path.to_path_buf(), &editor, last, cx);
    let own = path.to_path_buf();
    let show: ShowDocumentHandler =
        Rc::new(move |params, window, cx| show(&own, params, window, cx));
    editor.update(cx, |s, _| {
        let lsp = s.lsp_mut();
        lsp.completion_provider = Some(p.clone());
        // Java labels carry the signature and owner (`subtractExact(long x, long y) : long
        // java.lang.Math…`): the 320 px default cuts them. Still capped by the window's right edge.
        lsp.completion_menu.max_width = gpui_kit::px(600.);
        lsp.hover_provider = Some(p.clone());
        lsp.definition_provider = Some(p);
        lsp.code_action_providers.push(Rc::new(actions::Actions {
            path: path.to_path_buf(),
        }));
        lsp.show_document = Some(show);
    });
}

/// Another file: open it at the line. Same file: let the editor move (ranges are converted).
/// A `jdt://` library class opens as a read-only virtual document.
fn show(own: &Path, params: &ShowDocumentParams, window: &mut Window, cx: &mut App) -> bool {
    let uri = params.uri.as_str();
    let line = params.selection.map_or(0, |r| r.start.line);
    if uri.starts_with("jdt:") {
        open_library(uri.to_owned(), line, window, cx);
        return true;
    }
    let Some(path) = uri_to_path(uri).map(PathBuf::from) else {
        return false;
    };
    if path == own {
        return false;
    }
    let ws = Workspace::global(cx);
    window.defer(cx, move |window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_location(&Location::line(path, line), true, window, cx);
        });
    });
    true
}

/// `java/classFileContents` for `uri`, then a read-only tab at `line`.
fn open_library(uri: String, line: u32, window: &mut Window, cx: &mut App) {
    let title = class_title(&uri);
    let rx = server::request_raw("java/classFileContents", &json!({ "uri": uri }), cx);
    window
        .spawn(cx, async move |cx| {
            let text = match rx {
                Some(rx) => server::value(rx).await,
                None => Value::Null,
            };
            let text = text.as_str().filter(|t| !t.is_empty()).map(str::to_owned);
            cx.update(|window, cx| match text {
                Some(text) => Workspace::global(cx).update(cx, |ws, cx| {
                    let doc = VirtualDoc {
                        key: PathBuf::from(uri),
                        title,
                        text,
                        line,
                    };
                    ws.open_virtual(doc, window, cx);
                }),
                None => fcard_core::notify(
                    window,
                    cx,
                    fcard_core::Level::Info,
                    format!("No source for {title}"),
                ),
            })
            .ok();
        })
        .detach();
}

/// Tab title of a `jdt://contents/<module>/<package>/Map$Entry.class?...` URI: `Map.java`.
fn class_title(uri: &str) -> String {
    let path = uri.split(['?', '#']).next().unwrap_or_default();
    let file = path.rsplit('/').next().unwrap_or_default();
    let name = file.split(['$', '.']).next().unwrap_or_default();
    if name.is_empty() {
        "Library.java".to_owned()
    } else {
        format!("{name}.java")
    }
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
        let parse = |v: Value, text: Rope| {
            let raw = serde_json::from_value::<Option<CompletionResponse>>(v)
                .ok()
                .flatten();
            let pending = raw
                .as_ref()
                .map_or_else(Vec::new, |r| actions::pending(&text, r));
            let resp = raw.map_or_else(empty, |r| convert::completions(&text, r));
            (resp, pending)
        };
        let Some(task) = self.ask(text, ("textDocument/completion", &params), cx, parse) else {
            return Task::ready(Ok(empty()));
        };
        let last = self.last.clone();
        cx.spawn(async move |_| {
            let (resp, pending) = task.await;
            *last.borrow_mut() = pending;
            Ok(resp)
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| matches!(c, '.' | '_' | '@' | '$') || c.is_alphanumeric())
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
        let parse = |v: Value, _: Rope| {
            let hover = serde_json::from_value::<Option<Hover>>(v).ok().flatten();
            // The editor anchors the popup itself; a UTF-16 range would be off. jdtls answers
            // whitespace and punctuation with empty contents, which the editor draws as a blank bar.
            Ok(hover
                .filter(|h| !is_blank(&h.contents))
                .map(|h| Hover { range: None, ..h }))
        };
        self.ask(text, ("textDocument/hover", &params), cx, parse)
            .unwrap_or_else(|| Task::ready(Ok(None)))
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
        let own = path_to_uri(&self.path.to_string_lossy());
        let parse = move |v: Value, text: Rope| {
            let resp = serde_json::from_value::<Option<GotoDefinitionResponse>>(v)
                .ok()
                .flatten();
            Ok(links(resp, &own, &text))
        };
        self.ask(text, ("textDocument/definition", &params), cx, parse)
            .unwrap_or_else(|| Task::ready(Ok(Vec::new())))
    }
}

/// Hover contents with no visible text.
fn is_blank(contents: &HoverContents) -> bool {
    let text = |m: &MarkedString| match m {
        MarkedString::String(s) => s.trim().is_empty(),
        MarkedString::LanguageString(l) => l.value.trim().is_empty(),
    };
    match contents {
        HoverContents::Scalar(m) => text(m),
        HoverContents::Array(ms) => ms.iter().all(text),
        HoverContents::Markup(m) => m.value.trim().is_empty(),
    }
}

/// Every answer shape as links; ranges in this file converted to editor columns.
fn links(resp: Option<GotoDefinitionResponse>, own: &str, text: &Rope) -> Vec<LocationLink> {
    let plain = |l: lsp_types::Location| LocationLink {
        origin_selection_range: None,
        target_uri: l.uri,
        target_range: l.range,
        target_selection_range: l.range,
    };
    let list: Vec<LocationLink> = match resp {
        None => Vec::new(),
        Some(GotoDefinitionResponse::Scalar(l)) => vec![plain(l)],
        Some(GotoDefinitionResponse::Array(ls)) => ls.into_iter().map(plain).collect(),
        Some(GotoDefinitionResponse::Link(ls)) => ls,
    };
    list.into_iter()
        .map(|mut l| {
            l.origin_selection_range = None;
            if l.target_uri.as_str() == own {
                l.target_range = convert::range_to_editor(text, l.target_range);
                l.target_selection_range = convert::range_to_editor(text, l.target_selection_range);
            }
            l
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{HoverContents, MarkedString, class_title, is_blank};

    #[test]
    fn blank_hovers() {
        let s = |t: &str| MarkedString::String(t.into());
        assert!(is_blank(&HoverContents::Scalar(s(" \n"))));
        assert!(is_blank(&HoverContents::Array(vec![s(""), s(" ")])));
        assert!(!is_blank(&HoverContents::Array(vec![s(""), s("int x")])));
    }

    #[test]
    fn titles() {
        let u = "jdt://contents/java.base/java.lang/String.class?=p/%5C/opt%5C/jdk%5C/lib%5C/jrt-fs.jar=/=/java.base=/%3Cjava.lang(String.class";
        assert_eq!(class_title(u), "String.java");
        assert_eq!(class_title("jdt://c/m/p/Map$Entry.class"), "Map.java");
        assert_eq!(class_title("jdt://c/"), "Library.java");
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_ends_java(s in ".*") {
            proptest::prop_assert!(std::path::Path::new(&class_title(&s)).extension().is_some_and(|e| e == "java"));
        }
    }
}
