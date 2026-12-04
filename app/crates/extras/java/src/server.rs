//! jdtls: lifecycle, document sync, diagnostics, status (design 7.2). Main-thread state in a global.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use fcard_core::{Workspace, WorkspaceEvent};
use fcard_io::{
    jdtls,
    lsp::{self, Client, Incoming, IncomingRx, ReplyRx},
};
use fcard_logic::lsp::{path_to_uri, uri_to_path};
use gpui_kit::{App, AppContext as _, AsyncApp, Global, component::input::Rope};
use serde_json::{Value, json};

use crate::convert;

const RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(300);

#[derive(Default)]
pub struct Shared(pub Rc<RefCell<Server>>);
impl Global for Shared {}

/// What jdtls last received for one open document.
struct Synced {
    version: i32,
    /// `None` until `didOpen` was sent.
    sent: Option<Rope>,
}

#[derive(Default)]
pub struct Server {
    client: Option<Arc<Client>>,
    root: Option<PathBuf>,
    ready: bool,
    /// Bumped on every start/stop: messages of an older process are ignored.
    generation: u64,
    crashes: Vec<Instant>,
    docs: HashMap<PathBuf, Synced>,
    /// Status bar text, e.g. "Java: importing".
    pub status: String,
}

pub fn is_java(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "java")
}

fn state(cx: &App) -> Option<Rc<RefCell<Server>>> {
    cx.try_global::<Shared>().map(|s| s.0.clone())
}

fn uri(path: &Path) -> String {
    path_to_uri(&path.to_string_lossy())
}

fn set_status(cx: &mut App, text: impl Into<String>) {
    if let Some(st) = state(cx) {
        st.borrow_mut().status = text.into();
    }
    cx.refresh_windows();
}

fn editor_text(path: &Path, cx: &App) -> Option<Rope> {
    let ws = Workspace::global(cx);
    let doc = ws.read(cx).document(path)?;
    doc.is_ready().then(|| doc.editor().read(cx).text().clone())
}

pub fn on_event(ev: &WorkspaceEvent, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    match ev {
        WorkspaceEvent::ProjectOpened { root } => {
            stop(&st, cx);
            st.borrow_mut().crashes.clear();
            start(root.clone(), cx);
        }
        WorkspaceEvent::ProjectClosing => stop(&st, cx),
        WorkspaceEvent::DocumentOpened(path) if is_java(path) => {
            st.borrow_mut().docs.insert(
                path.clone(),
                Synced {
                    version: 0,
                    sent: None,
                },
            );
            crate::editor::install(path, cx);
            sync(path, cx);
        }
        WorkspaceEvent::DocumentEdited { id, .. } => sync(id, cx),
        WorkspaceEvent::DocumentSaved(path) => {
            if let Some(c) = client_for(&st.borrow(), path) {
                c.notify(
                    "textDocument/didSave",
                    &json!({"textDocument": {"uri": uri(path)}}),
                );
            }
        }
        WorkspaceEvent::DocumentClosed(path) => {
            let mut s = st.borrow_mut();
            let opened = s.docs.remove(path).is_some_and(|d| d.sent.is_some());
            if let Some(c) = s.client.as_ref().filter(|_| s.ready && opened) {
                c.notify(
                    "textDocument/didClose",
                    &json!({"textDocument": {"uri": uri(path)}}),
                );
            }
        }
        _ => {}
    }
}

/// The client, when the document was opened on the server.
fn client_for(s: &Server, path: &Path) -> Option<Arc<Client>> {
    let opened = s.docs.get(path).is_some_and(|d| d.sent.is_some());
    s.client.clone().filter(|_| s.ready && opened)
}

/// Send the editor's text when it differs from what jdtls has. Full sync: always correct [C3].
/// shortcut: whole text per change, move to incremental `didChange` if large files lag.
fn sync_text(path: &Path, text: &Rope, cx: &App) -> Option<Arc<Client>> {
    let st = state(cx)?;
    let mut s = st.borrow_mut();
    let client = s.client.clone().filter(|_| s.ready)?;
    let doc = s.docs.get_mut(path)?;
    if doc.sent.as_ref() == Some(text) {
        return Some(client);
    }
    doc.version = doc.version.saturating_add(1);
    let id = json!({"uri": uri(path), "version": doc.version});
    if doc.sent.is_none() {
        let item = json!({"uri": uri(path), "languageId": "java", "version": doc.version, "text": text.to_string()});
        client.notify("textDocument/didOpen", &json!({ "textDocument": item }));
    } else {
        client.notify(
            "textDocument/didChange",
            &json!({"textDocument": id, "contentChanges": [{"text": text.to_string()}]}),
        );
    }
    doc.sent = Some(text.clone());
    Some(client)
}

fn sync(path: &Path, cx: &App) {
    if let Some(text) = editor_text(path, cx) {
        sync_text(path, &text, cx);
    }
}

/// Sync `text`, then send a request that gives up after 5 s (completion) or 10 s [F2].
/// `None` = no server.
pub fn request(
    path: &Path,
    text: &Rope,
    (method, params): (&str, &Value),
    cx: &App,
) -> Option<ReplyRx> {
    let client = sync_text(path, text, cx)?;
    Some(send(&client, method, params, cx))
}

/// A request not tied to a document (e.g. `java/classFileContents`). `None` = no server.
pub fn request_raw(method: &str, params: &Value, cx: &App) -> Option<ReplyRx> {
    let st = state(cx)?;
    let client = {
        let s = st.borrow();
        s.client.clone().filter(|_| s.ready)?
    };
    Some(send(&client, method, params, cx))
}

fn send(client: &Arc<Client>, method: &str, params: &Value, cx: &App) -> ReplyRx {
    let secs = if method == "textDocument/completion" {
        5
    } else {
        10
    };
    let timeout = Duration::from_secs(secs);
    let (id, rx) = client.request(method, params);
    let client = client.clone();
    let timer = cx.background_executor().timer(timeout);
    cx.background_spawn(async move {
        timer.await;
        client.cancel(id);
    })
    .detach();
    rx
}

/// The result of a request; `Null` on error, timeout or exit.
pub async fn value(rx: ReplyRx) -> Value {
    match rx.recv().await {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            log::debug!("jdtls error: {e}");
            Value::Null
        }
        Err(_) => Value::Null,
    }
}

fn start(root: PathBuf, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    let generation = {
        let mut s = st.borrow_mut();
        s.generation = s.generation.wrapping_add(1);
        s.root = Some(root.clone());
        s.ready = false;
        s.generation
    };
    set_status(cx, "Java: starting");
    let dir = root.clone();
    let launch = cx.background_spawn(async move {
        let cmd = jdtls::command(&dir, None)?;
        lsp::start(cmd, "java").map_err(|e| format!("cannot run java: {e}"))
    });
    cx.spawn(async move |cx| {
        let (client, incoming) = match launch.await {
            Ok(v) => v,
            Err(e) => {
                log::warn!("jdtls: {e}");
                cx.update(|cx| set_status(cx, format!("Java: {e}")));
                return;
            }
        };
        let client = Arc::new(client);
        let ok = cx.update(|cx| started(&client, generation, cx));
        if !ok {
            return;
        }
        cx.spawn(async move |cx| read_incoming(&incoming, generation, cx).await)
            .detach();
        initialize(&client, &root, generation, cx).await;
    })
    .detach();
}

fn started(client: &Arc<Client>, generation: u64, cx: &mut App) -> bool {
    let Some(st) = state(cx) else { return false };
    let mut s = st.borrow_mut();
    if s.generation != generation {
        return false;
    }
    s.client = Some(client.clone());
    true
}

async fn initialize(client: &Arc<Client>, root: &Path, generation: u64, cx: &mut AsyncApp) {
    let (_, rx) = client.request("initialize", &init_params(root));
    if !matches!(rx.recv().await, Ok(Ok(_))) {
        return;
    }
    client.notify("initialized", &json!({}));
    cx.update(|cx| {
        let Some(st) = state(cx) else { return };
        let paths: Vec<PathBuf> = {
            let mut s = st.borrow_mut();
            if s.generation != generation {
                return;
            }
            s.ready = true;
            s.docs.keys().cloned().collect()
        };
        set_status(cx, "Java: importing");
        for p in paths {
            sync(&p, cx);
        }
    });
}

/// jdtls settings (`java.*`): wider completion than its defaults. Sent at start and on
/// `workspace/configuration`.
fn java_settings() -> Value {
    json!({"java": {
        "completion": {
            "enabled": true,
            // Default 50 cuts off long member lists; 0 (no limit) is slow on big classpaths.
            "maxResults": 200,
            // `hm` also finds `HashMap`.
            "matchCase": "off",
            "chain": {"enabled": true},
            "favoriteStaticMembers": [
                "org.junit.Assert.*",
                "org.junit.jupiter.api.Assertions.*",
                "org.junit.jupiter.api.Assumptions.*",
                "org.mockito.Mockito.*",
                "org.mockito.ArgumentMatchers.*",
                "java.util.Objects.requireNonNull",
                "java.util.stream.Collectors.*",
                "java.lang.Math.*",
            ],
            "filteredTypes": ["java.awt.*", "com.sun.*", "sun.*", "jdk.*", "org.graalvm.*"],
            "importOrder": ["#", "java", "javax", "org", "com", ""],
        },
    }})
}

/// One `workspace/configuration` answer: the asked section of [`java_settings`], or null.
fn config_item(item: &Value, all: &Value) -> Value {
    let section = item
        .get("section")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if section.is_empty() {
        return all.clone();
    }
    section
        .split('.')
        .try_fold(all, |v, key| v.get(key))
        .cloned()
        .unwrap_or(Value::Null)
}

fn init_params(root: &Path) -> Value {
    let name = root
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    json!({
        "processId": std::process::id(),
        "rootUri": uri(root),
        "workspaceFolders": [{"uri": uri(root), "name": name}],
        "capabilities": {
            "workspace": {
                "configuration": true,
                "workspaceFolders": true,
                "applyEdit": true,
                "workspaceEdit": {"documentChanges": true},
                "symbol": {"dynamicRegistration": false},
            },
            "window": {"workDoneProgress": true},
            "textDocument": {
                "synchronization": {"didSave": true},
                "completion": {"completionItem": {
                    "snippetSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                }},
                "codeAction": {
                    "codeActionLiteralSupport": {"codeActionKind": {"valueSet": [
                        "", "quickfix", "refactor", "refactor.extract", "refactor.inline",
                        "refactor.rewrite", "source", "source.organizeImports",
                    ]}},
                    "resolveSupport": {"properties": ["edit"]},
                    "dataSupport": true,
                    "isPreferredSupport": true,
                },
                "hover": {"contentFormat": ["markdown", "plaintext"]},
                "rename": {"prepareSupport": true},
                "formatting": {},
                "definition": {"linkSupport": true},
                "publishDiagnostics": {},
            },
        },
        "initializationOptions": {
            "extendedClientCapabilities": {"classFileContentsSupport": true},
            "settings": java_settings(),
        },
    })
}

async fn read_incoming(incoming: &IncomingRx, generation: u64, cx: &mut AsyncApp) {
    while let Ok(msg) = incoming.recv().await {
        let current = cx.update(|cx| handle(msg, generation, cx));
        if !current {
            return;
        }
    }
    cx.update(|cx| exited(generation, cx));
}

/// `workspace/applyEdit` from the server: apply in the active (or first) window.
fn apply_edit(params: &Value, cx: &mut App) -> bool {
    let Some(edit) = params
        .get("edit")
        .and_then(|e| serde_json::from_value::<lsp_types::WorkspaceEdit>(e.clone()).ok())
    else {
        return false;
    };
    let window = cx.active_window().or_else(|| cx.windows().first().copied());
    window
        .and_then(|w| {
            w.update(cx, |_, window, cx| crate::edits::apply(&edit, window, cx))
                .ok()
        })
        .unwrap_or(false)
}

/// Returns false once this process is outdated.
fn handle(msg: Incoming, generation: u64, cx: &mut App) -> bool {
    let Some(st) = state(cx) else { return false };
    let client = {
        let s = st.borrow();
        if s.generation != generation {
            return false;
        }
        s.client.clone()
    };
    match msg {
        Incoming::Notification { method, params } => notification(&method, &params, cx),
        Incoming::Request { id, method, params } => {
            let result = match method.as_str() {
                "workspace/configuration" => {
                    let all = java_settings();
                    let items = params.get("items").and_then(Value::as_array);
                    Value::Array(
                        items
                            .into_iter()
                            .flatten()
                            .map(|i| config_item(i, &all))
                            .collect(),
                    )
                }
                "workspace/applyEdit" => json!({"applied": apply_edit(&params, cx)}),
                _ => Value::Null,
            };
            if let Some(c) = client {
                c.respond(&id, &result);
            }
        }
    }
    true
}

fn notification(method: &str, params: &Value, cx: &mut App) {
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    match method {
        "textDocument/publishDiagnostics" => diagnostics(params, cx),
        "language/status" => match text("type") {
            "Started" => set_status(cx, "Java"),
            "Error" => set_status(cx, format!("Java: {}", text("message"))),
            _ => {}
        },
        "$/progress" => {
            let value = params.get("value").unwrap_or(&Value::Null);
            let get = |k: &str| value.get(k).and_then(Value::as_str).unwrap_or_default();
            let ready = state(cx).is_some_and(|s| s.borrow().status == "Java");
            if !ready && get("kind") != "end" {
                let pct = value
                    .get("percentage")
                    .and_then(Value::as_u64)
                    .map_or_else(String::new, |p| format!(" {p}%"));
                set_status(cx, format!("Java: {}{pct}", get("title").to_lowercase()));
            }
        }
        _ => log::trace!("jdtls: {method}"),
    }
}

fn diagnostics(params: &Value, cx: &mut App) {
    let Some(path) = params
        .get("uri")
        .and_then(Value::as_str)
        .and_then(uri_to_path)
        .map(PathBuf::from)
    else {
        return;
    };
    let list: Vec<lsp_types::Diagnostic> = params
        .get("diagnostics")
        .and_then(|d| serde_json::from_value(d.clone()).ok())
        .unwrap_or_default();
    let ws = Workspace::global(cx);
    let Some(editor) = ws.read(cx).document(&path).map(|d| d.editor().clone()) else {
        return;
    };
    editor.update(cx, |s, cx| {
        let text = s.text().clone();
        if let Some(set) = s.diagnostics_mut() {
            set.reset(&text);
            set.extend(list.into_iter().map(|mut d| {
                d.range = convert::range_to_editor(&text, d.range);
                d
            }));
        }
        cx.notify();
    });
}

fn exited(generation: u64, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    let root = {
        let mut s = st.borrow_mut();
        if s.generation != generation {
            return;
        }
        s.client = None;
        s.ready = false;
        for d in s.docs.values_mut() {
            d.sent = None;
        }
        let now = Instant::now();
        s.crashes
            .retain(|t| now.duration_since(*t) < RESTART_WINDOW);
        if s.crashes.len() >= RESTARTS {
            None
        } else {
            s.crashes.push(now);
            s.root.clone()
        }
    };
    let Some(root) = root else {
        set_status(cx, "Java: failed");
        warn_user(
            cx,
            "Java server keeps crashing; reopen the project to try again",
        );
        return;
    };
    log::warn!("jdtls exited; restarting");
    set_status(cx, "Java: crashed, restarting");
    warn_user(
        cx,
        "Java server stopped unexpectedly; restarting (editing still works)",
    );
    let delay = cx.background_executor().timer(Duration::from_secs(2));
    cx.spawn(async move |cx| {
        delay.await;
        cx.update(|cx| {
            let same = state(cx).is_some_and(|s| s.borrow().generation == generation);
            if same {
                start(root, cx);
            }
        });
    })
    .detach();
}

/// A toast in the active window (O3: the status bar alone is easy to miss).
fn warn_user(cx: &mut App, text: &'static str) {
    if let Some(w) = cx.active_window().or_else(|| cx.windows().first().copied()) {
        w.update(cx, |_, window, cx| {
            fcard_core::notify(window, cx, fcard_core::Level::Warn, text);
        })
        .ok();
    }
}

/// Ask jdtls to exit; the last handle (killing it) drops after 2 s.
fn stop(st: &Rc<RefCell<Server>>, cx: &App) {
    let mut s = st.borrow_mut();
    s.generation = s.generation.wrapping_add(1);
    s.ready = false;
    for d in s.docs.values_mut() {
        d.sent = None;
    }
    if let Some(client) = s.client.take() {
        let (id, reply) = client.request("shutdown", &Value::Null);
        let (timer, waiting) = (
            cx.background_executor().timer(Duration::from_secs(2)),
            client.clone(),
        );
        cx.background_spawn(async move {
            timer.await;
            waiting.cancel(id);
        })
        .detach();
        cx.background_spawn(async move {
            let _ = reply.recv().await;
            client.notify("exit", &Value::Null);
        })
        .detach();
    }
}

pub fn status(cx: &App) -> String {
    state(cx).map_or_else(String::new, |s| s.borrow().status.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_sections() {
        let all = java_settings();
        let ask = |s: &str| config_item(&json!({"section": s}), &all);
        assert_eq!(ask("java.completion.maxResults"), json!(200));
        assert_eq!(ask(""), all);
        assert_eq!(ask("java.nope"), Value::Null);
    }
}
