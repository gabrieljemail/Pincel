# Stylesheet design

Status: **proposal**. The current XML stylesheet syntax works today (see [XML.md](XML.md#variables-themes-and-classes)).
The `<Style>` block syntax below is not parsed yet. It compiles to the same resolved rule table as the current
syntax, so it adds a parser and no new runtime.

## Goals

- Styling that a web team can read without learning Pincel first, but without CSS's full cost.
- Everything that can be resolved at load time is resolved at load time. The runtime only looks up a resolved style.
- Typed values. A bad colour, length or unit is an error where it is written, not a surprise during drawing.
- One file format. Layouts and stylesheets are both XML.

## Current cascade

Today, for each element, the rules apply in this order. Later rules override earlier ones:

1. `<Defaults>`
2. Tag rules, for example `<Button … />` inside a `<Theme>`
3. Classes, in the order the element lists them (`classes="a b"` applies `a`, then `b`)
4. The element's own attributes

State rules (`hover`, `active`, `focus`, `pressed`) beat non-state rules. Text properties (`foreground`,
`fontFamily`, `fontSize`, `fontWeight`, `fontStyle`, `textShadow`, `textAlign`) inherit. Boxes, backgrounds,
borders and padding do not.

## Proposed `<Style>` syntax

```text
Canvas {
    [Stack, List](directDescendant) {
        gap: 8
        cornerRadius: 12
        background: $surfaceHigh
        foreground: $onSurface
        fontSize: 1fs

        & (hover) {
            background: $stateHover
        }
    }
}
```

### Selectors

- A selector names an element type, or a group of them in `[ ]`. `[Stack, List]` matches either type.
  Groups are `:is()` in CSS, so a group adds no specificity of its own.
- A block nested under `Canvas` applies to the elements under the root. Without a flag, a rule matches any
  descendant of that scope. The flag `(directDescendant)` narrows it to direct children only.
- Subtypes match their base. `Stack` matches a `List`, because a `List` is a `Stack` underneath (see
  [XML.md, element types](XML.md#element-types)).
- `Canvas > Button > List` does not match `[Stack, List](directDescendant)`, because `List` is not a direct child of
  `Canvas`.

### States

A state is a block: `& (hover) { … }`. `&` means the enclosing selector. Several flags can combine,
`& (hover, focus)`, and that means either state is true. The state stays attached to the block it modifies. The
alternative, a separate selector with a `hover` flag, makes the scope unclear.

### Flags

A flag is a predicate on the element. In the stylesheet, a flag compiles to a test:

| Flag | Meaning |
| --- | --- |
| `hover` | `hover: true`: the element is hovered |
| `classes: 'foo'` | the element's classes contain `foo` |
| `classes: ['foo', 'bar']` | the element's classes contain each name |
| `classes!: 'foo'` | the element's class list is exactly `foo` |
| `!classes: 'foo'` | the element's classes do not contain `foo` |
| `style.gap: 8` | a resolved property has this value. Tests run after the cascade. |
| `directDescendant` | the element is a direct child of the scope |

`style.*` tests run after the cascade. That lets a rule match on the result of other rules, which CSS does not allow.

### Variables

- `$name` is the authoring form, and it is the one used in layouts today.
- `var(--name)` is an alias that resolves to the same token. It exists so web developers can write it as they expect.

### Units

- `px` is implied. `10` means 10 pixels.
- `fs` is `rem`: a multiple of the root font size. It is not `em`, so it does not depend on the element's own font size.
- Stylesheets do not use percent. Percent stays for code and inline styles, where a progress bar's width really does
  depend on the parent's resolved value during layout.
- No decimals for now. `fs` values are whole numbers, stored in `i16`. If decimals are needed later, store them as
  fixed-point hundredths (`125` is `1.25fs`).

### Root font size

The root font size is a load-time input, filled from the system. If it changes (for example, the user changes the
display scale), the whole stylesheet reruns. Nothing else depends on layout. A display-scale change can happen several
times a minute when a window is dragged between monitors. So the stylesheet should rerun only when the resolved root
size actually changes, not on every scale event. This needs measuring once the stylesheet is large.

## Web developer aliases

A web team's first theme should work with as few changes as possible. These aliases map onto the same resolved table:

- `:hover`, `:active`, `:focus` are accepted as aliases for the prefix form `hover:`, `active:`, `focus:`.
- `@media (max-width: …)` is accepted as an alias for the breakpoint states `compact:`, `medium:`, `expanded:`.
- `var(--name)` is accepted as an alias for `$name`.
- A `<Class selector="…">` form lets `button` and `.btn` be written as rules.

## Precedence

Precedence is by order, not by specificity. Within the cascade, the later rule wins, and state rules win over
non-state rules. `[ ]` groups and flags do not add weight. This is simpler than CSS, and it means a rule's position
in the file decides the result.

## Performance rules

These come from the goal that everything resolvable is resolved at load:

1. **Typed tokens.** Colours, lengths, radii and shadows are parsed once, at load, into typed values.
2. **A fixed cascade, run once.** Each element gets a resolved style at load. There is no selector matching at draw time.
3. **State layers as a token.** Hover and pressed are an overlay colour derived from the container's "on" colour, as in
   Material 3. A component does not write `hover:background` for every state, and a transparent base can be used
   without a fade from the default colour. This was the cause of the black hover bug in `luna.xml`.
4. **One table per variant.** Switching light and dark rebuilds one table. The runtime only indexes it.
5. **Measure the re-cascade.** A variant switch or display-scale change reruns the whole stylesheet and layout today.
   Measure the cost before optimising it.

## Open questions

- **Dark and light variants.** The syntax for a variant that changes tokens needs writing. Today it is
  `<Stylesheet variant default>` with `<Variant>` blocks in XML.
- **Measuring the re-cascade cost** on a large stylesheet at 144 Hz, and whether rerunning only on a changed
  root size is enough.
- **The parser.** The `<Style>` block is not written yet. Its error messages should match the current XML loader's
  (`line`, `column`, the offending text).

## What is not decided

- Animations in the stylesheet. Keyframes stay in `<Animation>` for now.
- Whether `<Style>` can be mixed with the XML `<Theme>` form in the same file.
