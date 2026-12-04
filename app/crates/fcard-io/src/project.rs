//! Project facts read from the root directory (blocking; call on the background executor).

use std::path::Path;

pub use fcard_logic::run_cmd::ProjectKind as Kind;

/// `pom.xml` -> Maven, `build.gradle(.kts)` -> Gradle, else Plain (Maven wins over Gradle).
pub fn kind(root: &Path) -> Kind {
    let has = |n: &str| root.join(n).is_file();
    if has("pom.xml") {
        Kind::Maven
    } else if has("build.gradle") || has("build.gradle.kts") {
        Kind::Gradle
    } else {
        Kind::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(kind(d.path()), Kind::Plain);
        std::fs::write(d.path().join("build.gradle.kts"), "").unwrap();
        assert_eq!(kind(d.path()), Kind::Gradle);
        std::fs::write(d.path().join("pom.xml"), "").unwrap();
        assert_eq!(kind(d.path()), Kind::Maven);
    }
}
