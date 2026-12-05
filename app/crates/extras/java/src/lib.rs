//! Extra `java`: structure (tree-sitter) and semantics (jdtls) for `*.java` (design 7.2).

mod actions;
use fcard_core::lsp_pos as convert;
mod editor;
mod edits;
mod refactor;
mod server;
mod symbols;

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::Arc,
};

use fcard_core::{Extra, ExtraHost, Package, Slot, Source, StructureProvider, TaskSpec, Workspace};
use fcard_logic::outline::{
    Outline, TypeView,
    java::{outline, referenced_types},
    type_view,
};
use fcard_logic::run_cmd::{self, Command};
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, Render, SharedString, Window,
    div,
};

pub struct Java;

struct JavaStructure;

impl StructureProvider for JavaStructure {
    fn handles(&self, path: &Path) -> bool {
        server::is_java(path)
    }

    fn outline(&self, text: &str, version: u64) -> Outline {
        outline(text, version)
    }

    fn type_view(&self, text: &str, outline: &Outline, path: &[String]) -> Option<TypeView> {
        type_view(outline, path, referenced_types(text, outline, path))
    }

    fn run_spec(&self, root: &Path, src: &Source<'_>) -> Option<TaskSpec> {
        let fqcn = run_cmd::main_class(src.text, src.outline)?;
        let rel = src
            .path
            .strip_prefix(root)
            .unwrap_or(src.path)
            .to_string_lossy();
        let kind = fcard_io::project::kind(root);
        task("Run", root, run_cmd::run_command(kind, &fqcn, &rel)).ok()
    }

    fn test_spec(&self, root: &Path, src: &Source<'_>, symbol: &[String]) -> Option<TaskSpec> {
        let method = src.outline.find(symbol)?;
        if !run_cmd::is_test(src.text, method) {
            return None;
        }
        let class = run_cmd::qualified(src.text, symbol.first()?);
        let kind = fcard_io::project::kind(root);
        let cmd = run_cmd::test_command(kind, &class, &method.name);
        task("Test", root, cmd).ok()
    }
}

fn task(title: &str, root: &Path, cmd: Result<Command, String>) -> Result<TaskSpec, String> {
    let c = cmd?;
    Ok(TaskSpec {
        title: title.to_owned(),
        program: OsString::from(c.program),
        args: c.args.into_iter().map(OsString::from).collect(),
        cwd: PathBuf::from(root),
        env: Vec::new(),
        reuse: true,
    })
}

/// Status item: "Java: importing 40%", "Java: failed"...
struct Status;

impl Render for Status {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ws = Workspace::global(cx);
        let java = ws
            .read(cx)
            .active_document()
            .is_some_and(|d| d.path.extension().is_some_and(|e| e == "java"));
        div().children(java.then(|| SharedString::from(server::status(cx))))
    }
}

impl Extra for Java {
    fn id(&self) -> &'static str {
        "java"
    }

    fn package(&self) -> Option<Package> {
        Some(Package {
            title: "Java",
            server: "jdtls (installed separately)",
            install: None,
        })
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        host.structure_provider(Arc::new(JavaStructure));
        cx.set_global(server::Shared::default());
        host.view(Slot::Status, |_, cx| cx.new(|_| Status).into());
        refactor::register(host, cx);
        fcard_core::set_symbol_search(symbols::provider(), cx);
        host.on_event(|ev, _, cx| server::on_event(ev, cx));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_and_test_specs() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("A.java");
        let src = "package p;\npublic class A {\n public static void main(String[] a) {}\n @Test void t() {}\n}";
        let o = outline(src, 0);
        let run = JavaStructure
            .run_spec(
                d.path(),
                &Source {
                    path: &f,
                    text: src,
                    outline: &o,
                },
            )
            .unwrap();
        assert_eq!(
            (run.title.as_str(), run.program.to_str()),
            ("Run", Some("java"))
        );
        assert_eq!(run.args, [OsString::from("A.java")]);
        assert!(
            JavaStructure
                .test_spec(
                    d.path(),
                    &Source {
                        path: &f,
                        text: src,
                        outline: &o
                    },
                    &["A".into(), "t()".into()]
                )
                .is_none()
        );
        fcard_io::fs::create_file(&d.path().join("pom.xml"), "").unwrap();
        let t = JavaStructure
            .test_spec(
                d.path(),
                &Source {
                    path: &f,
                    text: src,
                    outline: &o,
                },
                &["A".into(), "t()".into()],
            )
            .unwrap();
        assert!(t.args.iter().any(|a| a == "-Dtest=p.A#t"));
        assert!(
            JavaStructure
                .test_spec(
                    d.path(),
                    &Source {
                        path: &f,
                        text: src,
                        outline: &o
                    },
                    &["A".into(), "main(String[])".into()]
                )
                .is_none()
        );
    }
}
