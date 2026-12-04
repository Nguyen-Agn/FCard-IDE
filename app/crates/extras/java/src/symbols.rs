//! Workspace symbol search through jdtls `workspace/symbol` (design 7.8).

use std::{path::PathBuf, rc::Rc};

use fcard_core::{Location, SymbolHit, SymbolSearch};
use fcard_logic::{lsp::uri_to_path, outline::SymbolKind as Kind};
use gpui_kit::{App, AppContext as _, Task};
use lsp_types::{OneOf, SymbolInformation, SymbolKind, WorkspaceSymbol, WorkspaceSymbolResponse};
use serde_json::json;

use crate::server;

const MAX_HITS: usize = 200;

pub struct JavaSymbols;

pub fn provider() -> Rc<dyn SymbolSearch> {
    Rc::new(JavaSymbols)
}

impl SymbolSearch for JavaSymbols {
    fn search(&self, query: &str, cx: &mut App) -> Task<anyhow::Result<Vec<SymbolHit>>> {
        let Some(rx) = server::request_raw("workspace/symbol", &json!({"query": query}), cx) else {
            return Task::ready(Ok(Vec::new()));
        };
        cx.background_spawn(async move {
            let v = server::value(rx).await;
            let resp = serde_json::from_value::<Option<WorkspaceSymbolResponse>>(v)?;
            Ok(resp.map_or_else(Vec::new, hits))
        })
    }
}

fn kind(k: SymbolKind) -> Kind {
    match k {
        SymbolKind::CLASS => Kind::Class,
        SymbolKind::INTERFACE => Kind::Interface,
        SymbolKind::ENUM => Kind::Enum,
        SymbolKind::STRUCT => Kind::Record,
        SymbolKind::METHOD | SymbolKind::FUNCTION => Kind::Method,
        SymbolKind::CONSTRUCTOR => Kind::Constructor,
        SymbolKind::FIELD | SymbolKind::PROPERTY => Kind::Field,
        SymbolKind::CONSTANT => Kind::Constant,
        SymbolKind::ENUM_MEMBER => Kind::EnumMember,
        SymbolKind::PACKAGE | SymbolKind::NAMESPACE => Kind::Package,
        _ => Kind::Other,
    }
}

fn hit(
    name: String,
    container: Option<String>,
    k: SymbolKind,
    uri: &str,
    line: u32,
) -> Option<SymbolHit> {
    // `jdt://` (class files) and other schemes have no file to open.
    let path = uri_to_path(uri)?;
    Some(SymbolHit {
        name,
        container: container.unwrap_or_default(),
        kind: kind(k),
        location: Location {
            path: PathBuf::from(path),
            line,
            symbol: None,
        },
    })
}

/// LSP response → hits (both shapes), file URIs only, at most [`MAX_HITS`].
pub fn hits(resp: WorkspaceSymbolResponse) -> Vec<SymbolHit> {
    let out: Vec<SymbolHit> = match resp {
        WorkspaceSymbolResponse::Flat(v) => v
            .into_iter()
            .filter_map(|s: SymbolInformation| {
                hit(
                    s.name,
                    s.container_name,
                    s.kind,
                    s.location.uri.as_str(),
                    s.location.range.start.line,
                )
            })
            .take(MAX_HITS)
            .collect(),
        WorkspaceSymbolResponse::Nested(v) => v
            .into_iter()
            .filter_map(|s: WorkspaceSymbol| {
                let (uri, line) = match &s.location {
                    OneOf::Left(l) => (l.uri.as_str().to_owned(), l.range.start.line),
                    OneOf::Right(l) => (l.uri.as_str().to_owned(), 0),
                };
                hit(s.name, s.container_name, s.kind, &uri, line)
            })
            .take(MAX_HITS)
            .collect(),
    };
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_shapes_skip_non_files() {
        let v = serde_json::json!([
            {"name": "deposit", "kind": 6, "containerName": "Account",
             "location": {"uri": "file:///a/Account.java", "range": {"start": {"line": 7, "character": 1}, "end": {"line": 7, "character": 4}}}},
            {"name": "Obj", "kind": 5, "location": {"uri": "jdt://contents/x.class", "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}}},
        ]);
        let h = hits(serde_json::from_value(v).unwrap());
        assert_eq!(h.len(), 1);
        assert_eq!(
            (h[0].kind, h[0].location.line, h[0].container.as_str()),
            (Kind::Method, 7, "Account")
        );
        let v = serde_json::json!([
            {"name": "Account", "kind": 5, "location": {"uri": "file:///a/Account.java"}},
            {"name": "Z", "kind": 11, "location": {"uri": "file:///a/Z.java"}},
        ]);
        let h = hits(serde_json::from_value(v).unwrap());
        assert_eq!(
            (h.len(), h[0].kind, h[1].kind, h[0].location.line),
            (2, Kind::Class, Kind::Interface, 0)
        );
    }
}
