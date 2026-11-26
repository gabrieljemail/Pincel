# Testing

Pincel renders on the CPU, so a UI can be drawn, inspected and compared with no window and no GPU. The
`pincel_core::testing` module (and the tests under `src/pincel/rust/tests`) use that to make visual changes visible.

## Running

```powershell
cd src\pincel\rust
cargo test                          # everything
cargo test --test golden            # just the golden-image tests
cargo test --test states            # state styles
```

## Golden images

A **golden image** is a saved PNG of what a scene is supposed to look like. The test renders the scene again and compares
it to the PNG pixel by pixel, so an accidental visual change fails the test. Goldens live in
`src/pincel/rust/tests/golden/`.

```rust
use pincel_core::testing::Golden;

let golden = Golden::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"));
golden.check("settings_at_2x", canvas.draw());
```

- A missing golden **fails** the test; it is never created silently.
- To accept a change on purpose, re-run with `PINCEL_BLESS=1`. That **writes or replaces** the golden PNGs instead of
  comparing. Look at what changed in version control before committing.
- A failing check writes `tests/golden/_failed/<name>.actual.png` and `<name>.diff.png` (differing pixels in red over a
  faded copy of the render). The folder is git-ignored.

```powershell
$env:PINCEL_BLESS = 1; cargo test --test golden; Remove-Item Env:PINCEL_BLESS
```

### Tolerance

`Golden::tolerance` (default 2) is how far a color channel may differ, 0-255, before a pixel counts as different.
`Golden::allowed` (default 0.0005) is the fraction of pixels that may differ. Together they forgive rounding differences
between machines, such as an edge pixel of an antialiased curve, without letting a moved element through.
Fully transparent pixels compare equal whatever their color.

### The scenes

| Test | Covers |
| --- | --- |
| `page_at_1x`, `1_25x`, `1_5x`, `2x` | Text, a bordered rounded button, tiles and mono text at four scales |
| `page_at_1_5x_snapped_to_1x` | Integer snapping rounding down |
| `pixel_font_at_whole_scales` | Pixel-grid fonts at 1x and 2x |
| `hovered_and_pressed_state_styles_at_2x` | Hover and active rules: thicker border, radius, colors |

## Driving input

The helpers do what a host does each frame: set the mouse, then draw. Positions are in **physical** pixels, like a host's.

```rust
use pincel_core::testing::{move_mouse, press, release, click};
use pincel_core::input::BUTTON_LEFT;

move_mouse(&mut canvas, 50.0, 20.0);        // hover
press(&mut canvas, BUTTON_LEFT);            // hold
release(&mut canvas, BUTTON_LEFT);          // now the element's `interaction.clicked` is true for this frame
click(&mut canvas, 50.0, 20.0);             // the three above
```

Keys are set on `canvas.input.keyboard` (`events`, `text`, `modifiers`) before drawing. A held button stays held until
you `release` it, and a held button over an input is a drag, so release before typing.

For deterministic animation, use `canvas.set_time(seconds)` so transitions and smooth scrolling run on a clock you control.

## Other helpers

- `testing::to_png(&texture)` renders to PNG bytes (un-premultiplied, as viewers expect).
- `testing::compare(a, b, tolerance)` compares two RGBA buffers.
- `canvas.commands()` returns the draw commands of the last layout (logical pixels, before scrolling), for asserting on
  geometry, such as "the label did not move when the border grew".
- `canvas.draw_command_frame()` returns what an unmanaged renderer would receive: commands, glyph quads and atlas.

## What the tests cover

| File | Subject |
| --- | --- |
| `tests/scale.rs` | Logical/physical sizes, rounding, hit-testing and clicks at fractional scales, snapping, glyph quads vs. raster |
| `tests/states.rs` | State rules, specificity, both spellings, fades, paint-only vs. layout |
| `tests/cursor_and_shortcuts.rs` | Cursor resolution and inheritance, Ctrl/Cmd through a focused input |
| `tests/smooth_scroll.rs` | Wheel easing, touchpad exactness, hand-off, host overrides |
| `tests/golden.rs` | Pixels |
| `src/*.rs` (unit tests) | Fonts and weight matching, collections, text editing, parsing |

The collection tests build a small `.ttc` from the bundled fonts, so they need no files outside the repository. To check a
real collection, run the ignored test with its path:

```powershell
$env:PINCEL_TTC = "C:\Users\me\Downloads\Inter.ttc"
cargo test real_collection -- --ignored --nocapture
```

## Cross-language note

Golden images do not depend on the language that produced them. If the core is ever ported, rendering the same scenes and
comparing against these PNGs verifies the port.

## Testing an XML layout

A layout loads into a headless canvas like any tree, so it can be driven and compared the same way:

```rust
let mut canvas = Canvas::new();
canvas.width = 400;
canvas.height = 300;
canvas.load_xml(include_str!("page.xml"), std::path::Path::new("."))?;   // or load_xml_file
canvas.draw();
move_mouse(&mut canvas, 50.0, 20.0);                                      // hover states, cursors, transitions
let button = canvas.root.find("go").unwrap();
```

`tests/xml_and_states.rs` does this for states, display scale and fonts. A page's pixels can go in a golden image as
usual, and a layout with a mistake fails to load with every problem listed (`LoadError`), which a test can assert on.
