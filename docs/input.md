# Input

Per-element mouse cursors, platform keyboard conventions, and smooth mouse-wheel scrolling.

## Cursors

Any element can say what the mouse cursor should be over it.

```cpp
link.SetCursor(Cursor::Pointer);
handle.SetCursor(Cursor::ResizeHorizontal);
link.SetStyle("cursor", "pointer");          // names work too, CSS spellings included
panel.ResetCursor();                         // back to automatic
```

Each frame the host reads the result and applies it to its window:

```cpp
if (canvas->WantsMouse()) SetWindowCursor(canvas->GetCursor());   // otherwise the cursor is yours
```

`Pincel::Window` does this for you with GLFW's standard cursors.

### Rules

- **Inheritance.** An element with no cursor takes the cursor of what it is inside. A text label in a `Pointer` box
  is a pointer too. The **deepest** element under the mouse that sets one wins.
- **Automatic.** With nothing set anywhere, an `Input` shows the I-beam (`Cursor::Text`) and everything else the arrow.
- **Drags.** While a mouse button is held, the cursor stays that of the element the press began on, so dragging a
  resize handle off its edge keeps the resize cursor.
- **Over nothing**, or over an element with `pointer_events: None`, `WantsMouse()` is false and the cursor belongs to the host.
- A cursor cannot depend on a state (`hover:cursor` is an error); it already follows whatever is under the mouse.
- It works at any [display scale](scale.md).

### Cursor values

| Cursor | Names accepted in `SetStyle` |
| --- | --- |
| `Default` | `default`, `arrow`, `auto` |
| `Pointer` | `pointer`, `hand` |
| `Text` | `text`, `ibeam` |
| `Grab`, `Grabbing` | `grab`, `grabbing` |
| `NotAllowed` | `not-allowed`, `no-drop` |
| `Crosshair` | `crosshair` |
| `ResizeHorizontal` | `ew-resize`, `col-resize` |
| `ResizeVertical` | `ns-resize`, `row-resize` |
| `ResizeNwse`, `ResizeNesw` | `nwse-resize`, `nesw-resize` |
| `Move` | `move`, `all-scroll` |
| `Wait` | `wait`, `progress` |
| `Hidden` | `none`, `hidden` |

GLFW has no grab-hand or busy cursor, so the built-in window shows the move cursor for `Grab`/`Grabbing` and the arrow
for `Wait`. A host with its own cursor handling can show the real thing.

## Keyboard shortcuts across platforms

Text editing follows the platform's conventions. `Canvas::SetShortcutStyle` picks them:

| Style | When |
| --- | --- |
| `Auto` (default) | Mac conventions on macOS, standard ones everywhere else |
| `Standard` | Windows and Linux |
| `Mac` | macOS |

| Action | Standard | Mac |
| --- | --- | --- |
| Select all, copy, cut, paste | Ctrl+A / C / X / V | Cmd+A / C / X / V |
| Move by word | Ctrl+Left / Right | Option+Left / Right |
| Delete a word | Ctrl+Backspace / Delete | Option+Backspace / Delete |
| Start / end of line | Home / End | Cmd+Left / Right |
| Start / end of text | Ctrl+Home / End | Cmd+Up / Down, and Home / End |
| Delete to start of line | | Cmd+Backspace |
| Extend selection | add Shift to any movement | add Shift to any movement |

With the Mac style, Ctrl does none of these and Cmd does nothing on the standard style (the Windows key is not a
command key).

The **primary modifier** is what these are built on: `Keyboard::primary()` is Cmd with the Mac style and Ctrl otherwise.
Use it in your own shortcuts for the same behavior.

### What the host must report

The Cmd key is reported as `Modifier::Super` in `KeyboardInput::modifiers`. GLFW does this on macOS, and `Pincel::Window`
already forwards it. A host with its own input code must set it.

### Testing a Mac's shortcuts without a Mac

```cpp
canvas->SetShortcutStyle(ShortcutStyle::Mac);
window->SetControlAsSuper(true);     // Ctrl is reported as Cmd, and not as Ctrl
```

Now Ctrl+C copies the way Cmd+C does on a Mac, and Ctrl+Left goes to the start of the line. The [showcase](showcase.md)
has buttons for both.

## Smooth scrolling

The mouse wheel can ease to its destination instead of jumping a notch at a time.

```cpp
canvas->SetSmoothScroll(true, 0.18f);    // enabled, and about how long a glide takes
```

`Pincel::Window` turns it on by default (`WindowOptions::smoothScroll`); a bare `Canvas` leaves it off so existing hosts
behave as before until they opt in.

### Wheel versus touchpad

A mouse wheel reports whole notches (+/-1.0). A touchpad reports small fractions of a notch. Pincel eases only
the former:

- **Whole notches** are added to where the scroll is *heading* and eased toward it. Quick notches pile up into one smooth
  movement, and scrolling the other way mid-glide turns around from the destination, not from the current position.
- **Fractions** move the page exactly as far as the fingers, at once. They also cancel a glide that was under way.
  A touchpad is never delayed.

Some high-resolution mice report fractions and so move at once, without easing.

### Behavior

- It applies to the page and to scrolling elements (`Overflow::Scroll`) alike.
- Wheel hand-off uses the destination: a list that is *heading for* its end passes the next notch to the page or to
  the host immediately, even before it has arrived.
- `Canvas::IsAnimating()` is true while a glide runs, so a host that draws only on change keeps drawing.
- If the host sets the scroll itself (`SetScroll`, `Element::SetScroll`), that wins and the glide stops. The glide can
  never carry the scroll past the end if the content shrinks.
- Scroll positions are logical pixels at any [scale](scale.md); `SetScrollStep` is the pixels per notch.
- The glide is time-based (it uses the canvas clock, `SetTime`), so it takes the same time at any frame rate.

### Rust

```rust
canvas.smooth_scroll = true;
canvas.smooth_scroll_time = 0.18;   // seconds to cover all but 2% of the distance
```

`Element::scroll_by_smooth` and `glide_scroll` are the per-element pieces.

## In XML

`cursor="pointer"` (or any cursor name from the table above, in any spelling) sets an element's cursor, `cursor="auto"` goes
back to the automatic one, and `pointerEvents="none"` lets the mouse through. Hover, focus and pressed looks are written as
[state keys](state-styles.md#in-xml). See [XML layouts](XML.md).
