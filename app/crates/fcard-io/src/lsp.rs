//! Generic LSP client: a child process speaking JSON-RPC over stdio (design 7.2).
//! Three threads per server: reader, writer, stderr. No GPUI: callers await channels.

use std::{
    collections::HashMap,
    io::{self, BufRead as _, BufReader, Read as _, Write as _},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
        mpsc,
    },
    thread,
};

use fcard_logic::lsp::{Decoder, encode};
use serde_json::{Value, json};

/// A message the server sent us that is not a response.
#[derive(Debug)]
pub enum Incoming {
    Notification {
        method: String,
        params: Value,
    },
    /// Must be answered with [`Client::respond`].
    Request {
        id: Value,
        method: String,
        params: Value,
    },
}

/// `Ok(result)` or `Err(error object)`. A dropped sender (cancel, timeout, exit) closes the channel.
pub type Reply = Result<Value, Value>;
/// Await with `recv().await`.
pub type ReplyRx = async_channel::Receiver<Reply>;
pub type IncomingRx = async_channel::Receiver<Incoming>;
type Pending = Arc<Mutex<HashMap<i64, async_channel::Sender<Reply>>>>;

/// A running server. Dropping it kills the process.
pub struct Client {
    out: mpsc::Sender<Vec<u8>>,
    pending: Pending,
    next: AtomicI64,
    child: Mutex<Child>,
}

/// Start `cmd`; incoming messages arrive on the receiver, which closes when the server exits.
pub fn start(mut cmd: Command, name: &str) -> io::Result<(Client, IncomingRx)> {
    die_with_parent(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let missing = || io::Error::other("no stdio pipe");
    let stdin = child.stdin.take().ok_or_else(missing)?;
    let stdout = child.stdout.take().ok_or_else(missing)?;
    let stderr = child.stderr.take().ok_or_else(missing)?;
    let (out, out_rx) = mpsc::channel();
    let (in_tx, in_rx) = async_channel::unbounded();
    let pending = Pending::default();
    let spawn = |what: &str, f: Box<dyn FnOnce() + Send>| {
        thread::Builder::new()
            .name(format!("lsp-{name}-{what}"))
            .spawn(f)
    };
    spawn("write", Box::new(move || write_loop(stdin, &out_rx)))?;
    let p = pending.clone();
    spawn("read", Box::new(move || read_loop(stdout, &p, &in_tx)))?;
    let tag = name.to_owned();
    spawn(
        "stderr",
        Box::new(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                log::debug!("{tag} stderr: {line}");
            }
        }),
    )?;
    let client = Client {
        out,
        pending,
        next: AtomicI64::new(1),
        child: Mutex::new(child),
    };
    Ok((client, in_rx))
}

/// The child gets SIGKILL when the app dies, even by `kill -9` [F6].
/// The kernel ties it to the spawning thread: spawn from a long-lived thread (the executor pool).
fn die_with_parent(cmd: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    let hook = || {
        rustix::process::set_parent_process_death_signal(Some(rustix::process::Signal::KILL))
            .map_err(io::Error::from)
    };
    #[expect(
        unsafe_code,
        reason = "pre_exec runs between fork and exec; the hook only makes the prctl syscall, which is async-signal-safe and allocates nothing"
    )]
    // SAFETY: see the reason above; the closure touches no shared state.
    unsafe {
        cmd.pre_exec(hook);
    }
}

impl Client {
    /// Send a request; await the receiver for the reply. Queued FIFO after earlier notifications.
    pub fn request(&self, method: &str, params: &Value) -> (i64, ReplyRx) {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = async_channel::bounded(1);
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, tx);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        (id, rx)
    }

    /// Give up on a request (timeout, outdated): its receiver closes.
    pub fn cancel(&self, id: i64) {
        let gone = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
        if gone.is_some() {
            self.notify("$/cancelRequest", &json!({ "id": id }));
        }
    }

    pub fn notify(&self, method: &str, params: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }

    pub fn respond(&self, id: &Value, result: &Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn send(&self, msg: &Value) {
        // A closed writer means the server is gone; the reader reports that.
        let _ = self.out.send(encode(msg.to_string().as_bytes()));
    }

    pub fn kill(&self) {
        let mut child = self.child.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = child.kill();
        let _ = child.wait();
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.kill();
    }
}

fn write_loop(mut stdin: ChildStdin, rx: &mpsc::Receiver<Vec<u8>>) {
    for frame in rx {
        if stdin
            .write_all(&frame)
            .and_then(|()| stdin.flush())
            .is_err()
        {
            return;
        }
    }
}

fn read_loop(
    mut stdout: ChildStdout,
    pending: &Pending,
    incoming: &async_channel::Sender<Incoming>,
) {
    let mut decoder = Decoder::default();
    let mut buf = vec![0u8; 64 * 1024];
    while let Ok(n) = stdout.read(&mut buf) {
        let Some(chunk) = buf.get(..n).filter(|c| !c.is_empty()) else {
            break;
        };
        decoder.push(chunk);
        while let Some(frame) = decoder.frame() {
            match frame.map(|b| serde_json::from_slice::<Value>(&b)) {
                Ok(Ok(msg)) => dispatch(msg, pending, incoming),
                _ => log::warn!("lsp: unreadable message dropped"),
            }
        }
    }
    // Exit: dropping every pending sender fails the waiting requests.
    pending
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

fn dispatch(mut msg: Value, pending: &Pending, incoming: &async_channel::Sender<Incoming>) {
    let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
    let params = msg.get_mut("params").map_or(Value::Null, Value::take);
    match (method, msg.get_mut("id").map(Value::take)) {
        (Some(method), Some(id)) => {
            let _ = incoming.send_blocking(Incoming::Request { id, method, params });
        }
        (Some(method), None) => {
            let _ = incoming.send_blocking(Incoming::Notification { method, params });
        }
        (None, Some(id)) => {
            let reply = match msg.get_mut("error").map(Value::take) {
                Some(e) => Err(e),
                None => Ok(msg.get_mut("result").map_or(Value::Null, Value::take)),
            };
            let tx = id.as_i64().and_then(|id| {
                pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&id)
            });
            if let Some(tx) = tx {
                let _ = tx.try_send(reply);
            }
        }
        (None, None) => log::warn!("lsp: message without method or id"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake server: a shell script answering one request, then sending a notification.
    #[test]
    fn request_reply_and_notification() {
        let reply = r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#;
        let note = r#"{"jsonrpc":"2.0","method":"hello","params":[1]}"#;
        let script = format!(
            "head -c 1 >/dev/null; printf 'Content-Length: {}\\r\\n\\r\\n%s' '{reply}'; \
             printf 'Content-Length: {}\\r\\n\\r\\n%s' '{note}'; exec sleep 5",
            reply.len(),
            note.len()
        );
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg(script);
        let (client, incoming) = start(cmd, "fake").unwrap();
        let (_, rx) = client.request("ping", &Value::Null);
        assert_eq!(rx.recv_blocking().unwrap(), Ok(json!({"ok": true})));
        match incoming.recv_blocking().unwrap() {
            Incoming::Notification { method, params } => {
                assert_eq!((method.as_str(), params), ("hello", json!([1])));
            }
            other @ Incoming::Request { .. } => panic!("{other:?}"),
        }
        client.kill();
        assert!(
            incoming.recv_blocking().is_err(),
            "closes when the server exits"
        );
    }

    /// The death signal follows the spawning thread: when it ends, the server is killed
    /// (the same path as the app being killed).
    #[test]
    fn server_dies_with_its_spawner() {
        let (client, incoming) = std::thread::spawn(|| {
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg("exec sleep 100");
            start(cmd, "fake").unwrap()
        })
        .join()
        .unwrap();
        assert!(
            incoming.recv_blocking().is_err(),
            "closes once the child is killed"
        );
        drop(client);
    }

    #[test]
    fn cancel_closes_the_reply() {
        let mut cmd = Command::new("sh");
        cmd.arg("-c").arg("exec sleep 5");
        let (client, _incoming) = start(cmd, "fake").unwrap();
        let (id, rx) = client.request("slow", &Value::Null);
        client.cancel(id);
        assert!(rx.recv_blocking().is_err());
    }
}
