//! Real jdtls (slow, needs the VS Code Java extension): `cargo test -p fcard-io --test jdtls -- --ignored`.

use std::time::{Duration, Instant};

use fcard_io::lsp::{Incoming, IncomingRx, start};
use fcard_logic::lsp::path_to_uri;
use serde_json::{Value, json};

/// The first notification matching `what`; `None` on exit or after 2 minutes.
fn wait_for(incoming: &IncomingRx, what: impl Fn(&str, &Value) -> bool) -> Option<Value> {
    let end = Instant::now() + Duration::from_secs(120);
    while Instant::now() < end {
        if let Incoming::Notification { method, params } = incoming.recv_blocking().ok()?
            && what(&method, &params)
        {
            return Some(params);
        }
    }
    None
}

#[test]
#[ignore = "starts a real jdtls"]
fn diagnostics_and_completion() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let file = root.join("A.java");
    let text = "public class A {\n  void f() { String s = \"😀\"; s.; int x = \"no\"; }\n}\n";
    std::fs::write(&file, text).unwrap();
    let (client, incoming) = start(fcard_io::jdtls::command(root, None).unwrap(), "java").unwrap();
    let uri = path_to_uri(file.to_str().unwrap());
    let caps =
        json!({"textDocument": {"completion": {"completionItem": {"snippetSupport": false}}}});
    let (_, init) = client.request(
        "initialize",
        &json!({"processId": std::process::id(), "rootUri": path_to_uri(root.to_str().unwrap()), "capabilities": caps}),
    );
    init.recv_blocking().unwrap().unwrap();
    client.notify("initialized", &json!({}));
    client.notify(
        "textDocument/didOpen",
        &json!({"textDocument": {"uri": uri, "languageId": "java", "version": 1, "text": text}}),
    );
    let diags = wait_for(&incoming, |m, p| {
        m == "textDocument/publishDiagnostics"
            && p["uri"] == uri
            && p["diagnostics"].as_array().is_some_and(|d| !d.is_empty())
    })
    .unwrap();
    let messages = diags.to_string();
    assert!(
        messages.contains("cannot convert from String to int"),
        "{messages}"
    );
    // After "s." on line 1: 31 chars, 32 UTF-16 units (the emoji counts twice).
    let (_, rx) = client.request(
        "textDocument/completion",
        &json!({"textDocument": {"uri": uri}, "position": {"line": 1, "character": 32}}),
    );
    let reply = rx.recv_blocking().unwrap().unwrap();
    let items = reply["items"].as_array().cloned().unwrap_or_default();
    let first = items
        .iter()
        .find(|i| i["label"].as_str().is_some_and(|l| l.starts_with("length")));
    let edit = &first.expect("String methods offered")["textEdit"];
    assert_eq!(
        edit["range"]["start"],
        json!({"line": 1, "character": 32}),
        "UTF-16 columns"
    );
}
