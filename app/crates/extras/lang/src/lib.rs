//! One extra per language: completion, errors, hover and go to definition from its language
//! server, started with the first file of the language. A missing server is offered for install;
//! without it the file is only highlighted. Go and Rust also have structure (focus, panel,
//! graph). Each can be turned off in settings: `[extras] disabled = ["go"]`. No Run yet.

mod editor;
mod lsp;
mod spec;

use std::{path::Path, sync::Arc};

use fcard_core::{Extra, ExtraHost, Package, StructureProvider};
use fcard_logic::outline::{
    Outline, TypeView,
    code::{self, Lang},
};
use gpui_kit::App;

use spec::Spec;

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

struct Language(&'static Spec);

impl Extra for Language {
    fn id(&self) -> &'static str {
        self.0.id
    }

    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()> {
        if let Some(lang) = self.0.structure {
            host.structure_provider(Arc::new(Structure(lang)));
        }
        lsp::register(self.0, host, cx);
        Ok(())
    }

    fn package(&self) -> Option<Package> {
        Some(Package {
            title: self.0.title,
            server: self.0.server,
            install: self.0.install,
        })
    }
}

/// Every language this crate ships.
pub fn extras() -> Vec<Box<dyn Extra>> {
    spec::ALL
        .iter()
        .map(|s| Box::new(Language(s)) as Box<dyn Extra>)
        .collect()
}
