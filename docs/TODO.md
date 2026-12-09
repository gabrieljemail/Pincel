# TODO

Planned work, roughly in the order intended. Done so far: [display scale](scale.md), [state styles](state-styles.md),
[weighted fonts and TrueType Collections](fonts.md), [cursors, shortcuts and smooth scrolling](input.md), and the
[headless test harness](testing.md), and the [XML layout loader](XML.md) (themes, variables, anchors,
opacity, animations, shadows, gradients, percentage and weighted sizes, min/max sizes).

## Next: layout and content (step 4)

- [x] **Min/max sizes.** `minWidth`, `maxWidth`, `minHeight`, `maxHeight` (see [XML.md](XML.md)).
- [x] **Flexible sizes.** Percentage and `fill` sizes, and `weight` (flex-grow) in stacks. Still open: shrink and basis.
- [ ] **Text fitting.** `white-space: nowrap`, `text-overflow: ellipsis`, and min-content sizing, so a button sizes to its
      label instead of wrapping.
- [ ] **SVG icons.** A new element or image type that rasterizes SVG at the current scale. A tint color applied at draw
      time (coverage-based, like glyphs) so one icon serves every state; untinted icons keep their own colors.
      Cache key includes the scale. Motivating case: Font Awesome icons.

## Effects, part 1 (step 5)

- [x] **Box shadows** (outer, as stacked translucent boxes) and **gradients** (linear, two colors). Still open: inner
      shadows, more than two gradient stops.
- [ ] **Renderer capability flags** (`Canvas::SetRendererCaps`). When the host does not declare support for an effect, the
      core bakes it into cached images (a 9-sliced blurred rounded-rect, tinted) drawn as ordinary `Image` commands, so
      the Vulkan and D3D11 backends get shadows with no renderer changes. Gradients on plain boxes can use per-vertex colors.
- [ ] **One `DrawData` version bump** covering scale (done), effects and, later, layers.

## Desktop behavior

- [ ] **Focus and keyboard navigation.** Tab / Shift+Tab order, `tabindex`, a `focus-visible` state, focus traps for
      modals, Enter / Space to activate buttons.
- [ ] **Overlays.** Layers for tooltips, popovers, dropdowns and modals with z-index, drawn outside parent clipping.
      (`Select` exists now but opens in place, pushing content down, until this lands; `Menu` needs it.)
- [ ] **Scrolling polish.** Scrollbars with auto-hide, overscroll, scroll anchoring. (Smooth wheel scrolling is done.)
- [ ] **Clipboard and drag-and-drop.** Images and files on the clipboard, drag in and out, a default context menu
      (Cut / Copy / Paste).
- [ ] **Inspector overlay.** Element picker with the box model, resolved style, active state bits, and computed vs.
      authored values.
- [ ] **Hot reload** of XML, styles and fonts, preserving state.
- [ ] **Debug draw.** Layout bounds, dirty rects, overdraw heatmap, atlas viewer, frame timing.

## Effects, part 2 (step 7)

- [ ] **Layers** (`PushLayer(effects)` / `PopLayer`) in the draw data, for **opacity groups** and **backdrop blur**.
      Needs offscreen passes in each renderer. The CPU rasterizer needs a fallback for each effect.

## Text and accessibility (step 7)

- [ ] **IME / composition.** Composition events, preedit text underlines, candidate-window positioning (CJK input).
- [ ] **Text shaping.** Ligatures, complex scripts, bidirectional text, grapheme-aware caret movement, emoji and color-glyph
      fallback. (Subpixel LCD antialiasing is in the software and managed renderers; hosts implement their own, see fonts.md.)
- [ ] **Selectable static text** (double / triple click selection on `Text`).
- [ ] **Accessibility.** An accessibility tree (for example with `accesskit`): roles, labels, focus, so UIA, NSAccessibility
      and AT-SPI work. Plan roles and labels early; retrofitting is painful.

## Layout and styling extras

- [ ] Grid layout, absolute and sticky positioning, `%` / `vw` / `rem` / `calc` units.
- [x] Variables (`$name`), theme rules and classes in XML. Still open: switching between dark and light themes, and
      following the OS theme and accent color.
- [x] An XML loader (`Canvas::LoadFrom`), described in [XML.md](XML.md). `SetStyle` and the XML attributes share state
      keys (`hover:border_width`), and `SetStyle` accepts every XML attribute.
- [ ] Custom title bars, window drag regions, native menu bar integration on macOS.

## Known limits to revisit

- [ ] **Paint-only changes still re-run layout.** Draw commands are produced by layout, so a hover that only changes a
      border or color relayouts the tree. A fast path that patches commands would make the paint-only rule also a
      cost rule.
- [ ] **Border widths are whole physical pixels**, so a 1px to 2px transition is one step instead of a fade.
- [ ] **One transition per element.** Per-property transitions (and durations) are not implemented. (Keyframe
      animations in XML can animate several properties with their own timing.)
- [ ] **More states and conditions:** `disabled`, `checked`, `selected`; media-style conditions like `dark:` or `scale>=2:`;
      conditional `font_style`, `font_family`, `text_shadow`.
- [ ] **Per-element integer snapping.** Snap is per canvas today. A snapped subtree inside a fractional canvas needs its
      own layout unit.
- [ ] **Variable fonts.** Only static faces are supported. Needs static instances or a different rasterizer
      (`swash` / `skrifa`); the face-lookup seam is ready.
- [ ] **Hover font-weight fading.** Weights pick the nearest static face, so they switch rather than fade.
- [ ] **High-resolution mice** report fractions of a notch, so smooth scrolling treats them like a touchpad (exact, not
      eased). An option to treat small steps as notches may be wanted.
- [ ] **Cursor shapes.** GLFW has no grab-hand or busy cursor; `Grab`/`Grabbing` show the move cursor and `Wait` the arrow.
      A custom cursor image path would fix it.
- [ ] **Per-property fade for foreground** when the base style has no foreground (it switches at once).

## Open decision

- [ ] **Rust core vs. C++.** The core is Rust behind a C ABI; keeping it for now. Decide before the effects, SVG,
      shaping and accessibility work, where the library choices (`resvg`, `rustybuzz`, `accesskit`) bind. Golden-image
      tests are language-neutral and would verify a port.

## Notes

- Make windows and elements resize smoothly as the window is resized (not too fast, just smooth).
- Add an option to enable and disable animations in the Volcano-Client Settings Graphics menu.
