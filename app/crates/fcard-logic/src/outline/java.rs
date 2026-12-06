//! Java outline via tree-sitter-java. Tolerates broken code: ERROR nodes are looked through.

use super::{Outline, Symbol, SymbolKind};
use std::collections::BTreeSet;
use tree_sitter::{Node, Parser, Tree};

const MAX_DEPTH: usize = 64;

pub(crate) fn parse(text: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_java::LANGUAGE.into())
        .ok()?;
    parser.parse(text, None)
}

/// Classes/interfaces/enums/records (nested too), methods, constructors, fields (one per declarator), enum constants.
pub fn outline(text: &str, version: u64) -> Outline {
    let mut symbols = Vec::new();
    let mut has_errors = false;
    if let Some(tree) = parse(text) {
        has_errors = tree.root_node().has_error();
        collect(tree.root_node(), text, 0, &mut symbols);
    }
    Outline {
        symbols,
        version,
        has_errors,
    }
}

/// Simple type names referenced inside the type at `path`, deduped, sorted, without the type itself.
pub fn referenced_types(text: &str, outline: &Outline, path: &[String]) -> Vec<String> {
    let Some(sym) = outline.find(path) else {
        return Vec::new();
    };
    let Some(tree) = parse(text) else {
        return Vec::new();
    };
    let mut names = BTreeSet::new();
    let mut params = BTreeSet::new();
    let mut stack = vec![tree.root_node()];
    while let Some(n) = stack.pop() {
        if n.end_byte() <= sym.range.start || n.start_byte() >= sym.range.end {
            continue;
        }
        let inside = n.start_byte() >= sym.range.start && n.end_byte() <= sym.range.end;
        if inside {
            note_reference(n, text, &mut names, &mut params);
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    names.remove(sym.name.as_str());
    names.remove("var");
    names
        .into_iter()
        .filter(|n| !params.contains(n))
        .map(str::to_owned)
        .collect()
}

fn note_reference<'a>(
    n: Node<'_>,
    text: &'a str,
    names: &mut BTreeSet<&'a str>,
    params: &mut BTreeSet<&'a str>,
) {
    let Some(t) = text.get(n.byte_range()) else {
        return;
    };
    match n.kind() {
        "type_identifier" => {
            names.insert(t);
        }
        "type_parameter" => {
            let mut c = n.walk();
            if let Some(first) = n.named_children(&mut c).next()
                && let Some(p) = text.get(first.byte_range())
            {
                params.insert(p);
            }
        }
        // `Collections.sort(..)`, `Foo.BAR`: capitalised receiver (not CONSTANT) counts as a type use
        "identifier" if is_static_receiver(n, t) => {
            names.insert(t);
        }
        _ => {}
    }
}

fn is_static_receiver(n: Node<'_>, t: &str) -> bool {
    let first_upper = t.chars().next().is_some_and(char::is_uppercase);
    let has_lower = t.chars().any(char::is_lowercase);
    let recv = n.parent().is_some_and(|p| {
        matches!(
            p.kind(),
            "method_invocation" | "field_access" | "method_reference"
        ) && p.named_child(0).is_some_and(|f| f.id() == n.id())
    });
    first_upper && has_lower && recv
}

fn snap(text: &str, mut i: usize) -> usize {
    i = i.min(text.len());
    while !text.is_char_boundary(i) {
        i = i.saturating_sub(1);
    }
    i
}

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn field_text(n: Node<'_>, field: &str, text: &str) -> Option<String> {
    let c = n.child_by_field_name(field)?;
    Some(norm(text.get(c.byte_range())?))
}

/// Start of the declaration after annotations (modifiers like `public` are kept).
#[derive(Clone, Copy)]
struct Start {
    byte: usize,
    row: usize,
}

fn node_start(n: Node<'_>) -> Start {
    Start {
        byte: n.start_byte(),
        row: n.start_position().row,
    }
}

fn decl_start(n: Node<'_>) -> Start {
    let mut c = n.walk();
    for child in n.children(&mut c) {
        if child.kind() == "modifiers" {
            let mut mc = child.walk();
            let first = child
                .children(&mut mc)
                .find(|m| !matches!(m.kind(), "annotation" | "marker_annotation"));
            if let Some(m) = first {
                return node_start(m);
            }
        } else {
            return node_start(child);
        }
    }
    node_start(n)
}

fn is_static(n: Node<'_>) -> bool {
    let mut c = n.walk();
    let Some(m) = n.children(&mut c).find(|x| x.kind() == "modifiers") else {
        return false;
    };
    let mut mc = m.walk();
    m.children(&mut mc).any(|x| x.kind() == "static")
}

fn make(
    text: &str,
    kind: SymbolKind,
    decl: Node<'_>,
    start: Start,
    name_node: Node<'_>,
) -> Option<Symbol> {
    let name = text.get(name_node.byte_range())?.to_owned();
    let range = snap(text, start.byte)..snap(text, decl.end_byte());
    let name_range = snap(text, name_node.start_byte())..snap(text, name_node.end_byte());
    let first = u32::try_from(start.row).unwrap_or(u32::MAX);
    let end = decl.end_position();
    let mut last = u32::try_from(end.row).unwrap_or(u32::MAX);
    if end.column == 0 && last > first {
        last -= 1;
    }
    Some(Symbol {
        key: name.clone(),
        name,
        kind,
        detail: String::new(),
        is_static: is_static(decl),
        range,
        name_range,
        lines: first..=last,
        children: Vec::new(),
    })
}

fn param_types(params: Node<'_>, text: &str) -> Vec<String> {
    let mut c = params.walk();
    params
        .named_children(&mut c)
        .filter(|p| {
            matches!(
                p.kind(),
                "formal_parameter" | "spread_parameter" | "receiver_parameter"
            )
        })
        .filter_map(|p| {
            if p.kind() == "spread_parameter" {
                let mut pc = p.walk();
                let ty = p
                    .named_children(&mut pc)
                    .find(|x| x.kind() != "modifiers" && x.kind() != "variable_declarator")?;
                return Some(format!("{}...", norm(text.get(ty.byte_range())?)));
            }
            field_text(p, "type", text)
        })
        .collect()
}

fn callable(text: &str, n: Node<'_>, kind: SymbolKind) -> Option<Symbol> {
    let name_node = n.child_by_field_name("name")?;
    let mut sym = make(text, kind, n, decl_start(n), name_node)?;
    let params = n.child_by_field_name("parameters");
    let types = params.map_or_else(Vec::new, |p| param_types(p, text));
    sym.key = format!("{}({})", sym.name, types.join(", "));
    let plist = params
        .and_then(|p| text.get(p.byte_range()))
        .map_or_else(String::new, norm);
    sym.detail = match field_text(n, "type", text) {
        Some(ret) => format!("{plist} : {ret}"),
        None => plist,
    };
    Some(sym)
}

fn fields(text: &str, n: Node<'_>, kind: SymbolKind, out: &mut Vec<Symbol>) {
    let ty = field_text(n, "type", text).unwrap_or_default();
    let start = decl_start(n);
    let mut c = n.walk();
    for d in n.children_by_field_name("declarator", &mut c) {
        let Some(name_node) = d.child_by_field_name("name") else {
            continue;
        };
        if let Some(mut s) = make(text, kind, n, start, name_node) {
            s.detail.clone_from(&ty);
            out.push(s);
        }
    }
}

fn type_decl(text: &str, n: Node<'_>, kind: SymbolKind, depth: usize) -> Option<Symbol> {
    let name_node = n.child_by_field_name("name")?;
    let mut sym = make(text, kind, n, decl_start(n), name_node)?;
    if kind == SymbolKind::Record {
        record_components(text, n, &mut sym.children);
    }
    if let Some(body) = n.child_by_field_name("body") {
        collect(body, text, depth + 1, &mut sym.children);
    }
    Some(sym)
}

fn record_components(text: &str, n: Node<'_>, out: &mut Vec<Symbol>) {
    let Some(params) = n.child_by_field_name("parameters") else {
        return;
    };
    let mut c = params.walk();
    for p in params.named_children(&mut c) {
        let Some(name_node) = p.child_by_field_name("name") else {
            continue;
        };
        if let Some(mut s) = make(text, SymbolKind::Field, p, node_start(p), name_node) {
            s.detail = field_text(p, "type", text).unwrap_or_default();
            s.is_static = false;
            out.push(s);
        }
    }
}

fn enum_constant(text: &str, n: Node<'_>) -> Option<Symbol> {
    let name_node = n.child_by_field_name("name")?;
    make(text, SymbolKind::EnumMember, n, node_start(n), name_node)
}

fn type_kind(kind: &str) -> Option<SymbolKind> {
    Some(match kind {
        "class_declaration" => SymbolKind::Class,
        "interface_declaration" | "annotation_type_declaration" => SymbolKind::Interface,
        "enum_declaration" => SymbolKind::Enum,
        "record_declaration" => SymbolKind::Record,
        _ => return None,
    })
}

/// Walk `node`'s children collecting declarations; unknown wrappers (ERROR, enum body parts) are looked through.
fn collect(node: Node<'_>, text: &str, depth: usize, out: &mut Vec<Symbol>) {
    if depth > MAX_DEPTH {
        return;
    }
    let mut c = node.walk();
    for n in node.children(&mut c) {
        let kind = n.kind();
        if let Some(k) = type_kind(kind) {
            out.extend(type_decl(text, n, k, depth));
            continue;
        }
        match kind {
            "method_declaration" => out.extend(callable(text, n, SymbolKind::Method)),
            "constructor_declaration" | "compact_constructor_declaration" => {
                out.extend(callable(text, n, SymbolKind::Constructor));
            }
            "field_declaration" => fields(text, n, SymbolKind::Field, out),
            "constant_declaration" => fields(text, n, SymbolKind::Constant, out),
            "enum_constant" => out.extend(enum_constant(text, n)),
            "ERROR" | "enum_body_declarations" | "class_body" | "enum_body" | "interface_body" => {
                collect(n, text, depth + 1, out);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::{SymbolPath, type_view};
    use proptest::prelude::*;

    const ACCOUNT: &str = include_str!("../../../../testdata/Account.java");

    fn p(v: &[&str]) -> SymbolPath {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    fn check_invariants(text: &str, syms: &[Symbol]) {
        for s in syms {
            assert!(text.is_char_boundary(s.range.start) && text.is_char_boundary(s.range.end));
            assert!(text.is_char_boundary(s.name_range.start));
            assert!(s.range.start <= s.range.end && s.lines.start() <= s.lines.end());
            check_invariants(text, &s.children);
        }
    }

    #[test]
    fn account_demo() {
        let o = outline(ACCOUNT, 7);
        assert_eq!(o.version, 7);
        assert_eq!(o.symbols.len(), 1);
        let acc = o.symbols.first().unwrap();
        assert_eq!(
            (acc.kind, acc.name.as_str()),
            (SymbolKind::Class, "Account")
        );
        let keys: Vec<_> = acc.children.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "id",
                "balance",
                "Account(String)",
                "deposit(long)",
                "withdraw(long)",
                "getBalance()",
                "getId()"
            ]
        );
        let id = o.find(&p(&["Account", "id"])).unwrap();
        assert_eq!(
            (id.kind, id.detail.as_str(), id.is_static),
            (SymbolKind::Field, "String", false)
        );
        let bal = o.find(&p(&["Account", "balance"])).unwrap();
        assert_eq!(bal.detail, "long");
        assert_eq!(bal.lines, 2..=2);
        assert_eq!(
            ACCOUNT.get(bal.range.clone()),
            Some("private long balance;")
        );
        assert_eq!(ACCOUNT.get(bal.name_range.clone()), Some("balance"));
        let ctor = o.find(&p(&["Account", "Account(String)"])).unwrap();
        assert_eq!(
            (ctor.kind, ctor.lines.clone()),
            (SymbolKind::Constructor, 4..=6)
        );
        assert_eq!(ctor.detail, "(String id)");
        let dep = o.find(&p(&["Account", "deposit(long)"])).unwrap();
        assert_eq!(dep.lines, 8..=11);
        assert_eq!(dep.detail, "(long amount) : void");
        assert!(
            ACCOUNT
                .get(dep.range.clone())
                .is_some_and(|t| t.starts_with("public void deposit") && t.ends_with('}'))
        );
        assert_eq!(
            o.find(&p(&["Account", "withdraw(long)"])).unwrap().lines,
            13..=17
        );
        assert_eq!(
            o.find(&p(&["Account", "getBalance()"])).unwrap().lines,
            19..=21
        );
        assert_eq!(o.find(&p(&["Account", "getId()"])).unwrap().lines, 23..=25);
        assert_eq!(acc.lines, 0..=26);
        check_invariants(ACCOUNT, &o.symbols);
    }

    #[test]
    fn account_type_view_and_uses() {
        let o = outline(ACCOUNT, 0);
        let uses = referenced_types(ACCOUNT, &o, &p(&["Account"]));
        assert_eq!(uses, ["IllegalArgumentException", "String"]);
        let v = type_view(&o, &p(&["Account"]), uses).unwrap();
        assert_eq!(v.fields.len(), 2);
        assert_eq!(v.methods.len(), 5);
        let (path, s) = o.at(ACCOUNT.find("balance +=").unwrap()).unwrap();
        assert_eq!(
            (path, s.name.as_str()),
            (p(&["Account", "deposit(long)"]), "deposit")
        );
    }

    const RICH: &str = "package p;\n\
/** doc */\n\
@Deprecated\n\
public class Outer<T extends Number> {\n\
    static int COUNT = 1, other;\n\
    private Map<String, List<T>> map;\n\
    @Override public static <U> List<U> of(U a, Map<String, U> b, int... rest) { return Collections.emptyList(); }\n\
    void over(int a) {}\n\
    void over(long a) {}\n\
    static class Nested { Helper h; }\n\
    interface Shape { int SIDES = 4; double area(); }\n\
    enum Color { RED, GREEN; int code; Color() {} }\n\
    record Pt(int x, String y) { Pt { } int sum() { return x; } }\n\
}\n";

    #[test]
    fn rich_constructs() {
        let o = outline(RICH, 0);
        check_invariants(RICH, &o.symbols);
        let outer = o.find(&p(&["Outer"])).unwrap();
        assert!(
            RICH.get(outer.range.clone())
                .is_some_and(|t| t.starts_with("public class Outer"))
        );
        assert_eq!(outer.lines, 3..=13);
        let count = o.find(&p(&["Outer", "COUNT"])).unwrap();
        assert!(count.is_static);
        assert!(o.find(&p(&["Outer", "other"])).unwrap().is_static);
        assert_eq!(
            o.find(&p(&["Outer", "map"])).unwrap().detail,
            "Map<String, List<T>>"
        );
        let of = o
            .find(&p(&["Outer", "of(U, Map<String, U>, int...)"]))
            .unwrap();
        assert!(of.is_static);
        assert_eq!(of.detail, "(U a, Map<String, U> b, int... rest) : List<U>");
        assert!(
            RICH.get(of.range.clone())
                .is_some_and(|t| t.starts_with("public static"))
        );
        assert!(o.find(&p(&["Outer", "over(int)"])).is_some());
        assert!(o.find(&p(&["Outer", "over(long)"])).is_some());
        assert!(o.find(&p(&["Outer", "Nested"])).unwrap().is_static);
        assert_eq!(
            o.find(&p(&["Outer", "Nested", "h"])).unwrap().detail,
            "Helper"
        );
        let side = o.find(&p(&["Outer", "Shape", "SIDES"])).unwrap();
        assert_eq!(side.kind, SymbolKind::Constant);
        assert_eq!(
            o.find(&p(&["Outer", "Shape"])).unwrap().kind,
            SymbolKind::Interface
        );
        rich_enum_record(&o);
    }

    fn rich_enum_record(o: &Outline) {
        assert!(o.find(&p(&["Outer", "Shape", "area()"])).is_some());
        let red = o.find(&p(&["Outer", "Color", "RED"])).unwrap();
        assert_eq!(red.kind, SymbolKind::EnumMember);
        assert!(o.find(&p(&["Outer", "Color", "GREEN"])).is_some());
        assert!(o.find(&p(&["Outer", "Color", "code"])).is_some());
        assert!(o.find(&p(&["Outer", "Color", "Color()"])).is_some());
        let pt = o.find(&p(&["Outer", "Pt"])).unwrap();
        assert_eq!(pt.kind, SymbolKind::Record);
        assert_eq!(o.find(&p(&["Outer", "Pt", "y"])).unwrap().detail, "String");
        assert!(o.find(&p(&["Outer", "Pt", "sum()"])).is_some());
        assert!(o.find(&p(&["Outer", "Pt", "Pt()"])).is_some());
        let (path, _) = o.type_at(RICH.find("Helper h").unwrap()).unwrap();
        assert_eq!(path, p(&["Outer", "Nested"]));
    }

    #[test]
    fn referenced_types_rules() {
        let o = outline(RICH, 0);
        let u = referenced_types(RICH, &o, &p(&["Outer"]));
        // sorted, deduped, no primitives, no self, no type parameters (T, U)
        assert_eq!(
            u,
            ["Collections", "Helper", "List", "Map", "Number", "String"]
        );
        let u = referenced_types(RICH, &o, &p(&["Outer", "Nested"]));
        assert_eq!(u, ["Helper"]);
        assert_eq!(referenced_types(RICH, &o, &p(&["Nope"])).len(), 0);
    }

    #[test]
    fn broken_code_still_yields_symbols() {
        let src = "class A {\n  int x;\n  void f() {\n    foo(;\n  void g() { }\n";
        let o = outline(src, 0);
        check_invariants(src, &o.symbols);
        assert!(o.find(&p(&["A"])).is_some());
        assert!(o.find(&p(&["A", "x"])).is_some());
        assert_eq!(o.symbols.len(), 1);
        for s in [
            "",
            "class",
            "class A {",
            "}}}{{{",
            "void f(",
            "class A { int",
            "enum E { A,",
            "\u{1F600}class \u{e9} {",
        ] {
            let o = outline(s, 0);
            check_invariants(s, &o.symbols);
        }
    }

    #[test]
    fn crlf_lines_match_lf() {
        let crlf = ACCOUNT.replace('\n', "\r\n");
        let a = outline(ACCOUNT, 0);
        let b = outline(&crlf, 0);
        let lines = |o: &Outline| -> Vec<_> {
            o.symbols
                .iter()
                .flat_map(|s| s.children.iter())
                .map(|s| s.lines.clone())
                .collect()
        };
        assert_eq!(lines(&a), lines(&b));
        check_invariants(&crlf, &b.symbols);
    }

    #[test]
    fn unicode_ranges_on_boundaries() {
        let src = "class \u{e9}A {\n  String s = \"\u{1F600}\";\n  void \u{e8}f() {}\n}\n";
        let o = outline(src, 0);
        check_invariants(src, &o.symbols);
        let f = o.find(&p(&["\u{e9}A", "\u{e8}f()"])).unwrap();
        assert_eq!(src.get(f.name_range.clone()), Some("\u{e8}f"));
    }

    proptest! {
        #[test]
        fn never_panics(s in "\\PC{0,300}") {
            let o = outline(&s, 0);
            check_invariants(&s, &o.symbols);
            for sym in &o.symbols {
                let _ = referenced_types(&s, &o, std::slice::from_ref(&sym.key));
            }
        }

        #[test]
        fn never_panics_java_like(s in "[a-zA-Z{}();<>,@ \\n\\r\\t=\"/*]{0,300}") {
            let o = outline(&s, 0);
            check_invariants(&s, &o.symbols);
        }
    }
}
