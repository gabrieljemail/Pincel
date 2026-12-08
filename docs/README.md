# Pincel documentation

Pincel is a retained-mode UI engine: you build a tree of elements, give the canvas the frame's input, and draw. These
pages document the desktop-application features added on top of the core.

| Page | What it covers |
| --- | --- |
| [XML layouts](XML.md) | Describe a whole UI in a file: themes, variables, anchors and docking, opacity, animations, shadows, gradients, states, and what a visual editor needs |
| [Web (WebAssembly)](web.md) | Build Pincel for the browser: `pincel.wasm`, the `pincel.js` loader, an HTML page, and the hooks a page can listen to |
| [CodeHS (via jsDelivr)](codehs.md) | Load Pincel from a GitHub release through jsDelivr and drive it from a CodeHS program (not yet verified in CodeHS) |
| [Components](components.md) | A library of ready-made components after JiniesLuna (buttons, chips, cards, lists, fields, navigation, feedback, dialogs and sheets...), light and dark themes, and the showcase page that shows them all |
| [Web server](server.md) | The optional Rust server: static folders, live variable updates over Server-Sent Events, proxying other web apps (the Volcano Companion), your own handlers |
| [Display scale](scale.md) | DPI and Retina support: logical vs. physical pixels, fractional scales, integer snapping, pixel fonts |
| [State styles](state-styles.md) | `hover:`, `active:` and `focus:` rules on any property, with transitions |
| [Fonts](fonts.md) | Weights 100-900, TrueType Collections such as `Inter.ttc`, pixel fonts, text pixel snapping |
| [Input](input.md) | Per-element cursors, platform shortcuts (Ctrl vs. Cmd), smooth mouse-wheel scrolling |
| [Testing](testing.md) | Headless rendering, golden-image tests, driving input from tests (and `tests/xml_and_states.rs` for where XML meets state styles) |
| [Showcase app](showcase.md) | A window for trying all of the above by hand |
| [TODO](TODO.md) | Planned features and known limits |

## Conventions

- **Logical pixels** are the units of the element tree: sizes, margins, font sizes, scroll offsets and element rects.
  **Physical pixels** are the units of the framebuffer, the mouse position the host passes in, and the draw data.
  See [Display scale](scale.md).
- Examples are C++ unless marked Rust. The C++ API wraps a C ABI (`ffi.h`) implemented in Rust; every C++ call named
  here has a `pincel_*` C function, and the Rust core can also be used directly as the `pincel_core` crate.
- The C ABI version (`PINCEL_ABI_VERSION`) is **13**. Hosts must be rebuilt against the matching headers;
  `Pincel::Init()` refuses a mismatched library.

## Running the tests

```powershell
cd src\pincel\rust
cargo test
```

The C++ side builds with `ninja` from the repository root (see `CMakeLists.txt`).
