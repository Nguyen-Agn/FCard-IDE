//! Binary `fcard`: wires core and extras together.

use std::{path::PathBuf, time::Instant};

use fcard_core::{Boot, Extra, Level};
use fcard_io::{dirs, log as flog, store};

/// The extras this build ships.
fn extras() -> Vec<Box<dyn Extra>> {
    let mut all: Vec<Box<dyn Extra>> = vec![
        Box::new(fcard_extra_tree::Tree),
        Box::new(fcard_extra_java::Java),
        Box::new(fcard_extra_focus::Focus),
        Box::new(fcard_extra_panel::Panel),
        Box::new(fcard_extra_graph::Graph),
        Box::new(fcard_extra_terminal::Terminal),
        Box::new(fcard_extra_run::Run),
        Box::new(fcard_extra_search::Search),
    ];
    all.extend(fcard_extra_lang::extras());
    all
}

fn main() {
    let start = Instant::now();
    if let Err(e) = flog::init() {
        // Logging is optional; keep going without a log file.
        log::warn!("cannot start file logging: {e}");
    }
    flog::install_panic_hook(env!("CARGO_PKG_VERSION"));
    let (settings, warnings) = store::read_settings();
    let (session, session_error) = store::read_session();
    let mut notices: Vec<(Level, String)> =
        warnings.into_iter().map(|w| (Level::Warn, w)).collect();
    notices.extend(session_error.map(|e| (Level::Error, e)));
    let crashes = flog::pending_crash_reports();
    if !crashes.is_empty() {
        notices.push((
            Level::Warn,
            format!(
                "FCard crashed last time. Unsaved changes are offered for restore; the report is {}",
                crashes.first().map_or_else(String::new, |p| p.display().to_string())
            ),
        ));
    }
    fcard_core::run(Boot {
        settings,
        session,
        notices,
        extras: extras(),
        open: std::env::args_os().nth(1).map(PathBuf::from),
        start,
        config_dir: dirs::config_dir(),
        persist: true,
    });
}
