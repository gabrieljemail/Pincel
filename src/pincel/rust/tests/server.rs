#![cfg(feature = "server")]
//! The optional web server: files, mounts, the live service, tokens and a proxy, over real sockets.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use pincel_core::canvas::Canvas;
use pincel_core::server::{apply, Response, Server, Update};

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pincel_srv_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One request; returns the status and the body.
fn request(server: &Server, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String) {
    let mut s = TcpStream::connect(server.addr()).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n", body.len());
    for (n, v) in headers {
        head.push_str(&format!("{n}: {v}\r\n"));
    }
    s.write_all(format!("{head}\r\n{body}").as_bytes()).unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let status = raw.split(' ').nth(1).unwrap().parse().unwrap();
    (status, raw.split_once("\r\n\r\n").map_or(String::new(), |(_, b)| b.to_string()))
}

#[test]
fn it_serves_mounted_folders_and_refuses_to_leave_them() {
    let web = temp("web");
    let other = temp("other");
    fs::write(web.join("index.html"), "<p>home</p>").unwrap();
    fs::write(web.join("layout.xml"), "<Canvas/>").unwrap();
    fs::write(other.join("index.html"), "<p>companion</p>").unwrap();
    fs::write(web.join("secret.txt"), "no").unwrap();
    let server = Server::builder().mount("/companion/", &other).mount("/", web.join(".")).start().unwrap();

    assert_eq!(request(&server, "GET", "/", &[], ""), (200, "<p>home</p>".into()));
    assert_eq!(request(&server, "GET", "/layout.xml", &[], "").0, 200);
    assert_eq!(request(&server, "GET", "/companion/", &[], ""), (200, "<p>companion</p>".into()));
    assert_eq!(request(&server, "GET", "/companion", &[], "").1, "<p>companion</p>", "no trailing slash still finds the mount");
    assert_eq!(request(&server, "GET", "/nope.png", &[], "").0, 404);
    assert_eq!(request(&server, "GET", "/../x", &[], "").0, 404);
    assert_eq!(request(&server, "GET", "/%2e%2e/secret.txt", &[], "").0, 404);
    assert_eq!(request(&server, "POST", "/layout.xml", &[], "x").0, 404, "files can't be written");
    server.stop();
}

#[test]
fn variables_set_over_http_reach_the_host_and_every_open_page() {
    let server = Server::builder().start().unwrap();
    // A page listening to the event stream.
    let mut events = TcpStream::connect(server.addr()).unwrap();
    events.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    events.write_all(b"GET /_pincel/events HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
    let mut reader = BufReader::new(events);
    let mut next_event = move || {
        let (mut name, mut data) = (String::new(), String::new());
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let line = line.trim_end().to_string();
            if let Some(n) = line.strip_prefix("event: ") {
                name = n.to_string();
            } else if let Some(d) = line.strip_prefix("data: ") {
                data = d.to_string();
            } else if line.is_empty() && !name.is_empty() {
                return (name, data);
            }
        }
    };
    assert_eq!(next_event(), ("vars".into(), "{}".into()), "a new page gets the current state first");

    let (status, body) = request(&server, "POST", "/_pincel/vars", &[], r#"{"score": 120, "name": "A \"B\""}"#);
    assert_eq!(status, 200);
    assert_eq!(body, r#"{"name":"A \"B\"","score":"120"}"#);
    assert_eq!(next_event(), ("vars".into(), r#"{"name":"A \"B\"","score":"120"}"#.into()));
    let (_, again) = request(&server, "POST", "/_pincel/vars", &[], "lives=3&score=120");
    assert!(again.contains(r#""lives":"3""#));
    assert_eq!(next_event(), ("vars".into(), r#"{"lives":"3"}"#.into()), "only what changed is sent");

    request(&server, "POST", "/_pincel/variant", &[], "light");
    assert_eq!(next_event(), ("variant".into(), "\"light\"".into()));
    request(&server, "POST", "/_pincel/reload", &[], "");
    assert_eq!(next_event().0, "reload");
    assert_eq!(request(&server, "GET", "/_pincel/vars", &[], "").1, r#"{"lives":"3","name":"A \"B\"","score":"120"}"#);
    assert_eq!(request(&server, "POST", "/_pincel/vars", &[], "{ not json").0, 400);

    // The program that owns the canvas takes the same changes.
    let updates = server.take_updates();
    assert!(updates.contains(&Update::Var("score".into(), "120".into())));
    assert!(updates.contains(&Update::Variant(Some("light".into()))));
    assert!(updates.contains(&Update::Reload));
    assert!(server.take_updates().is_empty());
    server.stop();
}

#[test]
fn updates_drive_a_canvas() {
    let mut canvas = Canvas::new();
    canvas.width = 200;
    canvas.height = 100;
    canvas.load_xml(r#"<Canvas><Var name="w" value="10"/><Stack id="s" width="$w" height="10"/></Canvas>"#, std::path::Path::new(".")).unwrap();
    let server = Server::builder().start().unwrap();
    request(&server, "POST", "/_pincel/vars", &[], "w=64");
    for u in server.take_updates() {
        apply(&mut canvas, &u).unwrap();
    }
    canvas.draw();
    assert_eq!(canvas.root.find("s").unwrap().rect.w, 64);
    server.stop();
}

#[test]
fn a_token_guards_changes_but_not_reading() {
    let server = Server::builder().token("s3cret").start().unwrap();
    assert_eq!(request(&server, "POST", "/_pincel/vars", &[], "a=1").0, 401);
    assert_eq!(request(&server, "POST", "/_pincel/vars", &[("X-Pincel-Token", "wrong")], "a=1").0, 401);
    assert_eq!(request(&server, "POST", "/_pincel/vars", &[("X-Pincel-Token", "s3cret")], "a=1").0, 200);
    assert_eq!(request(&server, "POST", "/_pincel/vars?token=s3cret", &[], "b=2").0, 200);
    assert_eq!(request(&server, "GET", "/_pincel/vars", &[], "").0, 200, "reading is open");
    server.stop();
}

#[test]
fn a_proxy_and_a_handler_are_services_too() {
    let behind = Server::builder().handle("/", |r| Some(Response::text(200, &format!("{} {} [{}]", r.method, r.path, String::from_utf8_lossy(&r.body))))).start().unwrap();
    let front = Server::builder().proxy("/api/", &behind.addr().to_string()).handle("/hello/", |_| Some(Response::text(200, "hi"))).start().unwrap();
    assert_eq!(request(&front, "GET", "/api/status?x=1", &[], "").1, "GET /status []");
    assert_eq!(request(&front, "POST", "/api/cmd", &[], "go").1, "POST /cmd [go]");
    assert_eq!(request(&front, "GET", "/hello/there", &[], "").1, "hi");
    assert_eq!(request(&front, "GET", "/other", &[], "").0, 404);
    front.stop();
    behind.stop();
    let dead = Server::builder().proxy("/api/", "127.0.0.1:1").start().unwrap();
    assert_eq!(request(&dead, "GET", "/api/x", &[], "").0, 502, "a service that isn't there is a bad gateway, not a hang");
    dead.stop();
}

#[test]
fn watching_a_folder_tells_pages_to_reload() {
    let dir = temp("watch");
    fs::write(dir.join("a.xml"), "<Canvas/>").unwrap();
    let server = Server::builder().mount("/", &dir).watch(&dir).start().unwrap();
    std::thread::sleep(Duration::from_millis(700));
    server.take_updates();
    std::thread::sleep(Duration::from_millis(1100)); // file times can be coarse
    fs::write(dir.join("a.xml"), "<Canvas><Stack/></Canvas>").unwrap();
    for _ in 0..30 {
        if server.take_updates().contains(&Update::Reload) {
            server.stop();
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("a changed file did not raise a reload");
}
