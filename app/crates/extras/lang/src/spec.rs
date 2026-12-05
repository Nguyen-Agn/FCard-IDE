//! What differs between the languages.

use std::path::Path;

use fcard_logic::outline::code::Lang;

pub struct Spec {
    /// Id in `extras.disabled`.
    pub id: &'static str,
    pub title: &'static str,
    /// Program of the language server.
    pub server: &'static str,
    pub args: &'static [&'static str],
    /// Program and arguments that install the server; `None` = the system's package manager.
    pub install: Option<(&'static str, &'static [&'static str])>,
    /// `(file extension, LSP languageId)`.
    pub files: &'static [(&'static str, &'static str)],
    /// Parsed for focus, panel and graph.
    pub structure: Option<Lang>,
}

impl Spec {
    pub fn language_id(&self, path: &Path) -> Option<&'static str> {
        let ext = path.extension()?.to_str()?;
        self.files.iter().find(|f| f.0 == ext).map(|f| f.1)
    }
}

pub const ALL: [Spec; 8] = [
    Spec {
        id: "go",
        title: "Go",
        server: "gopls",
        args: &[],
        install: Some(("go", &["install", "golang.org/x/tools/gopls@latest"])),
        files: &[("go", "go")],
        structure: Some(Lang::Go),
    },
    Spec {
        id: "rust",
        title: "Rust",
        server: "rust-analyzer",
        args: &[],
        install: Some(("rustup", &["component", "add", "rust-analyzer"])),
        files: &[("rs", "rust")],
        structure: Some(Lang::Rust),
    },
    Spec {
        id: "js",
        title: "JS / TS",
        server: "typescript-language-server",
        args: &["--stdio"],
        install: Some((
            "npm",
            &["install", "-g", "typescript-language-server", "typescript"],
        )),
        files: &[
            ("js", "javascript"),
            ("mjs", "javascript"),
            ("cjs", "javascript"),
            ("jsx", "javascriptreact"),
            ("ts", "typescript"),
            ("tsx", "typescriptreact"),
        ],
        structure: None,
    },
    Spec {
        id: "python",
        title: "Python",
        server: "pyright-langserver",
        args: &["--stdio"],
        install: Some(("npm", &["install", "-g", "pyright"])),
        files: &[("py", "python"), ("pyi", "python")],
        structure: None,
    },
    Spec {
        id: "cpp",
        title: "C / C++",
        server: "clangd",
        args: &[],
        install: None,
        files: &[
            ("c", "c"),
            ("h", "c"),
            ("cpp", "cpp"),
            ("cc", "cpp"),
            ("cxx", "cpp"),
            ("hpp", "cpp"),
            ("hh", "cpp"),
        ],
        structure: None,
    },
    Spec {
        id: "csharp",
        title: "C#",
        server: "csharp-ls",
        args: &[],
        install: Some(("dotnet", &["tool", "install", "--global", "csharp-ls"])),
        files: &[("cs", "csharp")],
        structure: None,
    },
    Spec {
        id: "lua",
        title: "Lua",
        server: "lua-language-server",
        args: &[],
        install: None,
        files: &[("lua", "lua")],
        structure: None,
    },
    Spec {
        id: "ruby",
        title: "Ruby",
        server: "ruby-lsp",
        args: &[],
        install: Some(("gem", &["install", "ruby-lsp"])),
        files: &[("rb", "ruby")],
        structure: None,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_type_has_one_language() {
        let mut seen = std::collections::HashSet::new();
        for spec in &ALL {
            for (ext, _) in spec.files {
                assert!(seen.insert(ext), "{ext} twice");
            }
        }
        let js = ALL.iter().find(|s| s.id == "js");
        let id = js.and_then(|s| s.language_id(Path::new("a/App.tsx")));
        assert_eq!(id, Some("typescriptreact"));
    }
}
