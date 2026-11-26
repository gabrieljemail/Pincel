# Display scale

Pincel lays out in **logical pixels** and draws in **physical pixels**. The ratio is the canvas's *scale*: 2.0 on a
Retina display, 1.25 at "125%" on Windows, or either multiplied by your own UI scale setting.

```cpp
canvas->SetSize(framebufferWidth, framebufferHeight);   // physical pixels
canvas->SetScale(displayScale * guiScale);               // e.g. 1.25 * 1.0
canvas->SetInput(mouse, keyboard);                       // mouse position in physical pixels
```

Nothing else needs converting. The tree stays in logical pixels, so a 200x40 button is 200x40 at every scale.

## What is in which unit

| Logical pixels (the tree) | Physical pixels (the host) |
| --- | --- |
| `SetSize`, margins, padding, gap, border width, corner radius | `Canvas::SetSize` (the texture / framebuffer) |
| Font sizes | The mouse position given to `SetInput` |
| `Element::GetRect()` | `DrawData` / draw-command coordinates, clips, radii and borders |
| Scroll offsets, `Canvas::ContentHeight()` | `DrawData::width`, `DrawData::height` |
| `Canvas::GetLogicalSize()` | |

The canvas converts the mouse to logical pixels before hit-testing, so hover, clicks, drags, cursors and the
mouse wheel all work at any scale. The position you passed in is left unchanged.

## Using it from a host

If your canvas is your framebuffer, replace any `Units()`-style conversion helper with one call:

```cpp
canvas->SetScale(displayScale * userGuiScale);
```

`Pincel::Window` (the managed GLFW renderer) does this itself each frame from the window's content scale, so moving a
window to another monitor changes the scale. It adds:

```cpp
window->SetUiScale(1.5f);       // the user's own scale, multiplied with the display's
window->SetSnapScale(true);     // see below
window->Scale();                // physical pixels per logical pixel, as of the last frame
window->LogicalWidth();         // the size the element tree has to fit
window->Width();                // the texture size, in physical pixels
```

Element sizes that follow the window (such as a titlebar that fills the width) should use `LogicalWidth()`, not `Width()`.

### Unmanaged renderers

A renderer that draws `DrawData` (or the C draw-command list) needs **no change**. Layout runs in logical pixels and
the commands are converted to physical pixels afterwards, so every rectangle, clip, radius, border width and glyph quad
in the output is already in framebuffer pixels. `DrawData::scale` and `PincelDrawCmdList::scale` carry the scale
for information, such as sizing something of the host's own to match.

## How rounding works

Scaling a UI to a fractional scale must not leave gaps or overlaps between touching elements, so:

- **Rectangles are rounded edge by edge**, not size by size. Two boxes that touch in logical pixels share the same
  physical edge: 33 logical pixels at 1.5x is 49.5 physical, so one box ends and the next begins on the same pixel row.
- **Borders and text-shadow offsets never round down to nothing.** A 1px border at 0.5x is still 1 physical pixel.
- **Corner radii** are scaled and rounded.
- **Text** is rasterized at the real fractional size (`font size x scale`), not at a rounded size and stretched, so
  1.25x text is sharp. Glyphs land on whole physical pixels; see [Fonts](fonts.md#pixel-snapping-of-text).
- **Scrolling** is in logical pixels; the painted offset is the scroll position in physical pixels, rounded.

The canvas covers the whole texture: the logical size is `ceil(physical / scale)`, with a little slack so that 1100 at
1.1x is 1000 and not 1001.

## Integer snapping (pixel art)

Bitmap fonts and pixel art blur at fractional scales. `SetSnapScale(true)` rounds the **effective scale down** to a
whole number, never below 1:

| `SetScale` | Effective scale with snapping |
| --- | --- |
| 0.75 | 1 |
| 1.25, 1.5, 1.99 | 1 |
| 2.0, 2.75 | 2 |

The canvas still fills the whole texture, so at 1.5 you get a 1x UI with more room rather than a small UI in a margin.
`Canvas::GetScale()` returns the effective scale; `Canvas::GetLogicalSize()` the matching logical size.

Snapping is **per canvas**. A screen that mixes pixel art and smooth UI at different scales needs two canvases.
Images in a pixel-art screen should still use `SetImageFilter(ImageFilter::Nearest)`.

## Pixel fonts

A bitmap-style font should look like hard pixels at any size. Mark its family with the pixel grid it was designed on:

```cpp
SetFontPixelGrid(family, 10);   // drawn on a 10px grid; 0 goes back to smooth rendering
canvas->SetSnapScale(true);     // so the scale is a whole number too
```

Glyphs are rasterized once at the native size with every pixel fully on or fully off, then enlarged by a whole number
(`size / grid`, rounded down, at least 1) by copying pixels. Advances, kerning and line height are whole native pixels
times that number. Use font sizes that are multiples of the grid (10, 20, 30 for a 10px grid); other sizes round down
to the multiple below. At a non-integer scale the text still draws on the grid, but its spacing may differ slightly
from what layout measured, which is why snapping is recommended.

This is the equivalent of Dear ImGui's oversample of 1 with pixel snapping, taken further: the glyphs themselves are
never blurred, not only their positions.

## Changing the scale at run time

The scale can change on any frame. Layout, the glyph atlas and the whole texture are redone for the new scale
(`version` goes up and the whole texture is reported dirty). A scale that is not a positive number counts as 1.

## Rust

```rust
let mut canvas = Canvas::new();
canvas.width = 1920;          // physical
canvas.height = 1080;
canvas.scale = 1.5;           // logical size is 1280x720
canvas.snap_scale = false;
let texture = canvas.draw();  // physical pixels
```

`canvas.effective_scale()`, `logical_width()` and `logical_height()` are the derived values. `DrawCmd::scaled(scale)` is
the conversion applied to each layout command.

## Limits

- Border widths in the draw commands are whole physical pixels, so a border-width transition from 1px to 2px logical is
  a single step rather than a fade across intermediate pixels.
- There is no per-element snapping (an integer-scaled subtree inside a fractionally scaled canvas).

## In XML

Every size in an [XML layout](XML.md) is in logical pixels, and the scale is the host's: `Canvas::SetScale` is not something a
layout file sets, because a file describes the UI and the display decides how many pixels it takes. Percentages, `fill`,
docking and anchors to `screen` all use the logical size (`Canvas::GetLogicalSize()`), so a bar docked to the bottom of the
window stays there at 100%, 125% and 200%, and the per-corner radii, gradients and opacity in a layout scale with it.
