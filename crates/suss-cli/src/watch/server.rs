//! Serve only the last successful in-memory bundle. Never resolve a request
//! against the filesystem, even for source maps or compiler diagnostics.
use crate::browser::{Files, contract::camel};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use suss_compile::portable::{memory, resolve::locate_source};
use suss_reader::{
    Symbol,
    forms::{Kind, resolve_conditionals},
};

#[derive(Default)]
pub(super) struct Snapshot {
    /// Tells an open page that another process now answers on this port.
    run: String,
    generation: u64,
    error: Option<String>,
    files: Files,
}
pub(super) type Site = Arc<Mutex<Snapshot>>;
pub(super) fn publish(site: &Site, result: Result<Option<Files>, String>) {
    let mut state = site.lock().unwrap();
    match result {
        Ok(files) => {
            if let Some(files) = files {
                state.generation += 1;
                state.files = files;
            }
            state.error = None;
        }
        Err(message) => state.error = Some(message),
    }
}

impl Snapshot {
    fn asset(&self, path: &str) -> Option<(&'static str, Vec<u8>)> {
        match path {
            "/" => Some((
                "text/html; charset=utf-8",
                include_bytes!("dev.html").to_vec(),
            )),
            "/status" => Some((
                "application/json",
                json!({"run":self.run,"generation":self.generation,"error":self.error})
                    .to_string()
                    .into_bytes(),
            )),
            _ => {
                let name = path.strip_prefix(&format!("/{}/", self.generation))?;
                let mime = if name.ends_with(".wasm") {
                    "application/wasm"
                } else if name.ends_with(".js") {
                    "text/javascript"
                } else {
                    "application/json"
                };
                Some((mime, self.files.get(name)?.clone()))
            }
        }
    }
}

fn respond(mut stream: TcpStream, site: &Site) -> std::io::Result<()> {
    let timeout = Some(Duration::from_secs(3));
    stream.set_read_timeout(timeout)?;
    stream.set_write_timeout(timeout)?;
    let address = stream.local_addr()?;
    let hosts = [address.to_string(), format!("localhost:{}", address.port())];
    let mut request = BufReader::new((&stream).take(8192));
    let mut line = String::new();
    request.read_line(&mut line)?;
    let Some(path) = line
        .strip_prefix("GET ")
        .and_then(|s| s.strip_suffix(" HTTP/1.1\r\n"))
    else {
        return Ok(());
    };
    let (mut accepted, mut named) = (false, false);
    for header in request.lines() {
        let header = header?;
        if header.is_empty() {
            if !accepted {
                let text = format!("Open http://{address}/ instead of this host name.\n");
                return write!(
                    stream,
                    "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                );
            }
            let path = path.split('?').next().unwrap();
            let asset = site.lock().unwrap().asset(path);
            let (status, mime, bytes) = match asset {
                Some((mime, bytes)) => ("200 OK", mime, bytes),
                None => ("404 Not Found", "text/plain", Vec::new()),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nCross-Origin-Resource-Policy: same-origin\r\nX-Content-Type-Options: nosniff\r\nX-Frame-Options: DENY\r\nConnection: close\r\n\r\n",
                bytes.len()
            )?;
            return stream.write_all(&bytes);
        }
        if let Some((name, value)) = header.split_once(':') {
            if name.eq_ignore_ascii_case("host") {
                // A repeated header is ambiguous, so accept neither.
                accepted = !named && hosts.iter().any(|host| host == value.trim());
                named = true;
            }
        }
    }
    Ok(())
}

pub(super) fn start(port: u16) -> Result<Site, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    println!(
        "Suss dev http://{}/",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let run = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let site = Site::new(Mutex::new(Snapshot {
        run: format!("{:x}-{run:x}", std::process::id()),
        ..Default::default()
    }));
    for _ in 0..4 {
        let listener = listener.try_clone().map_err(|e| e.to_string())?;
        let site = site.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = respond(stream, &site);
            }
        });
    }
    Ok(site)
}

fn definition(paths: &[PathBuf], symbol: &Symbol) -> Option<(String, usize)> {
    let path = locate_source(symbol.namespace.as_ref()?, paths, 0..0).ok()?;
    let source = memory::read_source(&path).ok()?;
    let forms = memory::read_forms(&source, None)
        .and_then(resolve_conditionals)
        .ok()?;
    for form in forms {
        if let Kind::List(items) = &form.kind
            && let [head, name, ..] = items.as_slice()
            && matches!(&head.kind,Kind::Symbol(s) if matches!(s.name.as_str(),"def"|"defn"|"defn-"))
            && matches!(&name.kind,Kind::Symbol(s) if s.name==symbol.name)
        {
            let line = source[..form.span.start]
                .bytes()
                .filter(|c| *c == b'\n')
                .count();
            return Some((path.display().to_string(), line));
        }
    }
    None
}

fn vlq(delta: isize) -> String {
    let mut n = (delta.unsigned_abs() << 1) | usize::from(delta < 0);
    let mut out = String::new();
    loop {
        let digit = n & 31;
        n >>= 5;
        out.push(
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                [digit + if n == 0 { 0 } else { 32 }] as char,
        );
        if n == 0 {
            return out;
        }
    }
}

// Map the actual invocation in each generated wrapper to its declaration.
// No guessed locations for macro-generated definitions or inner Wasm frames.
pub(super) fn add_sources(
    files: &mut Files,
    paths: &[PathBuf],
    exports: &[(String, Symbol)],
) -> Result<(), String> {
    let manifest: Value =
        serde_json::from_slice(&files["suss-package.json"]).map_err(|e| e.to_string())?;
    if manifest["imports"] != json!([]) {
        return Err(format!(
            "dev serves only browser builds without imports, and this one needs {}. Use suss watch with a page that passes them to initialize.",
            manifest["imports"]
        ));
    }
    let mut sources = Vec::new();
    let mut locations = json!({});
    let mut js = String::from("export function wrap(app) {\nconst calls = Object.create(null);\n");
    let mut mappings = String::from(";;");
    let mut previous = 0;
    for (name, symbol) in exports {
        let key = camel(name);
        let literal = json!(key).to_string();
        js.push_str(&format!(
            "calls[{literal}] = (...args) => app[{literal}](...args);\n"
        ));
        if let Some((file, line)) = definition(paths, symbol) {
            locations[&key] = json!(format!("{file}:{}", line + 1));
            mappings.push_str(&format!(
                "A{}{}A",
                vlq(isize::from(!sources.is_empty())),
                vlq(line as isize - previous)
            ));
            previous = line as isize;
            sources.push(file);
        }
        mappings.push(';');
    }
    js.push_str("return calls; }\n//# sourceMappingURL=calls.js.map\n");
    files.insert("calls.js".into(), js.into_bytes());
    files.insert(
        "calls.js.map".into(),
        json!({"version":3,"file":"calls.js","sources":sources,"names":[],"mappings":mappings})
            .to_string()
            .into_bytes(),
    );
    files.insert("locations.json".into(), locations.to_string().into_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_snapshot_retains_success_across_failures_and_rejects_stale_urls() {
        let site = Site::default();
        let data = Files::from([("module.wasm".into(), vec![1, 2])]);
        publish(&site, Ok(Some(data)));
        publish(&site, Err("missing import".into()));
        {
            let state = site.lock().unwrap();
            assert!(state.asset("/1/../deps.edn").is_none());
            assert_eq!(state.asset("/1/module.wasm").unwrap().1, [1, 2]);
            assert_eq!(state.error.as_deref(), Some("missing import"));
        }
        publish(&site, Ok(None));
        assert_eq!(site.lock().unwrap().generation, 1);
        publish(&site, Ok(Some(Files::new())));
        let state = site.lock().unwrap();
        assert!(state.asset("/1/module.wasm").is_none());
        assert!(state.error.is_none());
    }

    #[test]
    fn watch_maps_selected_cljc_declarations_in_both_line_directions() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("demo.cljc"),
            "(ns demo)\n(defn early [] 1)\n#?(:clj (defn late [] 2)\n   :suss (defn late [] 3))",
        )
        .unwrap();
        let mut files = Files::from([("suss-package.json".into(), br#"{"imports":[]}"#.to_vec())]);
        add_sources(
            &mut files,
            &[dir.path().into()],
            &[
                ("late-value".into(), Symbol::namespaced("demo", "late")),
                ("early".into(), Symbol::namespaced("demo", "early")),
            ],
        )
        .unwrap();
        let map: Value = serde_json::from_slice(&files["calls.js.map"]).unwrap();
        assert_eq!(map["mappings"], ";;AAGA;ACFA;");
        let locations: Value = serde_json::from_slice(&files["locations.json"]).unwrap();
        assert!(
            locations["lateValue"]
                .as_str()
                .unwrap()
                .ends_with("demo.cljc:4")
        );
    }
}
