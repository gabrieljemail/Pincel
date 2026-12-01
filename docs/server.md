# The Pincel web server

An optional server, built into the Rust core behind the `server` feature (standard library only, no dependencies), so one program can
host several web services side by side:

- **Static files**: the browser build (`pincel.js`, `pincel.wasm`, a layout), or any other web app, each under its own URL prefix.
- **Live updates**: change a layout's variables, switch its stylesheet variant, or reload it, from another page, another machine or
  a script, and every open page and native program follows at once.
- **Proxying**: forward a prefix to another program's HTTP service, such as the
  [Volcano Companion](../../Volcano-WebApp/README.md) server, so it appears on the same address and port.
- **Your own handlers**: Rust closures that answer requests under a prefix.

It is not built unless asked for, so a game that doesn't use it carries none of it.

## Running it

```text
cd src/pincel/rust
cargo run --release --example pincel_serve --no-default-features --features server -- \
    --dir ../../../web --watch ../../../web --port 6767 \
    --mount /companion/=../../../../Volcano-WebApp/web --proxy /api/=127.0.0.1:8765 --lan
```

| Option | Does |
|---|---|
| `--dir <folder>` | serves the folder at `/` |
| `--port <n>` | the port (default 6767) |
| `--mount <prefix>=<folder>` | serves another folder under a prefix (`/companion/`); can be repeated |
| `--proxy <prefix>=<host:port>` | forwards a prefix to another HTTP server, with the prefix taken off; can be repeated |
| `--watch <path>` | a change to any file there tells open pages to reload (checked every 300 ms) |
| `--var name=value` | an initial variable; can be repeated |
| `--lan` | listens on every network adapter (a phone, another PC) and makes up a token for changing requests, which it prints |
| `--token <t>`, `--cors` | your own token; let pages from other origins use the live service |

Without `--lan` it only answers this PC. Updates it receives are printed; a native host would apply them to its canvas.

## From Rust

```rust
use pincel_core::server::{apply, Server};

let server = Server::builder()
    .port(6767)
    .mount("/companion/", "../Volcano-WebApp/web")   // more specific prefixes first
    .mount("/", "web")
    .proxy("/api/", "127.0.0.1:8765")
    .watch("web")
    .token("s3cret").lan(true)
    .start()?;
println!("http://{}/", server.addr());

server.set_var("score", "120");              // pages update; a native canvas gets it from take_updates
loop {
    for update in server.take_updates() {    // what pages or scripts changed through the live service
        apply(&mut canvas, &update)?;        // set_variable / set_variant / reload on your Canvas
    }
    // ... draw ...
}
```

`Server::builder()` also has `.handle(prefix, |request| Some(Response::text(200, "hi")))` for your own routes (return `None` to let the
next service try), `.cors(true)`, and `server.stop()`. Services are tried in the order they were added.

## The live service: `/_pincel/`

| Request | Does |
|---|---|
| `GET /_pincel/vars` | the variables set so far, as a JSON object |
| `POST /_pincel/vars` | sets variables from JSON (`{"score":"120","name":"Ana"}`, numbers and booleans too) or a form (`score=120&lives=3`) |
| `POST /_pincel/variant` | picks the stylesheet variant: the body is the name (`light`), or empty for each stylesheet's default |
| `POST /_pincel/reload` | every page loads its layout again |
| `GET /_pincel/events` | a [Server-Sent Events](https://developer.mozilla.org/docs/Web/API/Server-sent_events) stream |

The stream sends `event: vars` (`data:` a JSON object of what changed), `event: variant` and `event: reload`. A page that connects
first gets the current state, so a page opened late looks the same as the others.

```text
curl -X POST localhost:6767/_pincel/vars -d "score=120&lives=3"
curl -X POST localhost:6767/_pincel/variant -d light
curl -X POST localhost:6767/_pincel/reload
curl -N localhost:6767/_pincel/events
```

In a page, `Pincel.start(canvas, { live: true })` (or `data-live` on the canvas) connects to the server that served the page, or give
the address: `{ live: "http://192.168.1.20:6767" }`. Variables, variant changes and reloads are applied as they arrive, and a failed
one (a value the layout can't use) is logged and leaves the page as it was.

## Safety

- It listens on `127.0.0.1` unless you say `lan`. On a network, anything that can reach the port can read what is served, and
  anything that can change variables can change what the UI shows. Give it a token: changing requests (`POST`, `PUT`) then need the
  header `X-Pincel-Token: <token>` or `?token=`, and reading stays open.
- Static folders are served read-only and can't be escaped with `..`, `%2e%2e` or symlinks.
- Cross-origin use of the live service is off unless you turn `cors` on; with it on, a token is the only protection.
- It is a small server for development tools, previews and control panels on a trusted network, not a hardened public one: no TLS, no
  authentication beyond the token, requests up to 1 MB, one thread per connection.

## Limits

- Proxying forwards plain request/response HTTP. It does not carry WebSockets or streaming responses; it waits for the other server
  to finish, so a Server-Sent Events stream of another program can't go through it.
- There is no WebSocket service; live updates use Server-Sent Events, which every browser supports.
- The watcher polls modification times of files and folders up to six levels deep.
