//! Finding and launching jdtls (design 7.2, V13). Blocking I/O: call on the background executor.

use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
    process::Command,
};

use crate::{dirs, fs};

const VMARGS: &[&str] = &[
    "-Declipse.application=org.eclipse.jdt.ls.core.id1",
    "-Dosgi.bundles.defaultStartLevel=4",
    "-Declipse.product=org.eclipse.jdt.ls.core.product",
    "-Xms100m",
    "-Xmx1G",
    "-XX:+UseParallelGC",
    "-XX:GCTimeRatio=4",
    "-XX:AdaptiveSizePolicyWeight=90",
];

/// The command that runs jdtls for `root`, or a message saying what is missing.
/// `server` is the `java.jdtls.path` setting.
pub fn command(root: &Path, server: Option<&Path>) -> Result<Command, String> {
    let server = server
        .map(Path::to_path_buf)
        .or_else(|| std::env::var_os("FCARD_JDTLS").map(PathBuf::from))
        .or_else(vscode_server)
        .or_else(|| Some(PathBuf::from("/usr/share/java/jdtls")).filter(|p| p.is_dir()))
        .ok_or("jdtls not found: install the VS Code Java extension or set FCARD_JDTLS")?;
    let launcher = first_entry(&server.join("plugins"), |n| {
        n.starts_with("org.eclipse.equinox.launcher_")
            && Path::new(n)
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("jar"))
    })
    .ok_or_else(|| format!("no launcher jar in {}", server.display()))?;
    let cache = dirs::cache_dir().join("jdtls");
    let config = cache.join("config");
    let data = cache.join(format!("{:016x}", hash(root)));
    let ini = std::fs::read(server.join("config_linux/config.ini"))
        .map_err(|e| format!("cannot read jdtls config: {e}"))?;
    fs::create_private_dir(&config)
        .and_then(|()| fs::create_private_dir(&data))
        .and_then(|()| fs::write_private(&config.join("config.ini"), &ini))
        .map_err(|e| format!("cannot prepare {}: {e}", cache.display()))?;
    let mut cmd = Command::new(java(&server));
    cmd.args(VMARGS)
        .arg("-jar")
        .arg(launcher)
        .arg("-configuration")
        .arg(config)
        .arg("-data")
        .arg(data)
        .current_dir(root);
    Ok(cmd)
}

fn hash(root: &Path) -> u64 {
    let mut h = DefaultHasher::new();
    root.hash(&mut h);
    h.finish()
}

/// `JAVA_HOME`, else the JRE shipped next to the server (VS Code extension), else `java` on PATH.
fn java(server: &Path) -> PathBuf {
    let home = std::env::var_os("JAVA_HOME").map(|h| PathBuf::from(h).join("bin/java"));
    let bundled = server
        .parent()
        .and_then(|ext| first_entry(&ext.join("jre"), |_| true))
        .map(|jre| jre.join("bin/java"));
    home.into_iter()
        .chain(bundled)
        .find(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from("java"))
}

/// Newest `~/.vscode/extensions/redhat.java-<version>-*/server`.
fn vscode_server() -> Option<PathBuf> {
    let ext = PathBuf::from(std::env::var_os("HOME")?).join(".vscode/extensions");
    std::fs::read_dir(ext)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let version = version(name.strip_prefix("redhat.java-")?);
            Some((version, e.path().join("server")))
        })
        .filter(|(_, p)| p.is_dir())
        .max()
        .map(|(_, p)| p)
}

/// "1.58.0-linux-x64" → [1, 58, 0], so 1.58 sorts after 1.9.
fn version(s: &str) -> Vec<u32> {
    s.split(['.', '-']).map_while(|p| p.parse().ok()).collect()
}

fn first_entry(dir: &Path, pick: impl Fn(&str) -> bool) -> Option<PathBuf> {
    let mut names: Vec<OsString> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .filter(|n| n.to_str().is_some_and(&pick))
        .collect();
    names.sort();
    names.pop().map(|n| dir.join(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_sort_numerically() {
        assert!(version("1.58.0-linux-x64") > version("1.9.2-linux-x64"));
        assert_eq!(version("1.58.0-linux-x64"), vec![1, 58, 0]);
    }

    #[test]
    fn missing_server_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let err = command(dir.path(), Some(&dir.path().join("nope"))).unwrap_err();
        assert!(err.contains("launcher"), "{err}");
    }
}
