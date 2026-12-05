//! Project graph (design 7.5, Obsidian-like): files, folders, Java types and their members as
//! nodes; links, type references and parent/child as edges. Layout lives in `force`.

use std::collections::{BTreeSet, HashMap, VecDeque};

use serde::{Deserialize, Serialize};

use crate::outline::SymbolKind;
use crate::outline::{
    Outline,
    code::{self, Lang},
};

/// The `graph` section of settings.toml.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GraphSettings {
    /// Hops shown around the active symbol in the local graph (2 reaches its siblings).
    pub depth: usize,
    /// Fields and methods as nodes under their types.
    pub members: bool,
    /// Folders as nodes, linking files to where they sit in the tree.
    pub folders: bool,
    /// Extensions of plain-text files shown as nodes (besides `.java` and `.md`), without dot.
    pub text: Vec<String>,
}

impl Default for GraphSettings {
    fn default() -> Self {
        Self {
            depth: 2,
            members: true,
            folders: true,
            // Prose only: config and data files (toml, json, csv...) are noise; add them here.
            text: ["txt", "rst", "adoc", "org"].map(str::to_owned).into(),
        }
    }
}

/// `data` without the nodes that `settings` turns off (edges and degrees follow).
pub fn apply(data: &GraphData, settings: &GraphSettings) -> GraphData {
    retain(data, |_, n| match n.kind {
        NodeKind::Field | NodeKind::Method => settings.members,
        NodeKind::Folder => settings.folders,
        _ => true,
    })
}

/// The nodes `keep` accepts (by index and node), in order, with the edges between them.
pub fn retain(data: &GraphData, keep: impl Fn(usize, &GraphNode) -> bool) -> GraphData {
    let mut new_idx = HashMap::new();
    let mut nodes: Nodes = Vec::new();
    for (i, n) in data.nodes.iter().enumerate().filter(|(i, n)| keep(*i, n)) {
        new_idx.insert(i, nodes.len());
        nodes.push((n.path.clone(), n.label.clone(), n.kind));
    }
    let remap = |&(a, b): &(usize, usize)| Some((*new_idx.get(&a)?, *new_idx.get(&b)?));
    let edges = data.edges.iter().filter_map(remap).collect();
    let arrows = data.arrows.iter().filter_map(remap).collect();
    with_degrees(nodes, edges, arrows)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NodeKind {
    Class,
    Interface,
    Enum,
    Record,
    Markdown,
    Text,
    /// A directory (from the files' paths); `""` is the project root.
    Folder,
    /// A field, constant or enum constant of a type.
    Field,
    /// A method or constructor of a type.
    Method,
    #[default]
    Other,
}

/// What one file contributes, gathered by the caller (I/O side).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileFacts {
    /// Path relative to the project root, '/' separated.
    pub path: String,
    pub kind: NodeKind,
    /// Java: top-level type names declared in the file.
    pub declared: Vec<String>,
    /// Java: simple type names referenced in the file.
    pub refs: Vec<String>,
    /// Markdown: targets from `markdown::links`.
    pub links: Vec<String>,
    /// Java: the file's types and their members (each a node under the file).
    pub types: Vec<TypeFacts>,
}

/// A type declared in a file, keyed like the outline (`SymbolPath` segments).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypeFacts {
    pub key: String,
    pub name: String,
    pub kind: NodeKind,
    pub members: Vec<MemberFacts>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MemberFacts {
    /// Unique among siblings, e.g. `deposit(long)`.
    pub key: String,
    pub name: String,
    /// `Field` or `Method`.
    pub kind: NodeKind,
}

/// Node path of a symbol inside a file: `file#Type/member(key)` (what `node_of` looks up).
pub fn symbol_path(file: &str, symbol: &[String]) -> String {
    format!("{file}#{}", symbol.join("/"))
}

/// The node for `symbol` in `file`: the innermost symbol that has a node, else the file.
pub fn node_of(data: &GraphData, file: &str, symbol: &[String]) -> Option<usize> {
    let find = |p: &str| data.nodes.iter().position(|n| n.path == p);
    (1..=symbol.len())
        .rev()
        .filter_map(|n| symbol.get(..n))
        .find_map(|s| find(&symbol_path(file, s)))
        .or_else(|| find(file))
}

#[derive(Clone, Debug, PartialEq)]
pub struct GraphNode {
    pub path: String,
    /// File stem, e.g. "Account".
    pub label: String,
    pub kind: NodeKind,
    pub degree: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphData {
    pub nodes: Vec<GraphNode>,
    /// Undirected, a < b, no duplicates, no self loops.
    pub edges: Vec<(usize, usize)>,
    /// `(from, to)` of each use or link edge: `from` references `to` (containment has none).
    pub arrows: Vec<(usize, usize)>,
}

fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((s, _)) if !s.is_empty() => s,
        _ => name,
    }
}

/// Last segment of a folder path; `/` for the root.
fn folder_label(path: &str) -> &str {
    match path.rsplit('/').next() {
        Some(name) if !name.is_empty() => name,
        _ => "/",
    }
}

/// Parent folder of a path (`""` = root, which has none).
fn parent(path: &str) -> Option<&str> {
    if path.is_empty() {
        return None;
    }
    Some(path.rsplit_once('/').map_or("", |(d, _)| d))
}

/// One node per folder holding a file, ancestors and the root included, after the files; each
/// file and folder is linked to its parent, so the graph also shows where things sit in the tree.
/// `base` is the index of the first folder node.
fn add_folders(
    files: &[FileFacts],
    base: usize,
    add: &mut impl FnMut(usize, usize),
) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let mut child = i;
        let mut up = parent(&f.path);
        while let Some(dir) = up {
            if let Some(&d) = index.get(dir) {
                add(child, d);
                break;
            }
            let d = base + folders.len();
            index.insert(dir, d);
            folders.push(dir.to_owned());
            add(child, d);
            (child, up) = (d, parent(dir));
        }
    }
    folders
}

/// `dir/target` with "." and ".." folded; None when it climbs above the root.
fn normalize(dir: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// `(path, label, kind)` per node.
type Nodes = Vec<(String, String, NodeKind)>;

fn with_degrees(
    nodes: Nodes,
    edges: Vec<(usize, usize)>,
    arrows: Vec<(usize, usize)>,
) -> GraphData {
    let mut deg = vec![0usize; nodes.len()];
    for &(a, b) in &edges {
        for i in [a, b] {
            if let Some(d) = deg.get_mut(i) {
                *d += 1;
            }
        }
    }
    let nodes = nodes
        .into_iter()
        .zip(deg)
        .map(|((path, label, kind), degree)| GraphNode {
            path,
            label,
            kind,
            degree,
        })
        .collect();
    GraphData {
        nodes,
        edges,
        arrows,
    }
}

/// One node per file (same order). Edges: Java refs to names declared by another file, and
/// markdown links resolved by relative path or by file stem (case-insensitive, first wins).
pub fn build(files: &[FileFacts]) -> GraphData {
    let mut nodes: Nodes = files
        .iter()
        .map(|f| (f.path.clone(), stem(&f.path).to_owned(), f.kind))
        .collect();
    let mut edges = BTreeSet::new();
    let mut add = |a: usize, b: usize| {
        if a != b {
            edges.insert((a.min(b), a.max(b)));
        }
    };
    let by_type = add_types(files, &mut nodes, &mut add);
    let mut arrows = BTreeSet::new();
    let mut by_path: HashMap<&str, usize> = HashMap::new();
    let mut by_stem: HashMap<String, usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        by_path.entry(f.path.as_str()).or_insert(i);
        by_stem.entry(stem(&f.path).to_lowercase()).or_insert(i);
    }
    for (i, f) in files.iter().enumerate() {
        for r in &f.refs {
            if let Some(&j) = by_type.get(r.as_str()).filter(|&&j| j != i) {
                add(i, j);
                arrows.insert((i, j));
            }
        }
        let dir = f.path.rsplit_once('/').map_or("", |(d, _)| d);
        for t in &f.links {
            let mut tries = vec![normalize(dir, t)];
            if !t.rsplit('/').next().unwrap_or("").contains('.') {
                tries.push(normalize(dir, &format!("{t}.md")));
            }
            let by_p = tries
                .into_iter()
                .flatten()
                .find_map(|p| by_path.get(p.as_str()).copied());
            let last = t.rsplit('/').next().unwrap_or(t);
            let key = last.strip_suffix(".md").unwrap_or(last).to_lowercase();
            if let Some(j) = by_p
                .or_else(|| by_stem.get(&key).copied())
                .filter(|&j| j != i)
            {
                add(i, j);
                arrows.insert((i, j));
            }
        }
    }
    let folders = add_folders(files, nodes.len(), &mut add);
    nodes.extend(
        folders
            .into_iter()
            .map(|p| (folder_label(&p).to_owned(), p))
            .map(|(label, p)| (p, label, NodeKind::Folder)),
    );
    with_degrees(
        nodes,
        edges.into_iter().collect(),
        arrows.into_iter().collect(),
    )
}

/// `run()` for methods, `name` for fields.
fn member_label(m: &MemberFacts) -> String {
    if m.kind == NodeKind::Method {
        format!("{}()", m.name)
    } else {
        m.name.clone()
    }
}

/// Type and member nodes under their files; returns the node of each type name (a reference
/// links to the type) and, for files without type nodes, of each declared name (to the file).
fn add_types<'a>(
    files: &'a [FileFacts],
    nodes: &mut Nodes,
    add: &mut impl FnMut(usize, usize),
) -> HashMap<&'a str, usize> {
    let mut by_type = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        for d in &f.declared {
            by_type.entry(d.as_str()).or_insert(i);
        }
        // `User.java` holding only `class User` is one node: the type takes the file's dot.
        let merge = matches!(f.types.as_slice(), [t] if t.name == stem(&f.path));
        for t in &f.types {
            let ti = if merge {
                nodes.get_mut(i).into_iter().for_each(|n| n.2 = t.kind);
                i
            } else {
                nodes.push((
                    symbol_path(&f.path, std::slice::from_ref(&t.key)),
                    t.name.clone(),
                    t.kind,
                ));
                add(i, nodes.len() - 1);
                nodes.len() - 1
            };
            by_type.insert(t.name.as_str(), ti);
            for m in &t.members {
                let label = member_label(m);
                let path = symbol_path(&f.path, &[t.key.clone(), m.key.clone()]);
                add(ti, nodes.len());
                nodes.push((path, label, m.kind));
            }
        }
    }
    by_type
}

/// Whether edge `a`-`b` is "x holds y" (folder → file → type → member) rather than a use or a
/// link: one node's path is the other's followed by `/` or `#`.
pub fn is_containment(data: &GraphData, a: usize, b: usize) -> bool {
    let (Some(x), Some(y)) = (data.nodes.get(a), data.nodes.get(b)) else {
        return false;
    };
    let under = |inner: &str, outer: &str| {
        outer.is_empty()
            || inner
                .strip_prefix(outer)
                .is_some_and(|r| r.starts_with('/') || r.starts_with('#'))
    };
    under(&x.path, &y.path) || under(&y.path, &x.path)
}

/// The subgraph within `depth` hops of `center`, `center` at index 0; degrees recomputed.
pub fn local(data: &GraphData, center: usize, depth: usize) -> GraphData {
    if center >= data.nodes.len() {
        return GraphData::default();
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); data.nodes.len()];
    for &(a, b) in &data.edges {
        if let Some(l) = adj.get_mut(a) {
            l.push(b);
        }
        if let Some(l) = adj.get_mut(b) {
            l.push(a);
        }
    }
    let mut new_idx: HashMap<usize, usize> = HashMap::from([(center, 0)]);
    let mut order = vec![center];
    let mut queue = VecDeque::from([(center, 0usize)]);
    while let Some((n, d)) = queue.pop_front() {
        if d >= depth {
            continue;
        }
        for &m in adj.get(n).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(e) = new_idx.entry(m) {
                e.insert(order.len());
                order.push(m);
                queue.push_back((m, d + 1));
            }
        }
    }
    let nodes = order
        .iter()
        .filter_map(|&i| data.nodes.get(i))
        .map(|n| (n.path.clone(), n.label.clone(), n.kind))
        .collect();
    let remap = |&(a, b): &(usize, usize)| Some((*new_idx.get(&a)?, *new_idx.get(&b)?));
    let edges = data
        .edges
        .iter()
        .filter_map(remap)
        .map(|(x, y)| (x.min(y), x.max(y)))
        .collect();
    let arrows = data.arrows.iter().filter_map(remap).collect();
    with_degrees(nodes, edges, arrows)
}

/// Java types of a file with their fields and methods, from the outline (nested types and
/// their members are left out).
pub fn java_types(text: &str) -> Vec<TypeFacts> {
    types_of(&crate::outline::java::outline(text, 0))
}

/// Go/Rust file facts, like `java_facts` plus `java_types`. `impl` blocks and methods written
/// outside their type get no node of their own.
pub fn code_facts(lang: Lang, text: &str) -> (Vec<TypeFacts>, Vec<String>, Vec<String>) {
    let outline = code::outline(lang, text, 0);
    let mut types = types_of(&outline);
    types.retain(|t| !t.key.starts_with("impl "));
    let declared: Vec<String> = types.iter().map(|t| t.name.clone()).collect();
    let mut refs: Vec<String> = outline
        .symbols
        .iter()
        .filter_map(|s| code::view(lang, text, &outline, std::slice::from_ref(&s.key)))
        .flat_map(|v| v.uses)
        .chain(
            code::view(lang, text, &outline, &[])
                .into_iter()
                .flat_map(|v| v.uses),
        )
        .filter(|r| !declared.contains(r))
        .collect();
    refs.sort();
    refs.dedup();
    (types, declared, refs)
}

fn types_of(outline: &Outline) -> Vec<TypeFacts> {
    let kind = |k: SymbolKind| match k {
        SymbolKind::Class => Some(NodeKind::Class),
        SymbolKind::Interface => Some(NodeKind::Interface),
        SymbolKind::Enum => Some(NodeKind::Enum),
        SymbolKind::Record => Some(NodeKind::Record),
        SymbolKind::Method | SymbolKind::Constructor => Some(NodeKind::Method),
        SymbolKind::Field | SymbolKind::Constant | SymbolKind::EnumMember => Some(NodeKind::Field),
        SymbolKind::Package | SymbolKind::Other => None,
    };
    outline
        .symbols
        .iter()
        .filter(|s| s.kind.is_type())
        .filter_map(|t| {
            let members = t.children.iter().filter_map(|m| {
                let k = kind(m.kind).filter(|k| matches!(k, NodeKind::Field | NodeKind::Method))?;
                Some(MemberFacts {
                    key: m.key.clone(),
                    name: m.name.clone(),
                    kind: k,
                })
            });
            Some(TypeFacts {
                key: t.key.clone(),
                name: t.name.clone(),
                kind: kind(t.kind)?,
                members: members.collect(),
            })
        })
        .collect()
}

/// Java file facts: kind of the first top-level type, declared top-level type names, and
/// referenced simple type names (sorted, deduplicated, minus the declared ones).
pub fn java_facts(text: &str) -> (NodeKind, Vec<String>, Vec<String>) {
    let Some(tree) = crate::outline::java::parse(text) else {
        return (NodeKind::Other, Vec::new(), Vec::new());
    };
    let src = text.as_bytes();
    let (mut kind, mut declared) = (None, Vec::new());
    let root = tree.root_node();
    let mut c = root.walk();
    for n in root.children(&mut c) {
        let k = match n.kind() {
            "class_declaration" => NodeKind::Class,
            "interface_declaration" | "annotation_type_declaration" => NodeKind::Interface,
            "enum_declaration" => NodeKind::Enum,
            "record_declaration" => NodeKind::Record,
            _ => continue,
        };
        kind.get_or_insert(k);
        let name = n
            .child_by_field_name("name")
            .and_then(|x| x.utf8_text(src).ok());
        declared.extend(name.map(str::to_owned));
    }
    let mut refs = BTreeSet::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        if n.kind() == "type_identifier" {
            refs.extend(n.utf8_text(src).ok().map(str::to_owned));
        }
        let mut c = n.walk();
        stack.extend(n.children(&mut c));
    }
    let refs = refs.into_iter().filter(|r| !declared.contains(r)).collect();
    (kind.unwrap_or(NodeKind::Other), declared, refs)
}

#[cfg(test)]
mod graph_tests {
    use super::*;

    fn md(path: &str, links: &[&str]) -> FileFacts {
        FileFacts {
            path: path.into(),
            kind: NodeKind::Markdown,
            links: links.iter().map(|s| (*s).into()).collect(),
            ..FileFacts::default()
        }
    }

    fn java(path: &str, declared: &[&str], refs: &[&str]) -> FileFacts {
        FileFacts {
            path: path.into(),
            kind: NodeKind::Class,
            declared: declared.iter().map(|s| (*s).into()).collect(),
            refs: refs.iter().map(|s| (*s).into()).collect(),
            ..FileFacts::default()
        }
    }

    fn sample() -> GraphData {
        build(&[
            java("src/A.java", &["A"], &["B", "A", "String"]),
            java("src/B.java", &["B"], &[]),
            md(
                "notes/x.md",
                &["[nope", "a", "../docs/y.md", "./z", "nothing"],
            ),
            md("docs/y.md", &["X"]),
            md("notes/z.md", &[]),
            md("notes/a.md", &[]),
        ])
    }

    #[test]
    fn build_resolves() {
        let g = sample();
        // Six files, then folders src, the root, notes, docs.
        assert_eq!(g.nodes.len(), 10);
        let folders: Vec<_> = g.nodes.iter().skip(6).map(|n| n.label.as_str()).collect();
        assert_eq!(folders, ["src", "/", "notes", "docs"]);
        assert!(g.nodes.iter().skip(6).all(|n| n.kind == NodeKind::Folder));
        // A-B java ref; x-a by relative path + .md; x-y via ../; x-z via ./z.
        let links: Vec<_> = g.edges.iter().filter(|(a, b)| *a < 6 && *b < 6).collect();
        assert_eq!(links, [&(0, 1), &(2, 3), &(2, 4), &(2, 5)]);
        // Each file under its folder, each folder under its parent.
        for e in [(0, 6), (1, 6), (6, 7), (2, 8), (7, 8), (3, 9), (7, 9)] {
            assert!(g.edges.contains(&e), "{e:?}");
        }
        assert_eq!(g.nodes.get(2).map(|n| n.degree), Some(4));
        // A uses B, x links a, y, z, y links x; A's self reference has no arrow.
        assert_eq!(g.arrows, [(0, 1), (2, 3), (2, 4), (2, 5), (3, 2)]);
        let l = local(&g, 1, 1);
        let ix = |p: &str| l.nodes.iter().position(|n| n.path == p);
        assert_eq!(l.arrows, [(ix("src/A.java").unwrap_or(9), 0)]);
    }

    #[test]
    fn local_depths() {
        let g = sample();
        let l1 = local(&g, 1, 1);
        let paths: Vec<_> = l1.nodes.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(paths, ["src/B.java", "src/A.java", "src"]);
        let mut e = l1.edges.clone();
        e.sort_unstable();
        assert_eq!(e, [(0, 1), (0, 2), (1, 2)]);
        assert_eq!(local(&g, 3, 1).nodes.len(), 3);
        let l2 = local(&g, 3, 2);
        assert_eq!(l2.nodes.len(), 7);
        assert_eq!(l2.nodes.first().map(|n| n.degree), Some(2));
        assert_eq!(local(&g, 99, 1), GraphData::default());
    }

    #[test]
    fn types_and_members_hang_under_their_file() {
        let a = "class A { B b; void run() {} }";
        let files = vec![
            FileFacts {
                path: "A.java".into(),
                kind: NodeKind::Other,
                refs: vec!["B".into()],
                types: java_types(a),
                ..FileFacts::default()
            },
            FileFacts {
                path: "B.java".into(),
                types: java_types("class B {}"),
                ..FileFacts::default()
            },
        ];
        let g = build(&files);
        let label = |i: usize| g.nodes.get(i).map(|n| n.label.as_str());
        let at = |p: &str| g.nodes.iter().position(|n| n.path == p);
        // One type named like its file: the file node is the type.
        let (ta, tb) = (Some(0), Some(1));
        assert_eq!(g.nodes.first().map(|n| n.kind), Some(NodeKind::Class));
        assert_eq!(at("A.java#A"), None);
        let run = node_of(&g, "A.java", &["A".into(), "run()".into()]);
        assert_eq!(run.and_then(label), Some("run()"));
        assert_eq!(node_of(&g, "A.java", &["A".into(), "nope".into()]), ta);
        assert_eq!(node_of(&g, "A.java", &[]), Some(0));
        // type - member, and the reference A -> B.
        for (x, y) in [(ta, run), (ta, tb)] {
            let (x, y) = (x.unwrap_or(99), y.unwrap_or(99));
            assert!(g.edges.contains(&(x.min(y), x.max(y))), "{x}-{y}");
        }
        let b = at("A.java#A/b");
        assert_eq!(
            b.and_then(|i| g.nodes.get(i)).map(|n| n.kind),
            Some(NodeKind::Field)
        );
    }

    #[test]
    fn settings_drop_folders_and_members() {
        // Two types: the file stays a node of its own above them.
        let g = build(&[FileFacts {
            path: "src/A.java".into(),
            types: java_types("class A { int x; } class C {}"),
            ..FileFacts::default()
        }]);
        let kinds = |g: &GraphData| g.nodes.iter().map(|n| n.kind).collect::<Vec<_>>();
        assert_eq!(apply(&g, &GraphSettings::default()), g);
        let off = GraphSettings {
            members: false,
            folders: false,
            ..GraphSettings::default()
        };
        let small = apply(&g, &off);
        assert_eq!(
            kinds(&small),
            [NodeKind::Other, NodeKind::Class, NodeKind::Class]
        );
        assert_eq!(small.edges, [(0, 1), (0, 2)]);
        assert_eq!(small.nodes.first().map(|n| n.degree), Some(2));
    }

    #[test]
    fn containment_edges_differ_from_uses() {
        let g = sample();
        let at = |p: &str| g.nodes.iter().position(|n| n.path == p).unwrap_or(99);
        assert!(is_containment(&g, at("src/A.java"), at("src")));
        assert!(is_containment(&g, at("src"), at("")));
        assert!(!is_containment(&g, at("src/A.java"), at("src/B.java")));
        assert!(!is_containment(&g, at("notes/x.md"), at("docs/y.md")));
    }

    #[test]
    fn java_facts_basic() {
        let (k, d, r) =
            java_facts("package p;\ninterface I { Foo f(Bar b); }\nclass C implements I {}");
        assert_eq!(k, NodeKind::Interface);
        assert_eq!(d, ["I", "C"]);
        assert_eq!(r, ["Bar", "Foo"]);
        assert_eq!(java_facts("").0, NodeKind::Other);
    }
}
