//! Go and Rust outlines via tree-sitter. Methods written apart from their type (Go receivers,
//! Rust `impl`) are gathered by `type_view`.

use super::{Member, Outline, Symbol, SymbolKind, SymbolPath, TypeView, type_view};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser, Tree};

const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Go,
    Rust,
}

impl Lang {
    pub fn of_extension(ext: &str) -> Option<Self> {
        match ext {
            "go" => Some(Self::Go),
            "rs" => Some(Self::Rust),
            _ => None,
        }
    }
}

fn parse(lang: Lang, text: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    let language = match lang {
        Lang::Go => tree_sitter_go::LANGUAGE,
        Lang::Rust => tree_sitter_rust::LANGUAGE,
    };
    parser.set_language(&language.into()).ok()?;
    parser.parse(text, None)
}

pub fn outline(lang: Lang, text: &str, version: u64) -> Outline {
    let mut symbols = Vec::new();
    let mut has_errors = false;
    if let Some(tree) = parse(lang, text) {
        has_errors = tree.root_node().has_error();
        collect(lang, tree.root_node(), text, 0, &mut symbols);
    }
    unique_keys(&mut symbols);
    Outline {
        symbols,
        version,
        has_errors,
    }
}

/// Two `impl X` blocks or `#[cfg]` twins share a key; number the later ones.
fn unique_keys(symbols: &mut [Symbol]) {
    let mut seen = BTreeSet::new();
    for s in symbols {
        let base = s.key.clone();
        let mut n = 1;
        while !seen.insert(s.key.clone()) {
            n += 1;
            s.key = format!("{base} #{n}");
        }
        unique_keys(&mut s.children);
    }
}

fn text_of<'a>(n: Node<'_>, text: &'a str) -> Option<&'a str> {
    text.get(n.byte_range())
}

fn field<'a>(n: Node<'_>, name: &str, text: &'a str) -> Option<&'a str> {
    text_of(n.child_by_field_name(name)?, text)
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn make(text: &str, kind: SymbolKind, decl: Node<'_>, name: Node<'_>) -> Option<Symbol> {
    let label = text_of(name, text)?.to_owned();
    let first = u32::try_from(decl.start_position().row).unwrap_or(u32::MAX);
    let end = decl.end_position();
    let mut last = u32::try_from(end.row).unwrap_or(u32::MAX);
    if end.column == 0 && last > first {
        last -= 1;
    }
    Some(Symbol {
        key: label.clone(),
        name: label,
        kind,
        detail: String::new(),
        is_static: false,
        range: decl.byte_range(),
        name_range: name.byte_range(),
        lines: first..=last,
        children: Vec::new(),
    })
}

/// `(params) : result`, the shape the panel splits.
fn signature(n: Node<'_>, result: &str, text: &str) -> String {
    let params = field(n, "parameters", text).map_or_else(String::new, norm);
    match field(n, result, text) {
        Some(r) => format!("{params} : {}", norm(r)),
        None => params,
    }
}

fn function(lang: Lang, n: Node<'_>, text: &str) -> Option<Symbol> {
    let mut s = make(text, SymbolKind::Method, n, n.child_by_field_name("name")?)?;
    let result = match lang {
        Lang::Go => "result",
        Lang::Rust => "return_type",
    };
    s.detail = signature(n, result, text);
    let receiver = n.child_by_field_name("receiver").and_then(|r| {
        let ty = r.named_child(0)?.child_by_field_name("type")?;
        let ty = text_of(ty, text)?.trim_start_matches('*');
        ty.split('[').next()
    });
    s.key = match receiver {
        Some(r) => format!("{r}.{}()", s.name),
        None => format!("{}()", s.name),
    };
    Some(s)
}

/// A named value with its type: a field, constant, variable or enum variant.
fn value(kind: SymbolKind, n: Node<'_>, name: Node<'_>, text: &str) -> Option<Symbol> {
    let mut s = make(text, kind, n, name)?;
    s.detail = field(n, "type", text).map_or_else(String::new, norm);
    Some(s)
}

fn named_values(kind: SymbolKind, n: Node<'_>, text: &str, out: &mut Vec<Symbol>) {
    let mut c = n.walk();
    let names: Vec<Node<'_>> = n.children_by_field_name("name", &mut c).collect();
    out.extend(names.into_iter().filter_map(|m| value(kind, n, m, text)));
}

fn container(
    (lang, depth): (Lang, usize),
    kind: SymbolKind,
    n: Node<'_>,
    body: Option<Node<'_>>,
    text: &str,
) -> Option<Symbol> {
    let mut s = make(text, kind, n, n.child_by_field_name("name")?)?;
    if let Some(body) = body {
        collect(lang, body, text, depth + 1, &mut s.children);
    }
    Some(s)
}

/// `impl T` and `impl Trait for T`: a type-like block named after `T`.
fn impl_block(n: Node<'_>, text: &str, depth: usize) -> Option<Symbol> {
    let ty = n.child_by_field_name("type")?;
    let mut s = make(text, SymbolKind::Class, n, ty)?;
    let full = norm(&s.name);
    full.split('<')
        .next()
        .unwrap_or(&full)
        .clone_into(&mut s.name);
    s.key = match field(n, "trait", text) {
        Some(t) => format!("impl {} for {full}", norm(t)),
        None => format!("impl {full}"),
    };
    if let Some(body) = n.child_by_field_name("body") {
        collect(Lang::Rust, body, text, depth + 1, &mut s.children);
    }
    Some(s)
}

fn go_type(n: Node<'_>, text: &str, depth: usize) -> Option<Symbol> {
    let ty = n.child_by_field_name("type")?;
    let kind = match ty.kind() {
        "interface_type" => SymbolKind::Interface,
        _ => SymbolKind::Class,
    };
    // A struct's fields sit one level down, in its field list.
    let body = match ty.kind() {
        "struct_type" => ty.named_child(0),
        _ => Some(ty),
    };
    container((Lang::Go, depth), kind, n, body, text)
}

fn collect(lang: Lang, node: Node<'_>, text: &str, depth: usize, out: &mut Vec<Symbol>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut c = node.walk();
    for n in node.children(&mut c) {
        let inner = n.child_by_field_name("body");
        let of = |kind| container((lang, depth), kind, n, inner, text);
        match (lang, n.kind()) {
            (Lang::Go, "function_declaration" | "method_declaration" | "method_elem")
            | (Lang::Rust, "function_item" | "function_signature_item") => {
                out.extend(function(lang, n, text));
            }
            (Lang::Go, "type_spec") => out.extend(go_type(n, text, depth)),
            (Lang::Go, "var_spec" | "field_declaration")
            | (Lang::Rust, "field_declaration" | "static_item") => {
                named_values(SymbolKind::Field, n, text, out);
            }
            (Lang::Go, "const_spec") | (Lang::Rust, "const_item") => {
                named_values(SymbolKind::Constant, n, text, out);
            }
            (Lang::Rust, "enum_variant") => named_values(SymbolKind::EnumMember, n, text, out),
            (Lang::Rust, "struct_item" | "union_item") => out.extend(of(SymbolKind::Class)),
            (Lang::Rust, "enum_item") => out.extend(of(SymbolKind::Enum)),
            (Lang::Rust, "trait_item") => out.extend(of(SymbolKind::Interface)),
            (Lang::Rust, "mod_item") if inner.is_some() => out.extend(of(SymbolKind::Package)),
            (Lang::Rust, "impl_item") => out.extend(impl_block(n, text, depth)),
            (
                _,
                "ERROR"
                | "type_declaration"
                | "const_declaration"
                | "var_declaration"
                | "var_spec_list"
                | "field_declaration_list",
            ) => collect(lang, n, text, depth + 1, out),
            _ => {}
        }
    }
}

fn member(s: &Symbol, path: SymbolPath) -> Member {
    Member {
        name: s.name.clone(),
        key: s.key.clone(),
        kind: s.kind,
        detail: s.detail.clone(),
        is_static: s.is_static,
        path,
        lines: s.lines.clone(),
    }
}

/// Type names referenced in `ranges`.
fn type_names(lang: Lang, text: &str, ranges: &[std::ops::Range<usize>]) -> Vec<String> {
    let mut names = BTreeSet::new();
    let mut stack: Vec<Node<'_>> = Vec::new();
    let tree = parse(lang, text);
    stack.extend(tree.as_ref().map(Tree::root_node));
    while let Some(n) = stack.pop() {
        if n.kind() == "type_identifier" && ranges.iter().any(|r| r.contains(&n.start_byte())) {
            names.extend(text_of(n, text).map(str::to_owned));
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    names.into_iter().collect()
}

fn merge(into: &mut TypeView, from: Option<TypeView>) {
    if let Some(v) = from {
        into.fields.extend(v.fields);
        into.methods.extend(v.methods);
    }
}

/// The panel's view of the type at `path`, with its methods from `impl` blocks or receivers.
/// An empty `path` lists the file's free functions and values.
pub fn view(lang: Lang, text: &str, outline: &Outline, path: &[String]) -> Option<TypeView> {
    let mut view = TypeView {
        name: "functions".to_owned(),
        path: Vec::new(),
        fields: Vec::new(),
        methods: Vec::new(),
        uses: Vec::new(),
    };
    let mut ranges = Vec::new();
    if path.is_empty() {
        for s in outline.symbols.iter().filter(|s| !s.kind.is_type()) {
            let m = member(s, vec![s.key.clone()]);
            match s.kind {
                SymbolKind::Method if !s.key.contains('.') => view.methods.push(m),
                SymbolKind::Field | SymbolKind::Constant => view.fields.push(m),
                _ => continue,
            }
            ranges.push(s.range.clone());
        }
        if view.methods.is_empty() && view.fields.is_empty() {
            return None;
        }
    } else {
        let own = outline.find(path)?;
        view = type_view(outline, path, Vec::new())?;
        ranges.push(own.range.clone());
        let parent = path.get(..path.len().saturating_sub(1))?;
        let siblings = match parent {
            [] => &outline.symbols,
            p => &outline.find(p)?.children,
        };
        let is_impl = |s: &Symbol| s.key.starts_with("impl ");
        for s in siblings.iter().filter(|s| s.key != own.key) {
            let mut at = parent.to_vec();
            at.push(s.key.clone());
            if s.name == own.name && s.kind.is_type() {
                // The struct seen from its `impl`, or another `impl` of it.
                merge(&mut view, type_view(outline, &at, Vec::new()));
                ranges.push(s.range.clone());
            } else if lang == Lang::Go && s.key == format!("{}.{}()", own.name, s.name) {
                view.methods.push(member(s, at));
                ranges.push(s.range.clone());
            }
        }
        if is_impl(own) {
            view.fields.sort_by_key(|m| *m.lines.start());
        }
        view.methods.sort_by_key(|m| *m.lines.start());
    }
    view.uses = type_names(lang, text, &ranges);
    view.uses.retain(|u| u != &view.name);
    Some(view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn p(v: &[&str]) -> SymbolPath {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn names(m: &[Member]) -> Vec<&str> {
        m.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn go_methods_join_their_receiver() {
        let src = "package a\n\ntype B struct{}\n\ntype A struct {\n\tx, y int\n\tb B\n}\n\nfunc (a *A) Run(n int) error {\n\treturn nil\n}\n\nfunc main() {}\n";
        let o = outline(Lang::Go, src, 0);
        assert!(o.find(&p(&["A.Run()"])).is_some());
        let v = view(Lang::Go, src, &o, &p(&["A"])).unwrap();
        assert_eq!(names(&v.fields), ["x", "y", "b"]);
        assert_eq!(names(&v.methods), ["Run"]);
        assert!(v.uses.contains(&"B".to_owned()));
        assert_eq!(
            names(&view(Lang::Go, src, &o, &[]).unwrap().methods),
            ["main"]
        );
    }

    #[test]
    fn rust_impl_blocks_join_their_struct() {
        let src = "struct A {\n    x: u8,\n}\n\nimpl A {\n    fn one(&self) {}\n}\n\nimpl A {\n    fn two() -> u8 { 0 }\n}\n\nfn main() {}\n";
        let o = outline(Lang::Rust, src, 0);
        assert!(o.find(&p(&["impl A #2", "two()"])).is_some());
        for from in ["A", "impl A", "impl A #2"] {
            let v = view(Lang::Rust, src, &o, &p(&[from])).unwrap();
            assert_eq!(names(&v.fields), ["x"], "{from}");
            assert_eq!(names(&v.methods), ["one", "two"], "{from}");
        }
        let at = src.find("one").unwrap();
        assert_eq!(o.at(at).unwrap().0, p(&["impl A", "one()"]));
    }

    proptest! {
        #[test]
        fn any_text_is_safe(s in "(func|fn|type|struct|impl|for|[(){};*. \n]|[a-zA-Z\u{e9}]){0,60}") {
            for lang in [Lang::Go, Lang::Rust] {
                let o = outline(lang, &s, 0);
                for sym in &o.symbols {
                    prop_assert!(s.get(sym.range.clone()).is_some());
                    let _ = view(lang, &s, &o, std::slice::from_ref(&sym.key));
                }
                let _ = view(lang, &s, &o, &[]);
            }
        }
    }
}
