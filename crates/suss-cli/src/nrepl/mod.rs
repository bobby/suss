//! Each cloned session owns a compiled Runtime/Macro pair on one worker.
//! The socket reader remains available to interrupt the current operation.
mod bencode;
mod locate;
mod operations;

use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use suss_compile::portable_session::InterruptHandle;
use suss_deps::Basis;

static STOP: AtomicBool = AtomicBool::new(false);
static NEXT: AtomicU64 = AtomicU64::new(1);

struct PortFile(PathBuf, String);
impl Drop for PortFile {
    fn drop(&mut self) {
        if fs::read_to_string(&self.0).is_ok_and(|s| s == self.1) {
            let _ = fs::remove_file(&self.0);
        }
    }
}

#[cfg(unix)]
fn shutdown_signals() -> io::Result<()> {
    use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};
    extern "C" fn stop(_: i32) {
        STOP.store(true, Ordering::Relaxed);
    }
    let action = SigAction::new(SigHandler::Handler(stop), SaFlags::empty(), SigSet::empty());
    // SAFETY: the handler performs only an atomic store.
    for signal in [Signal::SIGINT, Signal::SIGTERM] {
        unsafe {
            sigaction(signal, &action)?;
        }
    }
    Ok(())
}

pub fn serve(basis: Basis, port: u16) -> io::Result<()> {
    let listener = TcpListener::bind(("127.0.0.1", port))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    #[cfg(unix)]
    shutdown_signals()?;
    let path = basis.project_root.join(".nrepl-port");
    let mut file = fs::File::create_new(&path)
        .map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
    let marker = PortFile(path, address.port().to_string());
    file.write_all(marker.1.as_bytes())?;
    drop(file);
    let basis = Arc::new(basis);
    println!(
        "nREPL server started on port {} on host 127.0.0.1 - nrepl://{address}",
        address.port()
    );
    let mut connections = Vec::new();
    while !STOP.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((socket, _)) => {
                connections.retain(|h: &thread::JoinHandle<()>| !h.is_finished());
                if connections.len() >= 8 {
                    continue;
                }
                let basis = basis.clone();
                connections.push(thread::spawn(move || {
                    let _ = connection(socket, basis);
                }));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(20))
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    drop(marker);
    Ok(())
}

#[derive(Clone)]
struct Reply {
    socket: Arc<Mutex<TcpStream>>,
    id: Value,
    session: String,
}
impl Reply {
    fn send(&self, mut data: Value) -> io::Result<()> {
        if !self.id.is_null() {
            data["id"] = self.id.clone();
        }
        if !self.session.is_empty() {
            data["session"] = json!(self.session);
        }
        let mut buf = Vec::new();
        bencode::write(&mut buf, &data)?;
        self.socket.lock().unwrap().write_all(&buf)
    }
    fn done(&self, mut data: Value) -> io::Result<()> {
        if data.get("status").is_none() {
            data["status"] = json!(["done"]);
        }
        self.send(data)
    }
}

struct Running {
    id: Value,
    runtime: InterruptHandle,
    macros: InterruptHandle,
    interrupted: bool,
}
struct Worker {
    tx: mpsc::SyncSender<(Reply, Value)>,
    active: Arc<Mutex<Option<Running>>>,
    closed: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
        self.interrupt(&Value::Null);
    }
}
impl Worker {
    fn interrupt(&self, id: &Value) -> &'static str {
        let mut guard = self.active.lock().unwrap();
        let Some(r) = guard.as_mut() else {
            return "session-idle";
        };
        if !id.is_null() && r.id != *id {
            return "interrupt-id-mismatch";
        }
        r.interrupted = true;
        r.runtime.interrupt();
        r.macros.interrupt();
        "interrupted"
    }

    fn start(basis: Arc<Basis>) -> Self {
        // Editors queue several requests while a new session starts.
        let (tx, rx) = mpsc::sync_channel::<(Reply, Value)>(64);
        let worker = Self {
            tx,
            active: Arc::default(),
            closed: Arc::default(),
        };
        let active = worker.active.clone();
        let closed = worker.closed.clone();
        thread::spawn(move || {
            let mut session = None;
            while let Ok((reply, msg)) = rx.recv() {
                if closed.load(Ordering::Acquire) {
                    break;
                }
                if session.is_none() {
                    match operations::Session::new(&basis) {
                        Ok(new) => session = Some(new),
                        Err(error) => {
                            let _ = reply.done(json!({"err":error,"status":["error","done"]}));
                            break;
                        }
                    }
                }
                let session = session.as_mut().unwrap();
                {
                    let mut guard = active.lock().unwrap();
                    if closed.load(Ordering::Acquire) {
                        break;
                    }
                    *guard = Some(session.running(reply.id.clone()));
                }
                let result = session.apply(&basis, &reply, &msg);
                let running = active.lock().unwrap().take().unwrap();
                running.runtime.clear();
                running.macros.clear();
                let data = if running.interrupted {
                    json!({"status":["interrupted","done"]})
                } else {
                    result.unwrap_or_else(|e|json!({"err":format!("{e}\n"),"ex":"suss.Error","status":["eval-error","done"]}))
                };
                if reply.done(data).is_err() {
                    break;
                }
            }
        });
        worker
    }
}

fn connection(socket: TcpStream, basis: Arc<Basis>) -> io::Result<()> {
    // BSD and macOS sockets inherit the listener's nonblocking mode.
    socket.set_nonblocking(false)?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(socket.try_clone()?);
    let output = Arc::new(Mutex::new(socket));
    let mut sessions = BTreeMap::<String, Worker>::new();
    loop {
        let msg = bencode::read(&mut reader)?;
        let name = msg["session"].as_str().unwrap_or("").to_owned();
        let reply = Reply {
            socket: output.clone(),
            id: msg["id"].clone(),
            session: name.clone(),
        };
        let op = msg["op"].as_str().unwrap_or("");
        if !name.is_empty() && !sessions.contains_key(&name) {
            reply.done(json!({"status":["error","unknown-session","done"]}))?;
            continue;
        }
        let data = match op {
            "describe" => operations::describe(),
            "ls-sessions" => {
                json!({"sessions":sessions.keys().filter(|s|!s.is_empty()).collect::<Vec<_>>()})
            }
            "clone" if sessions.len() < 8 => {
                // Conjure derives a display name from a UUID session id.
                let next = NEXT.fetch_add(1, Ordering::Relaxed);
                let id = format!("{:08x}-0000-4000-8000-{next:012x}", std::process::id());
                sessions.insert(id.clone(), Worker::start(basis.clone()));
                json!({"new-session":id})
            }
            "clone" => json!({"status":["error","session-limit","done"]}),
            "close" => {
                sessions.remove(&name);
                json!({"status":["session-closed","done"]})
            }
            "interrupt" => {
                let status = sessions
                    .get(&name)
                    .map_or("session-idle", |s| s.interrupt(&msg["interrupt-id"]));
                json!({"status":[status,"done"]})
            }
            op if operations::OPS.contains(&op) => {
                let worker = sessions
                    .entry(name)
                    .or_insert_with(|| Worker::start(basis.clone()));
                if worker.tx.try_send((reply.clone(), msg)).is_ok() {
                    continue;
                }
                json!({"status":["error","session-busy","done"]})
            }
            _ => json!({"status":["error","unknown-op","done"]}),
        };
        reply.done(data)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Shutdown;

    #[test]
    fn nrepl_interleaved_compiled_sessions_recover_after_interrupt() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("src")).unwrap();
        fs::write(
            root.path().join("src/demo.cljc"),
            "(ns demo)\n(defn answer \"The result\" [] 42)",
        )
        .unwrap();
        fs::write(
            root.path().join("src/user.cljc"),
            "(ns user (:require [demo :as d :refer [answer]] [demo.host :as host]))\n(def local 1)",
        )
        .unwrap();
        fs::write(
            root.path().join("api.wit"),
            "package demo:api;\nworld app {\n  // step: old\n  import step: func(x: u32) -> u32;\n}",
        )
        .unwrap();
        let config = r#"{:suss/builds {:app {:wit "api.wit" :bindings demo.host}}}"#;
        let basis = Basis::from_edn(&root.path().join("deps.edn"), config).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        // As in serve. macOS passes this mode to accepted sockets.
        listener.set_nonblocking(true).unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(300)))
            .unwrap();
        let server = thread::spawn(move || {
            let socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::yield_now(),
                    Err(e) => panic!("{e}"),
                }
            };
            // The first request must not need to be waiting already.
            connection(socket, Arc::new(basis))
        });
        thread::sleep(Duration::from_millis(200));
        let mut input = BufReader::new(socket.try_clone().unwrap());
        let send = |request: Value| bencode::write(&mut &socket, &request).unwrap();
        let mut read = || bencode::read(&mut input).unwrap();
        send(json!({"op":"describe","id":"desc"}));
        assert!(read()["ops"]["eval"].is_object());
        send(json!({"op":"clone"}));
        let a = read()["new-session"].clone();
        send(json!({"op":"clone","session":a}));
        let b = read()["new-session"].clone();
        assert_ne!(a, b);
        assert_eq!(
            a.as_str()
                .unwrap()
                .split('-')
                .map(str::len)
                .collect::<Vec<_>>(),
            [8, 4, 4, 4, 12]
        );
        send(json!({"op":"eval","session":a,"id":"first","code":"(def saved 40)"}));
        assert_eq!(read()["status"], json!(["done"]));
        send(
            json!({"op":"eval","session":a,"id":"spin","code":"(do (println \"started\") (loop [] (recur)))"}),
        );
        let progress = read();
        assert!(progress["out"].as_str().unwrap().contains("started"));
        send(json!({"op":"eval","session":b,"id":"other","code":"saved"}));
        send(json!({"op":"interrupt","session":a,"id":"cancel","interrupt-id":"spin"}));
        let mut seen = BTreeMap::new();
        while seen.len() < 3 {
            let msg = read();
            if msg["status"].is_array() {
                seen.insert(msg["id"].as_str().unwrap().to_owned(), msg);
            }
        }
        assert_eq!(seen["spin"]["status"][0], "interrupted");
        assert_eq!(seen["other"]["status"][0], "eval-error");
        send(json!({"op":"eval","session":a,"code":"(+ saved 2)"}));
        assert_eq!(read()["value"], "42");
        send(json!({"op":"eval","session":a,"code":"(clojure.repl/doc demo/answer)"}));
        let doc = read();
        assert!(doc["out"].as_str().unwrap().contains("The result"), "{doc}");
        assert_eq!(doc["value"], "nil");
        send(json!({"op":"info","session":a,"ns":"user","sym":"map"}));
        let info = read();
        assert_eq!(info["ns"], "suss.core");
        assert!(info["doc"].as_str().unwrap().contains("lazy sequence") && info["file"].is_null());
        send(json!({"op":"eval","session":a,"code":"(require 'demo :reload)"}));
        assert_eq!(read()["value"], "nil");
        send(
            json!({"op":"load-file","session":b,"file":"(ns demo) (defn answer [] 42)","file-path":"src/demo.cljc"}),
        );
        assert_eq!(read()["ns"], "demo");
        send(json!({"op":"info","session":b,"sym":"answer","ns":"demo"}));
        assert!(read()["doc"].as_str().unwrap().contains("The result"));
        for (symbol, file, line, arguments) in [
            ("d/answer", "src/demo.cljc", 2, "[]"),
            ("answer", "src/demo.cljc", 2, "[]"),
            ("host/step", "api.wit", 4, "[x]"),
        ] {
            send(json!({"op":"lookup","session":b,"sym":symbol,"ns":"user"}));
            let info = read()["info"].clone();
            assert!(info["file"].as_str().unwrap().ends_with(file), "{info}");
            assert_eq!(info["line"], line);
            assert_eq!(info["arglists-str"], arguments);
        }
        send(json!({"op":"lookup","session":b,"sym":"absent","ns":"user"}));
        assert_eq!(read()["status"][0], "lookup-error");
        for (prefix, expected) in [
            ("d/an", "d/answer"),
            ("host/s", "host/step"),
            ("lo", "local"),
            ("ans", "answer"),
        ] {
            send(json!({"op":"completions","session":b,"prefix":prefix,"ns":"user"}));
            assert_eq!(read()["completions"][0]["candidate"], expected);
        }
        send(json!({"op":"close","session":a}));
        assert_eq!(read()["status"][0], "session-closed");
        send(json!({"op":"eval","session":a,"code":"1"}));
        assert_eq!(read()["status"][1], "unknown-session");
        socket.shutdown(Shutdown::Both).unwrap();
        drop(server.join().unwrap());
    }
}
