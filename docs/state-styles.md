# State styles

A style property can be made conditional on what the user is doing to the element. `hover:border_width = 3` changes the
border only while the cursor is over it, and fades there with the element's transition.

```cpp
button.SetBorder(1, Color::Hex("#9ac8ff"));
button.SetTransition(0.15f);

button.SetStyle("hover:border_width", "3");
button.SetStyle("hover:background", "#2282ed");
button.SetStyle("active:background", "#00498f");
button.SetStyle("focus:border_color", "#ffffff");
```

## States

| State | True while |
| --- | --- |
| `hover` | The cursor is over the element, or over something inside it |
| `active` (also `pressed`) | The left button is down and the press began on the element |
| `focus` | The element has keyboard focus |

States can be combined: `hover:active:background` applies only while both are true.

## Keys

`SetStyle(key, value)` takes a property, optionally with states, in **any order**:

```text
hover:border_width        border_width:hover        <- both spellings mean the same thing
hover:focus:padding:top   padding:top:hover:focus
```

- Whatever part is a state name is a state; the first other part is the property; one more may be a side.
- Property names ignore case, dashes and underscores: `border_width`, `border-width` and `borderWidth` are the same.
- With no state, the key sets the element's normal style (`SetStyle("padding", "8 12")`).
- The value `unset` removes the property from that state's rule (or, with no state, puts it back to its default).
- `SetStyle` returns `false` and sets `Pincel::LastError()` for an unknown property, state or bad value, and
  changes nothing.

The older spelling `background:hover` is kept on purpose; the XML-style `prop:key` form is shared with side keys such as
`margin:top`.

## Properties

| Property | Aliases | Value | Kind |
| --- | --- | --- | --- |
| `background` | | color | paint-only |
| `border_color` | | color | paint-only |
| `foreground` | `color` | color | paint-only |
| `corner_radius` | `radius`, `border_radius` | pixels | paint-only |
| `border_width` | `border_size` | 1-4 lengths, or a side | paint-only |
| `padding` | | 1-4 lengths, or a side | layout |
| `margin` | | 1-4 lengths, or a side | layout |
| `gap` | | pixels | layout |
| `width`, `height` | | pixels (0 is auto) | layout |
| `font_size` | | pixels | layout |
| `font_weight` | | 1-1000 | layout |
| `opacity` | | 0 to 1, or a percentage | paint-only |
| `translate_x`, `translate_y` | `translateX`, `translateY` | pixels (may be fractional or negative) | paint-only |
| `scale` | | factor above 0 (`1.05` or `105%`) | paint-only |
| `shadow`, `gradient` | | as in [XML](XML.md); `none` removes one | paint-only, switches (doesn't fade) |
| `text_align` | `textAlign` | left, center, right | layout, switches |
| `cursor` | | cursor name (no states) | see [Input](input.md#cursors) |

**Colors:** `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`, `rgba(r, g, b, a)` or `transparent`.

**Lengths:** whole pixels, with an optional `px`. Spacing properties take CSS shorthand:

| Value | Meaning |
| --- | --- |
| `8` | all four sides |
| `8 12` | vertical, horizontal |
| `8 12 4` | top, horizontal, bottom |
| `8 12 4 2` | top, right, bottom, left |

A single side is picked with `padding:top`, `:right`, `:bottom`, `:left`, `:x`, `:y` or `:base` (all).

## In XML

The same keys work as attributes in an [XML layout](XML.md#states), in either order, with any spelling of the property:

```xml
<Button background="#0060cb" transition="0.15s"
        hover:background="#2282ed" active:background="#00498f"
        borderWidth:hover="3" hover:opacity="0.9" hover:translateY="-1"/>
```

`SetStyle` and the XML loader share one parser: a key the XML attribute table doesn't list (such as `hover:opacity`) is
handled by the state-style system, and `SetStyle` accepts every XML attribute (`shadow`, `anchor:left`, `animation`...) when
no state is involved. Opacity and translation come from the XML work: they fade with the transition like the other
numbers, never relayout anything, and shadows, gradients and anchors have no states yet.

## Which rule wins

Each frame the element works out which states it is in and applies the matching rules **from least to most specific**:

1. The element's own style (including the built-in `hover_background` / `pressed_background` of a `Button`).
2. Rules needing one state, in the order they were first set.
3. Rules needing two states, then three.

So a rule that needs both `hover` and `active` beats one that needs only `hover`, and among rules with the same number
of states, the one set later wins. Setting the same state combination again updates its rule rather than adding one.

## Paint-only and layout properties

This split is a rule, not an accident:

- **Paint-only** properties change what is drawn but never where anything is. A border is always drawn **inside** the
  border box, over the padding, and layout **always uses the normal (unconditional) border width** to place content.
  A button whose border goes from 1px to 3px on hover gets a thicker frame, and nothing moves: not the box, not the
  label, not the content height. The corner radius, colors and text color are likewise purely visual.
- **Layout** properties change geometry. While they change, the tree is laid out again and everything around the
  element can move. They are allowed because sometimes that is the point (a list item that expands on hover) but
  they cost a layout.

`width` and `height` change at once. Everything else numeric fades.

## Transitions

Colors and numbers move toward their new values over the element's `transition` (`SetTransition(seconds, easing)`).
With a duration of 0 (the default for elements you create) the change is immediate. Changing state halfway through
a fade starts from what is showing, so nothing jumps. `Canvas::IsAnimating()` is true while anything is moving, so a host
that only draws on change should keep drawing.

Notes:

- `Button` elements are created with a short transition and built-in hover and pressed backgrounds. Set the
  transition's duration to 0 (and clear `SetHoverBackground`/`SetPressedBackground`) to see state changes without a fade
  or the built-in colors.
- One transition applies to all properties of an element. Per-property transitions are not implemented.
- A hover `foreground` fades only if the element also has a normal `foreground`; otherwise the text color switches at once.
- A fade of border width passes through whole logical pixels, so a 1px to 2px change is one step.

## Rust

```rust
use pincel_core::state_style::{rule_mut, StateMask};

el.set_style("hover:border_width", "3")?;        // text, like the C++ SetStyle

// Or directly:
let rule = rule_mut(&mut el.state_styles, StateMask::HOVER);
rule.background = Some(Color { r: 0, g: 96, b: 203, a: 1.0 });
```

`Element::state_styles` holds the rules, `Element::state_mask()` the current states, and `Element::painted_border()`
the border widths being drawn. See `src/state_style.rs`.

## How it works

Each frame, `Element::advance` resolves the target values for the current state and eases toward them. Before layout the
canvas swaps each element's resolved layout style in for its own, runs layout, and puts the authored style back, so
`el.style` is never left modified and always reads as what you set. The border width is deliberately left out of the
swap and drawn from the resolved value instead; that is what keeps it paint-only.

A paint-only change still re-runs layout (draw commands are produced by layout), so the rule is about geometry, not
about cost.

## Not supported yet

- `disabled`, `checked`, `selected` and `focus-visible` states (they need element features that do not exist yet).
- Media-style conditions such as `dark:` or `scale>=2:`.
- Conditional `font_style`, `font_family` and `text_shadow`.
