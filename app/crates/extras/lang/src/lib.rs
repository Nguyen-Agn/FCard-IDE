//! Extras `go` and `rust`: structure (focus, panel, graph), completion, errors, hover and go to
//! definition. Each can be turned off in settings: `"extras.disabled": ["go"]`. No Run yet.

mod editor;
mod lsp;

use std::{path::Path, sync::Arc};

use fcard_core::{Extra, ExtraHost, Package, StructureProvider};
use fcard_logic::outline::{
    Outline, TypeView,
    code::{self, Lang},
};
use gpui_kit::App;

struct Structure(Lang);

impl StructureProvider for Structure {
    fn handles(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .and_then(Lang::of_extension)
            == Some(self.0)
    }

    fn outline(&self, text: &str, version: u64) -> Outline {
        code::outline(self.0, text, version)
    }

    fn type_view(&self, text: &str, outline: &Outline, path: &[String]) -> Option<TypeView> {
        code::view(self.0, text, outline, path)
    }
}

fn activate(lang: Lang, host: &mut ExtraHost, cx: &mut App) {
    host.structure_provider(Arc::new(Structure(lang)));
    lsp::register(lang, host, cx);
}

fn package(title: &'static str, lang: Lang) -> Package {
    Package {
        title,
        server: lsp::server_name(lang),
        install: Some(lsp::install_command(lang)),
    }
}

pub struct Go;

impl Extra for Go {
    fn id(&self) -> &'static str {
        "go"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        activate(Lang::Go, host, cx);
        Ok(())
    }

    fn package(&self) -> Option<Package> {
        Some(package("Go", Lang::Go))
    }
}

pub struct Rust;

impl Extra for Rust {
    fn id(&self) -> &'static str {
        "rust"
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        activate(Lang::Rust, host, cx);
        Ok(())
    }

    fn package(&self) -> Option<Package> {
        Some(package("Rust", Lang::Rust))
    }
}
