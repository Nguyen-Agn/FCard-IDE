//! Pure builders for run/test commands (design 7.7) and Java main/test detection.

use crate::outline::{Outline, Symbol, SymbolKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    Maven,
    Plain,
    Gradle,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub program: String,
    pub args: Vec<String>,
}

fn cmd(program: &str, args: &[&str]) -> Command {
    Command {
        program: program.to_owned(),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
    }
}

/// Command to run `fqcn` (Maven) or the source file `rel_path` (Plain, root-relative).
pub fn run_command(kind: ProjectKind, fqcn: &str, rel_path: &str) -> Result<Command, String> {
    match kind {
        ProjectKind::Maven => Ok(cmd(
            "mvn",
            &[
                "-q",
                "compile",
                "exec:java",
                &format!("-Dexec.mainClass={fqcn}"),
            ],
        )),
        ProjectKind::Plain => Ok(cmd("java", &[rel_path])),
        ProjectKind::Gradle => Err(gradle_msg()),
    }
}

/// Command to run test `class#method` (Maven only).
pub fn test_command(kind: ProjectKind, class: &str, method: &str) -> Result<Command, String> {
    match kind {
        ProjectKind::Maven => Ok(cmd(
            "mvn",
            &[
                "-q",
                "test",
                &format!("-Dtest={class}#{method}"),
                "-Dsurefire.failIfNoSpecifiedTests=false",
            ],
        )),
        ProjectKind::Plain => Err("Running tests needs a Maven project (pom.xml)".to_owned()),
        ProjectKind::Gradle => Err(gradle_msg()),
    }
}

fn gradle_msg() -> String {
    "Gradle is not supported; use the terminal".to_owned()
}

/// Dotted name of the `package x.y;` declaration, if any (comments are not understood).
pub fn package_name(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|l| {
        l.strip_prefix("package")
            .is_some_and(|r| r.starts_with([' ', '\t']))
    })?;
    let name: String = line
        .strip_prefix("package")?
        .split(';')
        .next()?
        .split_whitespace()
        .collect();
    (!name.is_empty()).then_some(name)
}

fn is_main(text: &str, s: &Symbol) -> bool {
    let head = text
        .get(s.range.start..s.name_range.start)
        .unwrap_or_default();
    s.kind == SymbolKind::Method
        && s.is_static
        && s.name == "main"
        && (s.key == "main(String[])" || s.key == "main(String...)")
        && s.detail.ends_with(": void")
        && head.split_whitespace().any(|w| w == "public")
}

/// Fully-qualified name of the first top-level type with `public static void main(String[])`.
pub fn main_class(text: &str, outline: &Outline) -> Option<String> {
    let t = outline
        .symbols
        .iter()
        .find(|t| t.kind.is_type() && t.children.iter().any(|c| is_main(text, c)))?;
    Some(match package_name(text) {
        Some(p) => format!("{p}.{}", t.name),
        None => t.name.clone(),
    })
}

/// Fully-qualified name of a top-level type by name.
pub fn qualified(text: &str, name: &str) -> String {
    match package_name(text) {
        Some(p) => format!("{p}.{name}"),
        None => name.to_owned(),
    }
}

/// True if the method carries `@Test` (also `@ParameterizedTest`, `@RepeatedTest`, qualified).
pub fn is_test(text: &str, s: &Symbol) -> bool {
    if s.kind != SymbolKind::Method {
        return false;
    }
    let before = text.get(..s.range.start).unwrap_or_default();
    let tail = before.rsplit(['{', '}', ';']).next().unwrap_or_default();
    tail.split('@').skip(1).any(|a| {
        let name: String = a
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '$'))
            .collect();
        matches!(
            name.rsplit('.').next(),
            Some("Test" | "ParameterizedTest" | "RepeatedTest")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outline::java::outline;
    use proptest::prelude::*;

    #[test]
    fn commands() {
        let m = run_command(ProjectKind::Maven, "com.acme.App", "src/App.java").unwrap();
        assert_eq!(m.program, "mvn");
        assert_eq!(
            m.args,
            [
                "-q",
                "compile",
                "exec:java",
                "-Dexec.mainClass=com.acme.App"
            ]
        );
        let p = run_command(ProjectKind::Plain, "App", "App.java").unwrap();
        assert_eq!(
            (p.program.as_str(), p.args),
            ("java", vec!["App.java".to_owned()])
        );
        assert!(
            run_command(ProjectKind::Gradle, "A", "A.java")
                .unwrap_err()
                .contains("Gradle")
        );
        let t = test_command(ProjectKind::Maven, "AccountTest", "deposits").unwrap();
        assert_eq!(
            t.args,
            [
                "-q",
                "test",
                "-Dtest=AccountTest#deposits",
                "-Dsurefire.failIfNoSpecifiedTests=false"
            ]
        );
        assert!(test_command(ProjectKind::Plain, "A", "m").is_err());
        assert!(test_command(ProjectKind::Gradle, "A", "m").is_err());
    }

    #[test]
    fn main_detection() {
        let ok = |src: &str| main_class(src, &outline(src, 0));
        assert_eq!(
            ok(
                "package com.acme;\npublic class App {\n public static void main(String[] args) {}\n}"
            ),
            Some("com.acme.App".into())
        );
        assert_eq!(
            ok("class A { public static void main(final String... a) {} }"),
            Some("A".into())
        );
        assert_eq!(ok("class A { static void main(String[] a) {} }"), None);
        assert_eq!(ok("class A { public void main(String[] a) {} }"), None);
        assert_eq!(
            ok("class A { public static int main(String[] a) {} }"),
            None
        );
        assert_eq!(ok("class A { public static void main() {} }"), None);
    }

    #[test]
    fn test_detection() {
        let src = "class T {\n @Test\n void a() {}\n @org.junit.jupiter.api.Test void b() {}\n @TestFactory void c() {}\n void d() {}\n @ParameterizedTest(name=\"x\") @ValueSource(ints=1) void e(int i) {}\n}";
        let o = outline(src, 0);
        let got: Vec<bool> = o.symbols[0]
            .children
            .iter()
            .map(|m| is_test(src, m))
            .collect();
        assert_eq!(got, [true, true, false, false, true]);
    }

    #[test]
    fn package() {
        assert_eq!(
            package_name("// c\npackage a.b ;\nclass A{}"),
            Some("a.b".into())
        );
        assert_eq!(package_name("class A{}"), None);
        assert_eq!(package_name("packages x;"), None);
    }

    proptest! {
        #[test]
        fn never_panics(s in "\\PC{0,300}") {
            let o = outline(&s, 0);
            let _ = main_class(&s, &o);
            let _ = package_name(&s);
            for sym in &o.symbols { let _ = is_test(&s, sym); }
        }
    }
}
