#![expect(clippy::unwrap_used, reason = "test code")]

mod common;

use common::with_xdg;
use fcard_io::{backup, dirs, fs, store};
use fcard_logic::config::Session;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn dirs_follow_xdg() {
    with_xdg("dirs_follow_xdg", |root| {
        assert_eq!(dirs::config_dir(), root.join("config/fcard"));
        assert_eq!(dirs::state_dir(), root.join("state/fcard"));
        assert_eq!(dirs::cache_dir(), root.join("cache/fcard"));
    });
}

#[test]
fn settings_missing_gives_defaults() {
    with_xdg("settings_missing_gives_defaults", |_| {
        let (s, w) = store::read_settings();
        assert_eq!(s, fcard_logic::config::Settings::default());
        assert_eq!(w, Vec::<String>::new());
    });
}

#[test]
fn settings_broken_reports_position() {
    with_xdg("settings_broken_reports_position", |_| {
        std::fs::create_dir_all(dirs::config_dir()).unwrap();
        std::fs::write(dirs::config_dir().join("settings.toml"), "\na =\n").unwrap();
        let (s, w) = store::read_settings();
        assert_eq!(s, fcard_logic::config::Settings::default());
        assert!(w.first().unwrap().contains("line 2"), "{w:?}");
    });
}

#[test]
fn settings_json_is_migrated_once_and_kept() {
    with_xdg("settings_json_is_migrated_once_and_kept", |_| {
        let dir = dirs::config_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let old = "{\"editor\": {\"tab_size\": 2}} // mine";
        std::fs::write(dir.join("settings.json"), old).unwrap();
        let (s, w) = store::read_settings();
        assert_eq!((s.editor.tab_size, w.len()), (2, 1), "{w:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join("settings.json")).unwrap(),
            old
        );
        assert_eq!(store::read_settings(), (s, Vec::new()));
    });
}

#[test]
fn session_roundtrip_perms_and_broken_backup() {
    with_xdg("session_roundtrip_perms_and_broken_backup", |_| {
        let s = Session {
            tabs: vec!["/x".into()],
            zoom: 2.0,
            ..Session::default()
        };
        store::write_session(&s).unwrap();
        let f = dirs::state_dir().join("session.json");
        assert_eq!((mode(&f), mode(&dirs::state_dir())), (0o600, 0o700));
        assert_eq!(store::read_session(), (s, None));
        std::fs::write(&f, "{oops").unwrap();
        let (d, msg) = store::read_session();
        assert_eq!(d, Session::default());
        assert!(msg.unwrap().contains("line 1"));
        assert!(!f.exists());
        assert_eq!(
            std::fs::read_to_string(dirs::state_dir().join("session.json.bak")).unwrap(),
            "{oops"
        );
    });
}

#[test]
fn backup_roundtrip_and_perms() {
    with_xdg("backup_roundtrip_and_perms", |_| {
        assert!(backup::list().unwrap().is_empty());
        let (a, b) = (Path::new("/p/A.java"), Path::new("/p/B.java"));
        backup::write(a, "one\nline").unwrap();
        backup::write(a, "two\nlines").unwrap();
        backup::write(b, "b").unwrap();
        let dir = dirs::state_dir().join("backup");
        assert_eq!(mode(&dir), 0o700);
        for e in std::fs::read_dir(&dir).unwrap() {
            assert_eq!(mode(&e.unwrap().path()), 0o600);
        }
        let mut l = backup::list().unwrap();
        l.sort_by(|x, y| x.original.cmp(&y.original));
        assert_eq!(
            (l.len(), l[0].original.as_path(), l[0].text.as_str()),
            (2, a, "two\nlines")
        );
        backup::remove(a).unwrap();
        backup::remove(a).unwrap();
        assert_eq!(backup::list().unwrap().len(), 1);
    });
}

#[test]
fn trash_moves_file_into_xdg_data_home() {
    with_xdg("trash_moves_file_into_xdg_data_home", |root| {
        let f = root.join("victim.txt");
        std::fs::write(&f, "bye").unwrap();
        fs::move_to_trash(&f).unwrap();
        assert!(!f.exists());
        assert_eq!(
            std::fs::read_to_string(root.join("data/Trash/files/victim.txt")).unwrap(),
            "bye"
        );
    });
}
