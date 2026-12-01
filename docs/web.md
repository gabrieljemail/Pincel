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
| `ui.set(id, name, value)` | `Set("opacity", "0.5")` on the element with that id |
| `ui.on(name, (element) => ...)` | a layout's `emit(name)` arrives here; `"*"` gets every one as `(element, name)` |
| `ui.stop()` | stops the loop and removes the listeners |

Mouse, touch (pointer events), wheel and keyboard are forwarded, the cursor follows the layout's `cursor`, and the canvas is
drawn at the device pixel ratio so text stays sharp on high-DPI screens. Responsive states (`compact:`, `expanded:`...)
follow the canvas's size, so a layout reflows when the window does.

## Limits

- Copy and paste inside a text field use Pincel's own clipboard, not the browser's.
- No system fonts: the built-in two, and any family you register (not exposed to the page yet).
- Images in a layout (`<Image src>`) can't be loaded from files in the browser yet; use a layout without them.
- The engine draws on the CPU in one thread; a very large canvas redraws only what changed, as on the desktop.

## Exporting from the designer

The Pincel layout designer has an **Export → Web page (HTML + Wasm)** command that writes `index.html`, `layout.xml`,
`pincel.js` and `pincel.wasm` into a folder of your choice, ready to serve.

## Entry points

`pincel.js` is the only caller of the `pincel_web_*` functions in `src/pincel/rust/src/web.rs` (about twenty plain functions,
documented there), so another host language can drive the same module.
