# Pincel in the browser

Pincel's engine builds to WebAssembly, so the same XML layouts, animations, states, responsive rules and triggers run in a
web page. The page gets a `<canvas>`; Pincel rasterizes into it on the CPU, exactly as it does into a texture on the
desktop, so pictures match.

## Build

```powershell
rustup target add wasm32-unknown-unknown      # once
powershell .\scripts\build_web.ps1            # makes web\pincel.wasm and runs the node smoke test
```

or by hand, from `src/pincel/rust`:

```text
cargo rustc --release --lib --crate-type cdylib --target wasm32-unknown-unknown --no-default-features --features web
```

The file is about 4.7 MB (the built-in Lato and JetBrains Mono fonts are inside; it compresses to around a third of that
with gzip or brotli, which any static host does).

## The page

`web/` has everything: `pincel.js` (the glue), `pincel.wasm` (after you build it) and `index.html`:

```html
<canvas id="ui" data-layout="layout.xml"></canvas>
<script type="module">
  import { Pincel } from "./pincel.js";
  const ui = await Pincel.start(document.getElementById("ui"));
  ui.on("play", (element) => startGame());      // `emit(play)` in a layout trigger
</script>
```

`data-layout` is the page's *default layout*. Browsers won't load files from `file://`, so serve the folder
(`python -m http.server`, or any static host).

| Call | Does |
|---|---|
| `Pincel.start(canvas, { wasm, layout, fit })` | loads the engine and the layout, starts drawing. `layout` is a URL, or XML text starting with `<`; `fit` is `"parent"` (default), `"window"` or `"none"` |
| `ui.load(urlOrXml)` | replaces the UI; throws with every mistake (line:column: message) and keeps the old picture |
| `ui.setVar(name, value)`, `ui.setVars({...})` | gives layout variables values (`$score`); they win over the layout's `<Var>`s and load the layout again, all or nothing |
| `ui.setVariant("light")` | picks the variant of every `<Stylesheet>` (`null` for each one's default) |
| `ui.reload()` | loads the layout again, fetching its files again |
| `ui.connect(url)` | listens to a Pincel server for live updates (below); `live: true` in `start` does it for you |
| `ui.addImage(name, urlOrBlob)` | gives the engine an image under `name`, for `<Image src="name">` (see below) |
| `ui.set(id, name, value)` | `Set("opacity", "0.5")` on the element with that id |
| `ui.on(name, (element) => ...)` | a layout's `emit(name)` arrives here; `"*"` gets every one as `(element, name)` |
| `ui.stop()` | stops the loop and removes the listeners |

Mouse, touch (pointer events), wheel and keyboard are forwarded, the cursor follows the layout's `cursor`, and the canvas is
drawn at the device pixel ratio so text stays sharp on high-DPI screens. Responsive states (`compact:`, `expanded:`...)
follow the canvas's size, so a layout reflows when the window does.

The `web/` folder's `index.html` is the **component showcase**: every component of the [library](components.md) and its variants, by group, with a light/dark switch, running on this build. Serve the folder and open it.

## Included files and stylesheets

`<Include src>` and `<Stylesheet src>` work in the browser too: when `ui.load()` loads a layout, `pincel.js` finds every file it includes
(and what those include, recursively), fetches them next to the layout, and hands their text to the engine, which includes them as
on the desktop. A file that can't be fetched makes `ui.load()` throw, naming it. The designer's web export copies the layout's
included files and stylesheets too. See [Including files, stylesheets and live variables](XML.md#including-files-stylesheets-and-live-variables).

## Live updates

With `Pincel.start(canvas, { live: true })` (or `data-live` on the canvas), the page listens to a [Pincel server](server.md) at its own
address, or `{ live: "http://host:6767" }` for another. Variables, stylesheet variants and reloads sent to the server (`POST
/_pincel/vars`, `/variant`, `/reload`, or editing a watched file) are applied as they arrive, in every open page at once:

```text
cargo run --release --example pincel_serve --no-default-features --features server -- --dir ../../../web --watch ../../../web
curl -X POST localhost:6767/_pincel/vars -d "score=120"
```

Opening any page with `?live` in its address (`http://localhost:6767/?live`) turns live updates on too. The Layout Designer's
`tools/serve_web.ps1 -Live` starts this server for a layout and opens that address.

## Resizing

The canvas follows its box. Setting a canvas's size clears it, so `pincel.js` draws the new size in the same step, before the browser
paints, and only when the size or pixel ratio really changed; dragging a window edge doesn't flash or jitter. If you hand the canvas
a box of your own, give it a CSS size (`width: 100%; height: 100%`) and let `fit` match (`"parent"`, the default, `"window"` or `"none"`).

## Images

`<Image src="pics/logo.png"/>` works in the browser, with the image kept as a separate file next to the page. The engine has no
file system, so the page does the reading: when `ui.load()` loads a layout, `pincel.js` finds every `src` in it, fetches each one
(relative to the layout's URL), lets the **browser decode it**, and registers the pixels with the engine under the name the layout
uses. Then the layout loads. So anything the browser can show works: PNG, JPEG, WebP, GIF (first frame), AVIF and SVG.

- Keep the files where the layout expects them: `src` is a URL relative to the layout, so `pics/logo.png` is
  `pics/logo.png` beside `layout.xml`. The designer's web export copies every image the layout uses and keeps these paths.
- A `src` that can't be fetched or decoded makes `ui.load()` throw, listing the images that failed, and the old picture stays.
- A `src` written with a variable (`$logo`) can't be found by the page; register it yourself with
  `await ui.addImage("pics/logo.png", "pics/logo.png")` before loading.
- In Rust, `pincel_core::element::register_image(name, image)` is the same hook: a registered name wins over a file of that name.

## Limits

- Copy and paste inside a text field use Pincel's own clipboard, not the browser's.
- No system fonts: the built-in two, and any family you register (not exposed to the page yet).
- Images from another site need that site to allow cross-origin reads (CORS), because the browser won't give the page their pixels otherwise. Images served from the page's own folder are fine.
- An animated GIF shows its first frame.
- The engine draws on the CPU in one thread; a very large canvas redraws only what changed, as on the desktop.

## Exporting from the designer

The Pincel layout designer has an **Export → Web page (HTML + Wasm)** command that writes `index.html`, `layout.xml`,
`pincel.js` and `pincel.wasm` into a folder of your choice, ready to serve.

## Entry points

`pincel.js` is the only caller of the `pincel_web_*` functions in `src/pincel/rust/src/web.rs` (about twenty plain functions,
documented there), so another host language can drive the same module.
