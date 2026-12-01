//! Serves a folder of Pincel web files (and other web apps beside it) with live updates:
//!
//! ```text
//! cargo run --release --example pincel_serve --no-default-features --features server -- \
//!     --dir ../../../web --port 6767 --watch ../../../web --lan \
//!     --mount /companion/=../../../../Volcano-WebApp/web --proxy /api/=127.0.0.1:8765
//! ```
//!
//! Options: `--dir <folder>` (served at `/`), `--port <n>` (default 6767), `--lan` (listen on every adapter; makes up a token for
//! changing requests and prints it), `--token <t>`, `--cors`, `--mount <prefix>=<folder>`, `--proxy <prefix>=<host:port>`,
//! `--watch <path>` (a change tells open pages to reload), `--var name=value` (initial variables). Ctrl+C stops it.
//! See `pincel_core::server` for the live service under `/_pincel/`.

use pincel_core::server::Server;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut builder = Server::builder().port(6767);
    let (mut dir, mut lan, mut token, mut vars) = (None, false, None, Vec::new());
    let mut i = 0;
    let mut next = |i: &mut usize, what: &str| -> String {
        *i += 1;
        args.get(*i).cloned().unwrap_or_else(|| {
            eprintln!("{what} needs a value");
            std::process::exit(2)
        })
    };
    let mut extra: Vec<Box<dyn FnOnce(pincel_core::server::ServerBuilder) -> pincel_core::server::ServerBuilder>> = Vec::new();
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => dir = Some(next(&mut i, "--dir")),
            "--port" => builder = builder.port(next(&mut i, "--port").parse().unwrap_or(6767)),
            "--lan" => lan = true,
            "--token" => token = Some(next(&mut i, "--token")),
            "--cors" => builder = builder.cors(true),
            "--watch" => {
                let p = next(&mut i, "--watch");
                builder = builder.watch(p);
            }
            "--mount" | "--proxy" => {
                let kind = args[i].clone();
                let spec = next(&mut i, &kind);
                let Some((prefix, target)) = spec.split_once('=') else {
                    eprintln!("{kind} takes prefix=target");
                    std::process::exit(2)
                };
                let (prefix, target) = (prefix.to_string(), target.to_string());
                extra.push(Box::new(move |b| if kind == "--mount" { b.mount(&prefix, target) } else { b.proxy(&prefix, &target) }));
            }
            "--var" => {
                let spec = next(&mut i, "--var");
                if let Some((n, v)) = spec.split_once('=') {
                    vars.push((n.to_string(), v.to_string()));
                }
            }
            other => {
                eprintln!("unknown option {other}");
                std::process::exit(2)
            }
        }
        i += 1;
    }
    // More specific services first: the extra mounts and proxies, then the main folder at `/`.
    for add in extra {
        builder = add(builder);
    }
    if let Some(dir) = &dir {
        builder = builder.mount("/", dir);
    }
    if lan {
        let t = token.clone().unwrap_or_else(|| {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
            format!("{:x}", nanos ^ (u128::from(std::process::id()) << 64))
        });
        println!("Changing requests need the token: X-Pincel-Token: {t}");
        token = Some(t);
        builder = builder.lan(true);
    }
    if let Some(t) = &token {
        builder = builder.token(t);
    }
    let server = builder.start().unwrap_or_else(|e| {
        eprintln!("could not start: {e}");
        std::process::exit(1)
    });
    for (n, v) in vars {
        server.set_var(&n, &v);
    }
    println!("Serving on port {}: http://localhost:{}/  (live service at /_pincel/)", server.addr().port(), server.addr().port());
    loop {
        // A native host would apply these to its canvas; here they just show what arrives.
        for update in server.take_updates() {
            println!("update: {update:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
}
