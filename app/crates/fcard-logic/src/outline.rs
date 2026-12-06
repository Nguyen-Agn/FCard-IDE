//! Language-neutral symbol outline: types, lookup helpers and the class-panel view.

use std::ops::{Range, RangeInclusive};

pub mod code;
pub mod java;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SymbolKind {
    Package,
    Class,
    Interface,
    Enum,
    Record,
    Method,
    Constructor,
    Field,
    Constant,
    EnumMember,
    Other,
}

impl SymbolKind {
    pub fn is_type(self) -> bool {
        matches!(
            self,
            Self::Class | Self::Interface | Self::Enum | Self::Record
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub kind: SymbolKind,
    /// Field type, or `(long amount) : void` style for methods.
    pub detail: String,
    /// Unique among siblings: methods include parameter types, e.g. `deposit(long)`.
    pub key: String,
    pub is_static: bool,
    /// Whole declaration in bytes, without leading javadoc/annotations.
    pub range: Range<usize>,
    pub name_range: Range<usize>,
    /// 0-based first..=last line of `range`.
    pub lines: RangeInclusive<u32>,
    pub children: Vec<Symbol>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outline {
    pub symbols: Vec<Symbol>,
    /// Document version this outline was parsed from.
    pub version: u64,
    /// The parse hit syntax errors (half-typed code): symbol ranges may swallow their neighbours.
    pub has_errors: bool,
}

pub type SymbolPath = Vec<String>;

impl Outline {
    pub fn find(&self, path: &[String]) -> Option<&Symbol> {
        let (first, rest) = path.split_first()?;
        let mut cur = self.symbols.iter().find(|s| &s.key == first)?;
        for key in rest {
            cur = cur.children.iter().find(|s| &s.key == key)?;
        }
        Some(cur)
    }

    /// Innermost symbol whose `range` contains `byte`, with its path.
    pub fn at(&self, byte: usize) -> Option<(SymbolPath, &Symbol)> {
        self.chain_at(byte).pop()
    }

    /// Innermost type (Class/Interface/Enum/Record) containing `byte`.
    pub fn type_at(&self, byte: usize) -> Option<(SymbolPath, &Symbol)> {
        let chain = self.chain_at(byte);
        chain.into_iter().rev().find(|(_, s)| s.kind.is_type())
    }

    /// Outermost-to-innermost symbols containing `byte`.
    fn chain_at(&self, byte: usize) -> Vec<(SymbolPath, &Symbol)> {
        let mut out = Vec::new();
        let mut path = Vec::new();
        let mut level = &self.symbols;
        while let Some(s) = level.iter().find(|s| s.range.contains(&byte)) {
            path.push(s.key.clone());
            out.push((path.clone(), s));
            level = &s.children;
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub key: String,
    pub kind: SymbolKind,
    pub detail: String,
    pub is_static: bool,
    pub path: SymbolPath,
    pub lines: RangeInclusive<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeView {
    pub name: String,
    pub path: SymbolPath,
    pub fields: Vec<Member>,
    pub methods: Vec<Member>,
    /// Simple type names referenced, deduped, sorted.
    pub uses: Vec<String>,
}

/// Build a `TypeView` for the type at `path`. Members in source order; constructors count as methods.
pub fn type_view(outline: &Outline, path: &[String], uses: Vec<String>) -> Option<TypeView> {
    let sym = outline.find(path)?;
    if !sym.kind.is_type() {
        return None;
    }
    let mut view = TypeView {
        name: sym.name.clone(),
        path: path.to_vec(),
        fields: Vec::new(),
        methods: Vec::new(),
        uses,
    };
    for c in &sym.children {
        let mut p = path.to_vec();
        p.push(c.key.clone());
        let m = Member {
            name: c.name.clone(),
            key: c.key.clone(),
            kind: c.kind,
            detail: c.detail.clone(),
            is_static: c.is_static,
            path: p,
            lines: c.lines.clone(),
        };
        match c.kind {
            SymbolKind::Field | SymbolKind::Constant | SymbolKind::EnumMember => {
                view.fields.push(m);
            }
            SymbolKind::Method | SymbolKind::Constructor => view.methods.push(m),
            _ => {}
        }
    }
    Some(view)
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// Whole-identifier, name-only match (local variables shadowing a field still count).
pub fn uses_identifier(code: &str, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    code.match_indices(name).any(|(i, m)| {
        let before = code.get(..i).and_then(|s| s.chars().next_back());
        let after = code.get(i + m.len()..).and_then(|s| s.chars().next());
        !before.is_some_and(is_ident_char) && !after.is_some_and(is_ident_char)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sym(
        name: &str,
        key: &str,
        kind: SymbolKind,
        range: Range<usize>,
        ch: Vec<Symbol>,
    ) -> Symbol {
        Symbol {
            name: name.into(),
            kind,
            detail: String::new(),
            key: key.into(),
            is_static: false,
            lines: 0..=0,
            name_range: 0..0,
            range,
            children: ch,
        }
    }

    fn sample() -> Outline {
        let add_l = sym("add", "add(long)", SymbolKind::Method, 10..20, vec![]);
        let add_i = sym("add", "add(int)", SymbolKind::Method, 20..30, vec![]);
        let bal = sym("balance", "balance", SymbolKind::Field, 5..9, vec![]);
        let inner = sym("Inner", "Inner", SymbolKind::Class, 40..60, vec![]);
        let acc = sym(
            "Account",
            "Account",
            SymbolKind::Class,
            0..100,
            vec![bal, add_l, add_i, inner],
        );
        Outline {
            symbols: vec![acc],
            version: 3,
            has_errors: false,
        }
    }

    fn p(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn find_at_type_at() {
        let o = sample();
        assert_eq!(
            o.find(&p(&["Account", "add(int)"])).map(|s| s.range.start),
            Some(20)
        );
        assert!(o.find(&p(&["Account", "add"])).is_none());
        assert!(o.find(&[]).is_none());
        let (path, s) = o.at(12).unwrap();
        assert_eq!(
            (path, s.name.as_str()),
            (p(&["Account", "add(long)"]), "add")
        );
        let (path, s) = o.type_at(12).unwrap();
        assert_eq!((path, s.name.as_str()), (p(&["Account"]), "Account"));
        assert_eq!(o.type_at(45).unwrap().0, p(&["Account", "Inner"]));
        assert!(o.at(100).is_none());
    }

    #[test]
    fn type_view_splits_members_in_order() {
        let mut o = sample();
        if let Some(a) = o.symbols.first_mut() {
            a.children.insert(
                1,
                sym(
                    "Account",
                    "Account(String)",
                    SymbolKind::Constructor,
                    6..9,
                    vec![],
                ),
            );
        }
        let v = type_view(&o, &p(&["Account"]), vec!["Foo".into()]).unwrap();
        let f: Vec<_> = v.fields.iter().map(|m| m.key.as_str()).collect();
        let m: Vec<_> = v.methods.iter().map(|m| m.key.as_str()).collect();
        assert_eq!(f, ["balance"]);
        assert_eq!(m, ["Account(String)", "add(long)", "add(int)"]);
        assert_eq!(v.uses, ["Foo"]);
        assert_eq!(
            v.methods.first().map(|m| m.path.clone()),
            Some(p(&["Account", "Account(String)"]))
        );
        assert!(type_view(&o, &p(&["Account", "balance"]), vec![]).is_none());
        assert!(type_view(&o, &p(&["Nope"]), vec![]).is_none());
    }

    #[test]
    fn uses_identifier_cases() {
        assert!(uses_identifier("this.balance += x;", "balance"));
        assert!(!uses_identifier("balanceX = paid;", "balance"));
        assert!(!uses_identifier("paid = 1;", "id"));
        assert!(uses_identifier("a = $id;", "$id"));
        assert!(!uses_identifier("a = $id;", "id"));
        assert!(uses_identifier("balance", "balance"));
        assert!(uses_identifier("xbalance balance", "balance"));
        assert!(!uses_identifier("x", ""));
        assert!(uses_identifier("h\u{e9}llo id", "id"));
    }
}
