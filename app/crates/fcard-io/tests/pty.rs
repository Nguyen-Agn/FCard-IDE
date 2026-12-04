#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "test code"
)]

use std::{
    ffi::OsString,
    sync::mpsc,
    time::{Duration, Instant},
};

use fcard_io::pty::{Exited, Pty, PtyConfig, PtyEvent, group_alive};

fn sh(script: &str, lines: u16) -> (Pty, fcard_io::pty::Events) {
    Pty::spawn(PtyConfig {
        program: "sh".into(),
        args: vec![OsString::from("-c"), OsString::from(script)],
        cwd: std::env::temp_dir(),
        env: vec![],
        scrollback: 5000,
        cols: 80,
        lines,
    })
    .expect("spawn")
}

/// Wait for the child's exit, returning its code.
fn wait_exit(events: &fcard_io::pty::Events) -> Option<i32> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        let batch = futures_lite_block(events.next())?;
        for e in batch {
            if let PtyEvent::Exit(code) = e {
                return code;
            }
        }
    }
    panic!("no exit");
}

/// Poll an async fn without a runtime: it only awaits an async-channel receiver.
fn futures_lite_block<T>(f: impl std::future::Future<Output = T>) -> T {
    use std::{
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Wake, Waker},
        thread,
    };
    struct W(thread::Thread);
    impl Wake for W {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(W(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        thread::park_timeout(Duration::from_millis(50));
    }
}

fn screen_text(pty: &Pty) -> String {
    let snap = pty.snapshot();
    snap.rows
        .iter()
        .flat_map(|r| r.iter().map(|r| r.text.clone()))
        .collect::<Vec<_>>()
        .join("|")
}

/// Output is drained after the exit event, so wait for it to reach the grid.
fn wait_screen(pty: &Pty, needle: &str) {
    for _ in 0..100 {
        if screen_text(pty).contains(needle) {
            return;
        }
        pause(50);
    }
    panic!("{needle:?} never reached the screen: {}", screen_text(pty));
}

fn pause(ms: u64) {
    let (_k, r) = mpsc::channel::<()>();
    r.recv_timeout(Duration::from_millis(ms)).ok();
}

#[test]
fn echo_reaches_the_grid_and_exit_code_is_reported() {
    let (pty, events) = sh("echo hi; sleep 0.3; exit 3", 24);
    assert_eq!(wait_exit(&events), Some(3));
    wait_screen(&pty, "hi");
    assert_eq!(pty.exit_status(), Some(Exited(Some(3))));
}

#[test]
fn stop_kills_the_whole_group() {
    let (pty, _events) = sh("sleep 7101 & sleep 7101", 24);
    let pid = pty.pid();
    pause(300);
    assert!(group_alive(pid));
    pty.stop();
    for _ in 0..40 {
        if !group_alive(pid) {
            return;
        }
        pause(100);
    }
    panic!("group {pid} survived stop");
}

#[test]
fn dropping_hangs_up_the_group() {
    let (pty, _events) = sh("sleep 7102 & sleep 7102", 24);
    let pid = pty.pid();
    pause(300);
    drop(pty);
    for _ in 0..40 {
        if !group_alive(pid) {
            return;
        }
        pause(100);
    }
    panic!("group {pid} survived drop");
}

/// P8: a flood of output is parsed off the main thread and snapshots stay cheap.
#[test]
fn flood_keeps_snapshots_fast() {
    let (pty, events) = sh("seq 100000", 24);
    let started = Instant::now();
    let mut worst = Duration::ZERO;
    let mut frames = 0;
    while pty.exit_status().is_none() && started.elapsed() < Duration::from_secs(30) {
        let t = Instant::now();
        let _ = pty.snapshot();
        worst = worst.max(t.elapsed());
        frames += 1;
        pause(16);
    }
    wait_exit(&events);
    // The very last lines can be lost by the kernel when the child exits under heavy load; see pty.rs.
    assert!(screen_text(&pty).contains('9'));
    eprintln!(
        "seq 100000: {:?} total, {frames} snapshots, worst {worst:?}",
        started.elapsed()
    );
    assert!(
        worst < Duration::from_millis(250),
        "snapshot took {worst:?}"
    );
}

/// F6: when the host dies by `SIGKILL` the PTY master closes and the kernel hangs the group up.
#[test]
fn killed_host_leaves_no_orphans() {
    use std::{
        io::{BufRead, BufReader},
        process::{Command, Stdio},
    };
    if std::env::var_os("FCARD_PTY_HOLD").is_some() {
        let (pty, _events) = sh("sleep 7105 & sleep 7105", 24);
        println!("PGID {}", pty.pid());
        pause(60_000);
        return;
    }
    let mut host = Command::new(std::env::current_exe().expect("exe"))
        .args(["killed_host_leaves_no_orphans", "--exact", "--nocapture"])
        .env("FCARD_PTY_HOLD", "1")
        .stdout(Stdio::piped())
        .spawn()
        .expect("host");
    let out = BufReader::new(host.stdout.take().expect("stdout"));
    let pgid: u32 = out
        .lines()
        .map_while(Result::ok)
        .find_map(|l| l.strip_prefix("PGID ")?.parse().ok())
        .expect("pgid line");
    pause(300);
    assert!(group_alive(pgid));
    host.kill().expect("kill");
    host.wait().ok();
    for _ in 0..40 {
        if !group_alive(pgid) {
            return;
        }
        pause(100);
    }
    panic!("group {pgid} survived the host");
}
