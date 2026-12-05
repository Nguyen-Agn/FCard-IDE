//! `gopls` and `rust-analyzer`: started with the first file of their language; document sync,
//! diagnostics, restarts and status.
// shortcut: no quick fix, rename or format yet; add them when asked.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use fcard_core::{
    Choice, ExtraHost, Level, Slot, TaskSpec, TaskState, Workspace, WorkspaceEvent, ask, lsp_pos,
    notify, task_host,
};
use fcard_io::{
    lsp::{self, Client, Incoming, IncomingRx, ReplyRx},
    servers,
};
use fcard_logic::{
    lsp::{path_to_uri, uri_to_path},
    outline::code::Lang,
};
use gpui_kit::{
    App, AppContext as _, AsyncApp, Context, Global, IntoElement, ParentElement as _, Render,
    SharedString, Window, component::input::Rope, div,
};
use serde_json::{Value, json};

use crate::editor;

const RESTARTS: u8 = 3;

/// The program and arguments that install the server.
pub fn install_command(lang: Lang) -> (&'static str, &'static [&'static str]) {
    match lang {
        Lang::Go => ("go", &["install", "golang.org/x/tools/gopls@latest"]),
        Lang::Rust => ("rustup", &["component", "add", "rust-analyzer"]),
    }
}

pub fn server_name(lang: Lang) -> &'static str {
    match lang {
        Lang::Go => "gopls",
        Lang::Rust => "rust-analyzer",
    }
}

fn language_id(lang: Lang) -> &'static str {
    match lang {
        Lang::Go => "go",
        Lang::Rust => "rust",
    }
}

pub fn lang_of(path: &Path) -> Option<Lang> {
    Lang::of_extension(path.extension()?.to_str()?)
}

pub fn uri(path: &Path) -> String {
    path_to_uri(&path.to_string_lossy())
}

#[derive(Default)]
struct Server {
    /// `None` while starting and after a failure.
    client: Option<Arc<Client>>,
    ready: bool,
    failed: bool,
    /// Title of the running `$/progress`, e.g. "indexing 40%".
    progress: Option<String>,
}

struct Doc {
    lang: Lang,
    version: i32,
    /// `None` until `didOpen` was sent.
    sent: Option<Rope>,
}

#[derive(Default)]
struct State {
    /// Bumped on project change: tasks of an older project are ignored.
    generation: u64,
    root: Option<PathBuf>,
    servers: HashMap<&'static str, Server>,
    crashes: HashMap<&'static str, u8>,
    docs: HashMap<PathBuf, Doc>,
}

#[derive(Default)]
struct Shared(Rc<RefCell<State>>);
impl Global for Shared {}

fn state(cx: &App) -> Option<Rc<RefCell<State>>> {
    cx.try_global::<Shared>().map(|s| s.0.clone())
}

pub fn register(lang: Lang, host: &mut ExtraHost, cx: &mut App) {
    if !cx.has_global::<Shared>() {
        cx.set_global(Shared::default());
    }
    host.view(Slot::Status, move |_, cx| cx.new(|_| Status(lang)).into());
    host.on_event(move |ev, _, cx| on_event(lang, ev, cx));
}

/// Each language extra handles only its own documents, so a disabled one stays silent.
fn on_event(own: Lang, ev: &WorkspaceEvent, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    match ev {
        WorkspaceEvent::ProjectOpened { root } => {
            let mut s = st.borrow_mut();
            s.generation = s.generation.wrapping_add(1);
            s.root = Some(root.clone());
            s.servers.remove(server_name(own)); // dropping a client kills its process
            s.crashes.remove(server_name(own));
        }
        WorkspaceEvent::ProjectClosing => {
            let mut s = st.borrow_mut();
            s.generation = s.generation.wrapping_add(1);
            s.servers.remove(server_name(own));
        }
        WorkspaceEvent::DocumentOpened(path) if lang_of(path) == Some(own) => {
            opened(path, own, cx);
        }
        WorkspaceEvent::DocumentEdited { id, .. } if lang_of(id) == Some(own) => sync(id, cx),
        WorkspaceEvent::DocumentSaved(path) if lang_of(path) == Some(own) => saved(path, cx),
        WorkspaceEvent::DocumentClosed(path) if lang_of(path) == Some(own) => closed(path, cx),
        _ => {}
    }
}

fn closed(path: &Path, cx: &App) {
    let Some(st) = state(cx) else { return };
    let mut s = st.borrow_mut();
    let Some(doc) = s.docs.remove(path).filter(|d| d.sent.is_some()) else {
        return;
    };
    let server = s.servers.get(server_name(doc.lang));
    if let Some(c) = server.and_then(|v| v.client.as_ref()) {
        let id = json!({"textDocument": {"uri": uri(path)}});
        c.notify("textDocument/didClose", &id);
    }
}

/// The server did write: `rust-analyzer` runs `cargo check` (most of its errors) on save.
fn saved(path: &Path, cx: &App) {
    let Some(st) = state(cx) else { return };
    let s = st.borrow();
    let Some(doc) = s.docs.get(path).filter(|d| d.sent.is_some()) else {
        return;
    };
    let server = s.servers.get(server_name(doc.lang));
    if let Some(c) = server.and_then(|v| v.client.as_ref()) {
        let id = json!({"textDocument": {"uri": uri(path)}});
        c.notify("textDocument/didSave", &id);
    }
}

fn opened(path: &Path, lang: Lang, cx: &mut App) {
    editor::install(path, cx);
    let Some(st) = state(cx) else { return };
    let doc = Doc {
        lang,
        version: 0,
        sent: None,
    };
    st.borrow_mut().docs.insert(path.to_path_buf(), doc);
    start(lang, cx);
    sync(path, cx);
}

fn start(lang: Lang, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    let name = server_name(lang);
    let (root, generation) = {
        let mut s = st.borrow_mut();
        let Some(root) = s.root.clone() else { return };
        if s.servers.contains_key(name) {
            return;
        }
        s.servers.insert(name, Server::default());
        (root, s.generation)
    };
    let dir = root.clone();
    let launch = cx.background_spawn(async move { lsp::start(servers::command(name, &dir), name) });
    cx.spawn(async move |cx| {
        let (client, incoming) = match launch.await {
            Ok(v) => v,
            Err(e) => {
                log::warn!("{name}: {e}");
                cx.update(|cx| failed(lang, generation, cx));
                return;
            }
        };
        let client = Arc::new(client);
        let reader = client.clone();
        cx.spawn(async move |cx| read(&reader, &incoming, lang, generation, cx).await)
            .detach();
        initialize(&client, &root, name, generation, cx).await;
    })
    .detach();
}

async fn initialize(
    client: &Arc<Client>,
    root: &Path,
    name: &'static str,
    generation: u64,
    cx: &mut AsyncApp,
) {
    let params = json!({
        "processId": std::process::id(),
        "rootUri": uri(root),
        "workspaceFolders": [{"uri": uri(root), "name": "root"}],
        "capabilities": {
            "workspace": {"configuration": true, "workspaceFolders": true},
            "window": {"workDoneProgress": true},
            "textDocument": {
                "synchronization": {"didSave": true},
                "completion": {"completionItem": {
                    "snippetSupport": false,
                    "documentationFormat": ["markdown", "plaintext"],
                    "resolveSupport": {"properties": ["documentation", "detail", "additionalTextEdits"]},
                }},
                "hover": {"contentFormat": ["markdown", "plaintext"]},
                "definition": {"linkSupport": true},
                "publishDiagnostics": {},
            },
        },
    });
    let (_, rx) = client.request("initialize", &params);
    if !matches!(rx.recv().await, Ok(Ok(_))) {
        return;
    }
    client.notify("initialized", &json!({}));
    cx.update(|cx| ready(client, name, generation, cx));
}

fn ready(client: &Arc<Client>, name: &'static str, generation: u64, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    let paths: Vec<PathBuf> = {
        let mut s = st.borrow_mut();
        if s.generation != generation {
            return;
        }
        let server = s.servers.entry(name).or_default();
        server.client = Some(client.clone());
        server.ready = true;
        s.docs.keys().cloned().collect()
    };
    for p in paths {
        sync(&p, cx);
    }
    cx.refresh_windows();
}

/// The server did not start or went away: restart a few times, then say how to install it.
fn failed(lang: Lang, generation: u64, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    let name = server_name(lang);
    let again = {
        let mut s = st.borrow_mut();
        if s.generation != generation {
            return;
        }
        // Never ready means it cannot run: retrying would only fail again.
        let was_ready = s.servers.get(name).is_some_and(|v| v.ready);
        let count = s.crashes.entry(name).or_default();
        *count = count.saturating_add(1);
        let again = was_ready && *count <= RESTARTS;
        for d in s.docs.values_mut().filter(|d| d.lang == lang) {
            d.sent = None;
        }
        if again {
            s.servers.remove(name);
        } else {
            let server = Server {
                failed: true,
                ..Server::default()
            };
            s.servers.insert(name, server);
        }
        again
    };
    if again {
        start(lang, cx);
    } else {
        offer_install(lang, generation, cx);
    }
    cx.refresh_windows();
}

/// Ask whether to install the server that is not running. Nothing is installed unasked.
fn offer_install(lang: Lang, generation: u64, cx: &mut App) {
    let Some(window) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        return;
    };
    let name = server_name(lang);
    let (program, args) = install_command(lang);
    let command = format!("{program} {}", args.join(" "));
    let can_run = task_host(cx).is_some();
    window
        .update(cx, |_, window, cx| {
            if !can_run {
                let text = format!("{name} is not running. Install it with: {command}");
                notify(window, cx, Level::Warn, text);
                return;
            }
            let run = move |window: &mut Window, cx: &mut App| {
                install(lang, generation, window, cx);
            };
            let choices = vec![Choice::new("Install", run), Choice::dismiss("Not now")];
            let title = format!("Install {name}?");
            let body = format!("{name} is not running. This runs: {command}");
            ask(window, cx, title, body, choices);
        })
        .ok();
}

/// Run the install command in a task terminal; start the server when it succeeds.
fn install(lang: Lang, generation: u64, window: &mut Window, cx: &mut App) {
    let (Some(host), Some(st)) = (task_host(cx), state(cx)) else {
        return;
    };
    let Some(root) = st.borrow().root.clone() else {
        return;
    };
    let (program, args) = install_command(lang);
    let spec = TaskSpec {
        title: format!("Install {}", server_name(lang)),
        program: program.into(),
        args: args.iter().map(Into::into).collect(),
        // The project folder: rustup then picks the project's toolchain.
        cwd: root,
        env: Vec::new(),
        reuse: true,
    };
    let id = match host.run(spec, window, cx) {
        Ok(id) => id,
        Err(e) => {
            notify(window, cx, Level::Error, format!("Install failed: {e}"));
            return;
        }
    };
    cx.spawn(async move |cx| {
        let mut now = TaskState::Running;
        while now == TaskState::Running {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            now = cx.update(|cx| host.state(id, cx));
        }
        cx.update(|cx| {
            if now == TaskState::Exited(Some(0)) {
                retry(lang, generation, cx);
            } else {
                offer_install(lang, generation, cx); // failed: leave a button to try again
            }
        });
    })
    .detach();
}

/// Forget the failure and start again, unless the project changed meanwhile.
fn retry(lang: Lang, generation: u64, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    {
        let mut s = st.borrow_mut();
        if s.generation != generation {
            return;
        }
        s.servers.remove(server_name(lang));
        s.crashes.remove(server_name(lang));
    }
    start(lang, cx);
    cx.refresh_windows();
}

/// Handle the server's messages until it exits. Its requests must be answered or it stalls.
async fn read(
    client: &Client,
    incoming: &IncomingRx,
    lang: Lang,
    generation: u64,
    cx: &mut AsyncApp,
) {
    while let Ok(msg) = incoming.recv().await {
        match msg {
            Incoming::Request { id, method, params } => {
                client.respond(&id, &answer(&method, &params));
            }
            Incoming::Notification { method, params } => {
                cx.update(|cx| notification(lang, generation, &method, &params, cx));
            }
        }
    }
    cx.update(|cx| failed(lang, generation, cx));
}

fn notification(lang: Lang, generation: u64, method: &str, params: &Value, cx: &mut App) {
    let Some(st) = state(cx) else { return };
    if st.borrow().generation != generation {
        return;
    }
    match method {
        "textDocument/publishDiagnostics" => diagnostics(params, cx),
        "$/progress" => {
            if let Some(v) = st.borrow_mut().servers.get_mut(server_name(lang)) {
                v.progress = progress(params, v.progress.take());
            }
            cx.refresh_windows();
        }
        _ => log::trace!("{}: {method}", server_name(lang)),
    }
}

/// The status text after a `$/progress`: the title (kept from `begin`) and percentage.
fn progress(params: &Value, current: Option<String>) -> Option<String> {
    let value = params.get("value")?;
    let get = |k: &str| value.get(k).and_then(Value::as_str);
    if get("kind") == Some("end") {
        return None;
    }
    let title = get("title").map(str::to_lowercase).or_else(|| {
        let old = current?;
        Some(old.split(" (").next().unwrap_or(&old).to_owned())
    })?;
    match value.get("percentage").and_then(Value::as_u64) {
        Some(p) => Some(format!("{title} ({p}%)")),
        None => Some(title),
    }
}

fn diagnostics(params: &Value, cx: &mut App) {
    let path = params.get("uri").and_then(Value::as_str);
    let Some(path) = path.and_then(uri_to_path).map(PathBuf::from) else {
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
                d.range = lsp_pos::range_to_editor(&text, d.range);
                d
            }));
        }
        cx.notify();
    });
}

/// `workspace/configuration` wants one entry per asked item; null means "your default".
fn answer(method: &str, params: &Value) -> Value {
    if method != "workspace/configuration" {
        return Value::Null;
    }
    let n = params
        .get("items")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    Value::Array(vec![Value::Null; n])
}

/// Send `text` when it differs from what the server has (full sync). `None` = no server yet.
pub fn sync_text(path: &Path, text: &Rope, cx: &App) -> Option<Arc<Client>> {
    let st = state(cx)?;
    let mut s = st.borrow_mut();
    let State { servers, docs, .. } = &mut *s;
    let doc = docs.get_mut(path)?;
    let server = servers.get(server_name(doc.lang))?;
    let client = server.client.clone().filter(|_| server.ready)?;
    if doc.sent.as_ref() == Some(text) {
        return Some(client);
    }
    doc.version = doc.version.saturating_add(1);
    if doc.sent.is_none() {
        let item = json!({"uri": uri(path), "languageId": language_id(doc.lang),
            "version": doc.version, "text": text.to_string()});
        client.notify("textDocument/didOpen", &json!({ "textDocument": item }));
    } else {
        client.notify(
            "textDocument/didChange",
            &json!({"textDocument": {"uri": uri(path), "version": doc.version},
                "contentChanges": [{"text": text.to_string()}]}),
        );
    }
    doc.sent = Some(text.clone());
    Some(client)
}

fn sync(path: &Path, cx: &App) {
    let ws = Workspace::global(cx);
    let text = ws
        .read(cx)
        .document(path)
        .map(|d| d.editor().read(cx).text().clone());
    if let Some(text) = text {
        sync_text(path, &text, cx);
    }
}

/// Send a request on the current `text`; it is given up after `secs`. `None` = no server.
pub fn request(
    path: &Path,
    text: &Rope,
    (method, params): (&str, &Value),
    cx: &App,
) -> Option<ReplyRx> {
    let client = sync_text(path, text, cx)?;
    let secs = if method == "textDocument/completion" {
        5
    } else {
        10
    };
    let (id, rx) = client.request(method, params);
    let timer = cx.background_executor().timer(Duration::from_secs(secs));
    cx.background_spawn(async move {
        timer.await;
        client.cancel(id);
    })
    .detach();
    Some(rx)
}

/// The result of a request; `Null` on error, timeout or exit.
pub async fn value(rx: ReplyRx) -> Value {
    match rx.recv().await {
        Ok(Ok(v)) => v,
        _ => Value::Null,
    }
}

/// Status item of one language, only while one of its files is active.
struct Status(Lang);

impl Render for Status {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = Workspace::global(cx);
        let own = ws
            .read(cx)
            .active_document()
            .is_some_and(|d| lang_of(&d.path) == Some(self.0));
        let text = own.then(|| state(cx)).flatten().and_then(|st| {
            let name = server_name(self.0);
            let s = st.try_borrow().ok()?;
            let server = s.servers.get(name)?;
            Some(match (server.failed, server.ready, &server.progress) {
                (true, ..) => format!("{name}: not running"),
                (_, false, _) => format!("{name}: starting"),
                (_, true, Some(p)) => format!("{name}: {p}"),
                (_, true, None) => name.to_owned(),
            })
        });
        div().children(text.map(SharedString::from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_commands() {
        let line = |l| {
            let (p, a) = install_command(l);
            format!("{p} {}", a.join(" "))
        };
        assert_eq!(line(Lang::Rust), "rustup component add rust-analyzer");
        assert_eq!(line(Lang::Go), "go install golang.org/x/tools/gopls@latest");
    }

    #[test]
    fn progress_keeps_its_title_until_the_end() {
        let at = |v: Value, old| progress(&json!({ "value": v }), old);
        let begin = at(json!({"kind": "begin", "title": "Indexing"}), None);
        assert_eq!(begin.as_deref(), Some("indexing"));
        let report = at(json!({"kind": "report", "percentage": 40}), begin);
        assert_eq!(report.as_deref(), Some("indexing (40%)"));
        let next = at(json!({"kind": "report", "percentage": 90}), report);
        assert_eq!(next.as_deref(), Some("indexing (90%)"));
        assert_eq!(at(json!({"kind": "end"}), next), None);
    }
}
