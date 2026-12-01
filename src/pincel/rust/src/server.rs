//! An optional web server, so Pincel can host several web services from one place: the browser build and its layouts, live
//! updates for a layout's variables, and other web apps (such as the Volcano Companion) beside them. It uses only the
//! standard library: one thread accepts connections and each connection gets its own.
//!
//! ```no_run
//! use pincel_core::server::Server;
//!
//! let server = Server::builder()
//!     .port(6767)
//!     .mount("/companion/", "../Volcano-WebApp/web") // another static web app
//!     .mount("/", "web")                          // pincel.js, pincel.wasm, index.html, layout.xml...
//!     .proxy("/api/", "127.0.0.1:8765")           // another program's HTTP service
//!     .watch("web")                               // a change to any file there tells open pages to reload
//!     .start()
//!     .unwrap();
//! println!("http://{}/", server.addr());
//! server.set_var("score", "120");                 // every page showing the layout updates at once
//! ```
//!
//! # The live service, under `/_pincel/`
//!
//! | Request | Does |
//! |---|---|
//! | `GET /_pincel/vars` | the variables set so far, as a JSON object |
//! | `POST /_pincel/vars` | sets variables from a JSON object (`{"score":"120"}`) or a form (`score=120&lives=3`) |
//! | `POST /_pincel/variant` | picks the stylesheet variant (`dark`, or empty for the default) |
//! | `POST /_pincel/reload` | tells every page to load its layout again |
//! | `GET /_pincel/events` | a Server-Sent Events stream of `vars`, `variant` and `reload` events; a page that connects first gets the current state |
//!
//! `pincel.js` listens to the stream (`Pincel.start(canvas, { live: true })`) and calls `setVar`, `setVariant` and `reload` for
//! you. A native program drives its own canvas the same way with [`Server::take_updates`] and [`apply`].
//!
//! # Safety of an open port
//!
//! The server listens on `127.0.0.1` unless told otherwise ([`ServerBuilder::lan`]). Anything on the LAN that can reach it can
//! read what it serves, so give it a [`token`](ServerBuilder::token) when it is on the LAN: the changing requests (`POST`)
//! then need `X-Pincel-Token: <token>` (or `?token=`), and reading stays open. Cross-site pages can use the live service only
//! if you turn on [`ServerBuilder::cors`].

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

/// What a service is asked.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    /// The path without the query, still percent-encoded.
    pub path: String,
    pub query: String,
    /// Header names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Response {
        Response { status, content_type: content_type.to_string(), body: body.into() }
    }
    pub fn text(status: u16, text: &str) -> Response {
        Response::new(status, "text/plain; charset=utf-8", text)
    }
    pub fn json(text: String) -> Response {
        Response::new(200, "application/json", text)
    }
}

type Handler = Arc<dyn Fn(&Request) -> Option<Response> + Send + Sync>;

enum Service {
    Dir { prefix: String, dir: PathBuf },
    Proxy { prefix: String, target: String },
    Handler { prefix: String, handler: Handler },
}

impl Service {
    fn prefix(&self) -> &str {
        match self {
            Service::Dir { prefix, .. } | Service::Proxy { prefix, .. } | Service::Handler { prefix, .. } => prefix,
        }
    }
}

/// A change the live service received, for a native host to apply to its canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Update {
    Var(String, String),
    Variant(Option<String>),
    Reload,
}

/// Applies an update to a canvas. Returns the mistakes if the layout can't load with it (the canvas is then unchanged).
pub fn apply(canvas: &mut crate::canvas::Canvas, update: &Update) -> Result<(), crate::markup::LoadError> {
    match update {
        Update::Var(name, value) => canvas.set_variable(name, value),
        Update::Variant(v) => canvas.set_variant(v.as_deref()),
        Update::Reload => canvas.reload(),
    }
}

#[derive(Default)]
struct Live {
    vars: BTreeMap<String, String>,
    variant: Option<String>,
    subscribers: Vec<Sender<String>>,
    updates: Vec<Update>,
}

struct Shared {
    services: Vec<Service>,
    live: Mutex<Live>,
    token: Option<String>,
    cors: bool,
    stop: AtomicBool,
}

pub struct ServerBuilder {
    ip: IpAddr,
    port: u16,
    services: Vec<Service>,
    watch: Vec<PathBuf>,
    token: Option<String>,
    cors: bool,
}

pub struct Server {
    shared: Arc<Shared>,
    addr: SocketAddr,
    threads: Vec<JoinHandle<()>>,
}

impl Server {
    pub fn builder() -> ServerBuilder {
        ServerBuilder { ip: IpAddr::V4(Ipv4Addr::LOCALHOST), port: 0, services: Vec::new(), watch: Vec::new(), token: None, cors: false }
    }

    /// Where it is listening (the real port, if 0 was asked for).
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Sets a variable and tells every page. A native host gets it from [`Server::take_updates`] too.
    pub fn set_var(&self, name: &str, value: &str) {
        self.shared.set_vars(&[(name.to_string(), value.to_string())]);
    }

    pub fn set_variant(&self, variant: Option<&str>) {
        self.shared.set_variant(variant.map(str::to_string));
    }

    /// Tells every page to load its layout again.
    pub fn reload(&self) {
        self.shared.reload();
    }

    pub fn vars(&self) -> BTreeMap<String, String> {
        self.shared.live.lock().unwrap().vars.clone()
    }

    /// The changes pages or other programs made through the live service since the last call, oldest first.
    pub fn take_updates(&self) -> Vec<Update> {
        std::mem::take(&mut self.shared.live.lock().unwrap().updates)
    }

    /// Stops listening and waits for the server's threads.
    pub fn stop(mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

impl ServerBuilder {
    /// The port to listen on (0, the default, lets the system choose).
    pub fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Listens on every network adapter instead of only this PC, so a phone or another PC can reach it. Pair it with [`token`](Self::token).
    pub fn lan(mut self, on: bool) -> Self {
        self.ip = if on { IpAddr::V4(Ipv4Addr::UNSPECIFIED) } else { IpAddr::V4(Ipv4Addr::LOCALHOST) };
        self
    }

    /// Requires this token for the requests that change things.
    pub fn token(mut self, token: &str) -> Self {
        self.token = Some(token.to_string());
        self
    }

    /// Lets pages from other origins use the live service (sends `Access-Control-Allow-Origin: *`).
    pub fn cors(mut self, on: bool) -> Self {
        self.cors = on;
        self
    }

    /// Serves the files in `dir` under the URL `prefix` (`/`, or `/companion/`). Services are tried in the order added, so put the
    /// more specific prefix first.
    pub fn mount(mut self, prefix: &str, dir: impl AsRef<Path>) -> Self {
        self.services.push(Service::Dir { prefix: normalize_prefix(prefix), dir: dir.as_ref().to_path_buf() });
        self
    }

    /// Forwards requests under `prefix` to another HTTP server at `target` (`127.0.0.1:8765`), with the prefix taken off.
    pub fn proxy(mut self, prefix: &str, target: &str) -> Self {
        self.services.push(Service::Proxy { prefix: normalize_prefix(prefix), target: target.to_string() });
        self
    }

    /// Calls `handler` for requests under `prefix`; returning `None` lets the next service try.
    pub fn handle(mut self, prefix: &str, handler: impl Fn(&Request) -> Option<Response> + Send + Sync + 'static) -> Self {
        self.services.push(Service::Handler { prefix: normalize_prefix(prefix), handler: Arc::new(handler) });
        self
    }

    /// Watches a file or folder: when anything in it changes, every connected page is told to reload.
    pub fn watch(mut self, path: impl AsRef<Path>) -> Self {
        self.watch.push(path.as_ref().to_path_buf());
        self
    }

    pub fn start(self) -> std::io::Result<Server> {
        let listener = TcpListener::bind(SocketAddr::new(self.ip, self.port))?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared { services: self.services, live: Mutex::new(Live::default()), token: self.token, cors: self.cors, stop: AtomicBool::new(false) });
        let mut threads = Vec::new();

        let accept = shared.clone();
        threads.push(thread::spawn(move || {
            while !accept.stop.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let shared = accept.clone();
                        thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let _ = handle_connection(&shared, stream);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(15)),
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        }));

        if !self.watch.is_empty() {
            let watcher = shared.clone();
            let paths = self.watch;
            threads.push(thread::spawn(move || {
                let mut last = stamp(&paths);
                while !watcher.stop.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(300));
                    let now = stamp(&paths);
                    if now != last {
                        last = now;
                        watcher.reload();
                    }
                }
            }));
        }
        Ok(Server { shared, addr, threads })
    }
}

fn normalize_prefix(prefix: &str) -> String {
    let mut p = prefix.trim().to_string();
    if !p.starts_with('/') {
        p.insert(0, '/');
    }
    if !p.ends_with('/') {
        p.push('/');
    }
    p
}

/// A fingerprint of the newest change under some paths (their newest modification time and how many files there are).
fn stamp(paths: &[PathBuf]) -> (SystemTime, usize) {
    fn walk(path: &Path, depth: u32, newest: &mut SystemTime, count: &mut usize) {
        let Ok(meta) = std::fs::metadata(path) else { return };
        if let Ok(m) = meta.modified() {
            *newest = (*newest).max(m);
        }
        *count += 1;
        if meta.is_dir() && depth < 6 {
            if let Ok(entries) = std::fs::read_dir(path) {
                for e in entries.flatten() {
                    walk(&e.path(), depth + 1, newest, count);
                }
            }
        }
    }
    let (mut newest, mut count) = (SystemTime::UNIX_EPOCH, 0);
    for p in paths {
        walk(p, 0, &mut newest, &mut count);
    }
    (newest, count)
}

// ---- Live state ------------------------------------------------------------------------------------------------

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_object(map: &BTreeMap<String, String>) -> String {
    format!("{{{}}}", map.iter().map(|(k, v)| format!("{}:{}", json_string(k), json_string(v))).collect::<Vec<_>>().join(","))
}

impl Shared {
    fn broadcast(live: &mut Live, event: &str, data: &str) {
        let message = format!("event: {event}\ndata: {data}\n\n");
        live.subscribers.retain(|s| s.send(message.clone()).is_ok());
    }

    fn set_vars(&self, pairs: &[(String, String)]) {
        let mut live = self.live.lock().unwrap();
        let mut changed = BTreeMap::new();
        for (k, v) in pairs {
            if live.vars.get(k) != Some(v) {
                live.vars.insert(k.clone(), v.clone());
                changed.insert(k.clone(), v.clone());
                live.updates.push(Update::Var(k.clone(), v.clone()));
            }
        }
        if !changed.is_empty() {
            Shared::broadcast(&mut live, "vars", &json_object(&changed));
        }
    }

    fn set_variant(&self, variant: Option<String>) {
        let mut live = self.live.lock().unwrap();
        live.variant = variant.clone();
        live.updates.push(Update::Variant(variant.clone()));
        Shared::broadcast(&mut live, "variant", &json_string(variant.as_deref().unwrap_or("")));
    }

    fn reload(&self) {
        let mut live = self.live.lock().unwrap();
        live.updates.push(Update::Reload);
        Shared::broadcast(&mut live, "reload", "{}");
    }
}

/// Reads a JSON object of flat values (`{"a":"b","n":3,"ok":true}`) or a form (`a=b&c=d`) into pairs.
fn parse_pairs(body: &str) -> Result<Vec<(String, String)>, String> {
    let t = body.trim();
    if !t.starts_with('{') {
        return Ok(t
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (percent_decode(k), percent_decode(v))
            })
            .collect());
    }
    let chars: Vec<char> = t.chars().collect();
    let mut i = 1;
    let mut out = Vec::new();
    fn skip(chars: &[char], i: &mut usize) {
        while *i < chars.len() && chars[*i].is_whitespace() {
            *i += 1;
        }
    }
    fn string(chars: &[char], i: &mut usize) -> Result<String, String> {
        if chars.get(*i) != Some(&'"') {
            return Err("expected a string".to_string());
        }
        *i += 1;
        let mut s = String::new();
        while *i < chars.len() {
            match chars[*i] {
                '"' => {
                    *i += 1;
                    return Ok(s);
                }
                '\\' => {
                    *i += 1;
                    match chars.get(*i) {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some('r') => s.push('\r'),
                        Some('u') => {
                            let hex: String = chars[*i + 1..(*i + 5).min(chars.len())].iter().collect();
                            s.push(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32).unwrap_or('?'));
                            *i += 4;
                        }
                        Some(c) => s.push(*c),
                        None => break,
                    }
                    *i += 1;
                }
                c => {
                    s.push(c);
                    *i += 1;
                }
            }
        }
        Err("a string isn't closed".to_string())
    }
    loop {
        skip(&chars, &mut i);
        if chars.get(i) == Some(&'}') {
            return Ok(out);
        }
        let key = string(&chars, &mut i)?;
        skip(&chars, &mut i);
        if chars.get(i) != Some(&':') {
            return Err("expected `:` after a name".to_string());
        }
        i += 1;
        skip(&chars, &mut i);
        let value = if chars.get(i) == Some(&'"') {
            string(&chars, &mut i)?
        } else {
            let start = i;
            while i < chars.len() && !matches!(chars[i], ',' | '}') {
                i += 1;
            }
            let v: String = chars[start..i].iter().collect::<String>().trim().to_string();
            if v.is_empty() || v.starts_with('{') || v.starts_with('[') {
                return Err("values have to be strings, numbers or true/false".to_string());
            }
            v
        };
        out.push((key, value));
        skip(&chars, &mut i);
        match chars.get(i) {
            Some(',') => i += 1,
            Some('}') => return Ok(out),
            _ => return Err("expected `,` or `}`".to_string()),
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => match s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(b) => {
                    out.push(b);
                    i += 3;
                }
                None => {
                    out.push(b'%');
                    i += 1;
                }
            },
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---- HTTP ------------------------------------------------------------------------------------------------------

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut data = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if data.len() > 65536 {
            return None;
        }
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        data.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&data[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let (path, query) = target.split_once('?').map_or((target.clone(), String::new()), |(p, q)| (p.to_string(), q.to_string()));
    let headers: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':').map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_string()))).collect();
    let length: usize = headers.iter().find(|(n, _)| n == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if length > 1 << 20 {
        return None;
    }
    let mut body = data[head_end + 4..].to_vec();
    while body.len() < length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(length);
    Some(Request { method, path, query, headers, body })
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Status",
    }
}

fn write_response(stream: &mut TcpStream, shared: &Shared, response: &Response, head_only: bool, api: bool) -> std::io::Result<()> {
    let cors = if shared.cors && api { "Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, x-pincel-token\r\n" } else { "" };
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{cors}Connection: close\r\n\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len()
    );
    stream.write_all(head.as_bytes())?;
    if !head_only {
        stream.write_all(&response.body)?;
    }
    stream.flush()
}

/// The content type for a file, by its extension.
pub fn mime_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("xml") => "application/xml; charset=utf-8",
        Some("json") => "application/json",
        Some("css") => "text/css; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("txt") => "text/plain; charset=utf-8",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    }
}

fn serve_file(dir: &Path, relative: &str) -> Option<Response> {
    let decoded = percent_decode(relative);
    if decoded.contains("..") || decoded.contains('\\') || decoded.contains('\0') {
        return None;
    }
    let mut path = dir.to_path_buf();
    for part in decoded.split('/').filter(|p| !p.is_empty()) {
        path.push(part);
    }
    if path.is_dir() {
        path.push("index.html");
    }
    let canonical_dir = dir.canonicalize().ok()?;
    let canonical = path.canonicalize().ok()?;
    if !canonical.starts_with(&canonical_dir) || !canonical.is_file() {
        return None;
    }
    let body = std::fs::read(&canonical).ok()?;
    Some(Response::new(200, mime_for(&canonical), body))
}

fn forward(target: &str, request: &Request, rest: &str) -> Response {
    let Ok(mut upstream) = TcpStream::connect(target) else { return Response::text(502, "the service behind this address isn't answering") };
    let _ = upstream.set_read_timeout(Some(Duration::from_secs(10)));
    let query = if request.query.is_empty() { String::new() } else { format!("?{}", request.query) };
    let mut head = format!("{} /{rest}{query} HTTP/1.1\r\nHost: {target}\r\nConnection: close\r\n", request.method);
    for (n, v) in &request.headers {
        if !matches!(n.as_str(), "host" | "connection" | "content-length" | "accept-encoding") {
            head.push_str(&format!("{n}: {v}\r\n"));
        }
    }
    head.push_str(&format!("Content-Length: {}\r\n\r\n", request.body.len()));
    if upstream.write_all(head.as_bytes()).and_then(|_| upstream.write_all(&request.body)).is_err() {
        return Response::text(502, "could not send to the service");
    }
    let mut raw = Vec::new();
    let _ = upstream.read_to_end(&mut raw);
    let Some(split) = raw.windows(4).position(|w| w == b"\r\n\r\n") else { return Response::text(502, "the service sent no answer") };
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let status: u16 = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(502);
    let content_type = head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-type:"))
        .map(|l| l[13..].trim().to_string())
        .unwrap_or_else(|| "application/octet-stream".to_string());
    let mut body = raw[split + 4..].to_vec();
    if head.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        body = unchunk(&body);
    }
    Response::new(status, &content_type, body)
}

fn unchunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = data.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&data[..end]).split(';').next().unwrap_or("0").trim(), 16).unwrap_or(0);
        if size == 0 || data.len() < end + 2 + size {
            break;
        }
        out.extend_from_slice(&data[end + 2..end + 2 + size]);
        data = &data[(end + 2 + size + 2).min(data.len())..];
    }
    out
}

fn handle_connection(shared: &Arc<Shared>, mut stream: TcpStream) -> std::io::Result<()> {
    let Some(request) = read_request(&mut stream) else { return Ok(()) };
    let head_only = request.method == "HEAD";
    if request.method == "OPTIONS" {
        return write_response(&mut stream, shared, &Response::new(204, "text/plain", Vec::new()), true, true);
    }
    if let Some(rest) = request.path.strip_prefix("/_pincel/") {
        return live(shared, &mut stream, &request, rest);
    }
    if !matches!(request.method.as_str(), "GET" | "HEAD" | "POST" | "PUT" | "DELETE") {
        return write_response(&mut stream, shared, &Response::text(405, "method not allowed"), head_only, false);
    }
    for service in &shared.services {
        let prefix = service.prefix();
        // `/companion` (no slash) belongs to the `/companion/` mount.
        let path = if request.path == prefix.trim_end_matches('/') { prefix.to_string() } else { request.path.clone() };
        let Some(rest) = path.strip_prefix(prefix) else { continue };
        let response = match service {
            Service::Dir { dir, .. } if matches!(request.method.as_str(), "GET" | "HEAD") => serve_file(dir, rest),
            Service::Dir { .. } => None,
            Service::Proxy { target, .. } => Some(forward(target, &request, rest)),
            Service::Handler { handler, .. } => handler(&request),
        };
        if let Some(response) = response {
            return write_response(&mut stream, shared, &response, head_only, false);
        }
    }
    write_response(&mut stream, shared, &Response::text(404, "not found"), head_only, false)
}

fn live(shared: &Arc<Shared>, stream: &mut TcpStream, request: &Request, rest: &str) -> std::io::Result<()> {
    let head_only = request.method == "HEAD";
    let changes = matches!(request.method.as_str(), "POST" | "PUT" | "DELETE");
    if changes {
        if let Some(token) = &shared.token {
            let given = request.header("x-pincel-token").map(str::to_string).or_else(|| request.query.split('&').find_map(|p| p.strip_prefix("token=").map(percent_decode)));
            if given.as_deref() != Some(token.as_str()) {
                return write_response(stream, shared, &Response::text(401, "this needs the server's token (X-Pincel-Token)"), false, true);
            }
        }
    }
    let body = String::from_utf8_lossy(&request.body).into_owned();
    let response = match (request.method.as_str(), rest) {
        ("GET" | "HEAD", "vars") => Response::json(json_object(&shared.live.lock().unwrap().vars)),
        ("POST" | "PUT", "vars") => match parse_pairs(&body) {
            Ok(pairs) => {
                shared.set_vars(&pairs);
                Response::json(json_object(&shared.live.lock().unwrap().vars))
            }
            Err(e) => Response::text(400, &format!("can't read the variables: {e}")),
        },
        ("POST" | "PUT", "variant") => {
            let name = if body.trim().starts_with('{') {
                parse_pairs(&body).unwrap_or_default().into_iter().find(|(k, _)| k == "variant").map(|(_, v)| v).unwrap_or_default()
            } else {
                body.trim().to_string()
            };
            shared.set_variant(if name.is_empty() { None } else { Some(name) });
            Response::text(200, "ok")
        }
        ("POST", "reload") => {
            shared.reload();
            Response::text(200, "ok")
        }
        ("GET", "events") => return stream_events(shared, stream),
        _ => Response::text(404, "no such live request (vars, variant, reload, events)"),
    };
    write_response(stream, shared, &response, head_only, true)
}

fn stream_events(shared: &Arc<Shared>, stream: &mut TcpStream) -> std::io::Result<()> {
    let (tx, rx) = channel::<String>();
    let initial = {
        let mut live = shared.live.lock().unwrap();
        live.subscribers.push(tx);
        let mut s = format!("event: vars\ndata: {}\n\n", json_object(&live.vars));
        if let Some(v) = &live.variant {
            s.push_str(&format!("event: variant\ndata: {}\n\n", json_string(v)));
        }
        s
    };
    let cors = if shared.cors { "Access-Control-Allow-Origin: *\r\n" } else { "" };
    stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n{cors}Connection: keep-alive\r\n\r\n").as_bytes())?;
    stream.write_all(initial.as_bytes())?;
    stream.flush()?;
    while !shared.stop.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(message) => stream.write_all(message.as_bytes())?,
            // A comment line keeps the connection alive, and fails when the page is gone.
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => stream.write_all(b": keep-alive\n\n")?,
            Err(_) => break,
        }
        stream.flush()?;
    }
    Ok(())
}
