# Pincel XML layouts

This document describes everything an XML layout file can say, how Pincel reads it, and how each setting behaves.
It is written for two readers: people writing layouts by hand, and the **visual editor** that will produce them, which
is why the last part ([Building a visual editor](#building-a-visual-editor)) collects what a tool needs to know.

The attribute reference in the middle of this file is generated from the table the loader itself uses, and a test
fails if the two disagree, so it can be trusted.

- [Quick start](#quick-start)
- [Loading a layout](#loading-a-layout)
- [Elements](#elements)
- [Values](#values)
- [Variables, themes and classes](#variables-themes-and-classes)
- [Including files, stylesheets and live variables](#including-files-stylesheets-and-live-variables)
  - [Include](#include) · [Stylesheets and themes](#stylesheets-and-themes) · [Variables from the host](#variables-from-the-host)
- [Attribute reference](#attribute-reference)
- [How layout works](#how-layout-works)
- [Attaching elements: anchors, insets and docking](#attaching-elements-anchors-insets-and-docking)
- [Opacity, movement and effects](#opacity-movement-and-effects)
- [States](#states)
  - [Responsive layouts](#responsive-layouts)
  - [Triggers](#triggers)
- [Animation](#animation)
  - [Transitions](#transitions) and [easings](#transitions)
  - [Keyframe animations](#keyframe-animations)
- [Errors](#errors)
- [Performance](#performance)
- [Setting things from code](#setting-things-from-code)
- [Building a visual editor](#building-a-visual-editor)
- [Coming from Android or CSS](#coming-from-android-or-css)
- [Limits and what is not here yet](#limits-and-what-is-not-here-yet)

## Quick start

```xml
<?xml version="1.0" encoding="UTF-8"?>
<Canvas background="#14161a" foreground="#e8eaed">
	<Var name="accent" value="#3b82f6"/>

	<Animation name="rise" duration="0.5s" easing="ease-out" fill="both">
		<Keyframe at="from" opacity="0" translateY="20"/>
		<Keyframe at="to" opacity="1" translateY="0"/>
	</Animation>

	<Theme>
		<Button background="$accent" background:hover="#60a5fa" cornerRadius="8" padding="8 14" transition="0.12s ease-out"/>
		<Class name="card" background="#1f2329" cornerRadius="12" padding="16" shadow="0 8 20 0 #00000099"/>
	</Theme>

	<Stack padding="20" gap="12" compact:padding="10">
		<Stack classes="card" width="260" animation="rise">
			<Text fontSize="20" fontWeight="bold">Hello, World!</Text>
			<Text foreground="#8b93a1">This page was made with XML and Pincel.</Text>
			<!-- hover grows it, and a click tells the program (canvas->PollEvent() gets "go") -->
			<Button id="go" on:hover="set(scale=1.05)" on:leave="set(scale=1)" on:click="emit(go)"><Text>Go</Text></Button>
			<!-- A badge attached to the card's top-right corner. -->
			<Stack width="22" height="22" cornerRadius="11" background="#ef4444"
			       anchor:right="parent.right" anchor:top="parent.top" margin="6"/>
		</Stack>
	</Stack>

	<!-- A bar docked to the bottom border of the window. -->
	<Row position="fixed" dock="bottom horizontal" height="40" padding="0 16" background="#0b0d10"/>
</Canvas>
```

A full example that exercises most features is in `src/pincel/rust/examples/layouts/showcase.xml`. Render any layout
to a PNG, with no window, using:

```text
cargo run --example xml_demo --no-default-features -- layouts/showcase.xml out.png 640 480 0.4
```

(The last number is the time in seconds to draw animations at.)

## Loading a layout

| Language | Call |
|---|---|
| C++ | `canvas->LoadFrom("pages/index.xml")` or `canvas->LoadFromString(xml, baseDir)`; both return `false` on failure and put the mistakes in `Pincel::LastError()` |
| Rust | `canvas.load_xml(&xml, base_dir)` or `canvas.load_xml_file(path)`; both return `Result<(), LoadError>` |
| C | `pincel_canvas_load_xml(canvas, bytes, len, base_dir)` or `pincel_canvas_load_xml_file(canvas, path)`; the mistakes are in `pincel_last_error()` |

What loading does:

- **It replaces everything.** The canvas's elements are removed and the file's are put in their place, so handles
  (`Element`) to the old ones become invalid. Look elements up again with `canvas->Find("id")`.
- **It is all or nothing.** If the file has any mistake, nothing in the canvas changes and *every* mistake is
  reported with its line and column (see [Errors](#errors)). A layout that is being edited can therefore be reloaded
  on every keystroke: a broken moment just keeps the last good picture.
- **It keeps what the file doesn't say.** The canvas's `background` is changed only if `<Canvas>` has a
  `background`, and the canvas size, scroll position and clipboard are never touched. Animations the file defines
  are also registered by name for the rest of the program.
- **Images are found relative to the file** (`LoadFrom`) or the `baseDir` you give (`LoadFromString`).

A file whose root is not `<Canvas>` is one element; it is added to the canvas as it is.

**A default layout.** A host declares which file is the canvas's default once, and loads it without repeating the path:

| Language | Call |
|---|---|
| C++ | `canvas->SetDefaultLayout("ui/home.xml")`, then `canvas->LoadDefault()` |
| Rust | `canvas.set_default_layout(path)`, then `canvas.load_default_layout()` |
| C | `pincel_canvas_set_default_layout(canvas, path)`, then `pincel_canvas_load_default_layout(canvas)` |

Loading it fails like any load (and says so when none was declared). The web export (`pincel.js`) loads its default from the page's
`data-layout`, and the designer app's workspace has a default layout too.

## Elements

| Element | Holds | What it is |
|---|---|---|
| `<Canvas>` | elements, and definitions | The root of a file. Its attributes style the canvas: `background` is the canvas's own color (it is not drawn by the root), and everything else (`foreground`, `fontSize`, `padding`, `gap`, ...) goes on the root stack, so text attributes are inherited by every element. |
| `<Stack>` | elements | A container that lays children out one after another, vertically by default. `orientation="horizontal"` puts them side by side. |
| `<Row>` | elements | A Stack that is horizontal by default. |
| `<Column>` | elements | Another name for a vertical Stack. |
| `<Button>` | elements, or text | A clickable Stack with a look of its own: rounded, lighter under the cursor, darker while pressed, children centered, with a short fade. Text written directly inside becomes its label: `<Button>Go</Button>`. Everything about it can be restyled. Know it was clicked with `WasClicked()`. |
| `<Text>` | text | Text in the inherited font, wrapped to the room it has. Write it between the tags or in `text`. |
| `<RichText>` | `<Span>`s and text | Text in runs that look different (color, weight, italic, underline, strikethrough), wrapped together as one piece. |
| `<Image>` | nothing | A PNG or JPEG file (`src`). With one of `width`/`height` the other keeps the image's proportions. |
| `<Input>` | nothing | A field the user types into: one line, several, or a number. |
| `<Switch>` | nothing | A pill that is on or off. Clicking flips it and slides its knob across. `background` is the track when off, `accent` when on, `foreground` the knob; it is 44 by 24 unless it has a size. |
| `<Modal>` | elements | A dialog layer: a scrim (its `background`, dim black by default) over the whole canvas with its content centered on top. Hidden until opened with `open(#id)` (or `open="true"`); a click on the scrim or Escape closes it unless `dismiss="false"`. Put a dialog, a bottom sheet (`alignItems:y="bottom"`) or a side sheet (`alignItems:x="right"`) inside. |
| `<Select>` | `<Option>`s | Shows the picked option, and opens to show all of them when clicked; clicking an option picks it, and a press anywhere else closes it. Give it a `width` so it keeps one size as the pick changes. |
| `<Option>` | text | One choice in a Select: Text with room around it, lighter under the cursor. Style it like any Text (`fontWeight`, `foreground`...). |

And, directly inside `<Canvas>` (they are *definitions*, not elements, so they take no room):

| Definition | What it is |
|---|---|
| `<Var name value/>` | A named value, used as `$name` in attribute values. |
| `<Theme>` | Base styles: `<Button .../>` styles every Button, and `<Class name="card" .../>` is a style an element opts into with `classes`. |
| `<Animation name ...>` with `<Keyframe at ...>` | A keyframe animation an element plays with `animation`. |

Element names are not case-sensitive. **Attribute names are exact** (`fontSize`, not `fontsize`), which keeps keys like
`padding:x` unambiguous. The one exception is the style system's own properties (see [States](#states)), which are
found however they are spelled: `border_width`, `border-width` and `borderWidth` are the same.

A Switch and a Select are Stacks with a little behavior (they lay out and draw like any other, so every style applies):

```xml
<Switch id="sound" on="true" accent="#22c55e"/>
<Select id="quality" width="140" selected="1">
    <Option>Low</Option>
    <Option>Medium</Option>
    <Option>High</Option>
</Select>
```

From code: `element.IsSwitchOn()`, `SetSwitchOn(bool)`, `SelectedIndex()`, `SetSelectedIndex(i)`, `AddOption("...")`, and
`WidgetChanged()`, which is true for the one draw after the user flipped the switch or picked a different option (like
`WasClicked()`). `canvas->Find("quality")->SelectedIndex()` reads the pick.

### Text

```xml
<Text>
    Whitespace and line breaks in the text collapse into single spaces,
    as in HTML.
</Text>
<Text whitespace="preserve">Keep   this&#10;exactly.</Text>
<Text text="Or put it in an attribute."/>
```

Use the XML entities `&lt;` `&gt;` `&amp;` `&quot;` `&apos;`, or `&#10;` for a line break. A `<![CDATA[ ... ]]>`
section is taken as it is.

### Rich text

```xml
<RichText>Hello <Span foreground="#f87171" fontWeight="bold" underline="true">big</Span> <Span fontStyle="italic">world</Span>!</RichText>
```

A space between two spans is kept; at either end of the whole text it is dropped. `<Span>` takes `foreground`
(or `color`), `fontWeight`, `fontStyle`, `underline` and `strikethrough`; it uses the element's font family and size.

### Input

```xml
<Input id="name" placeholder="Your name" maxLength="24" width="220" padding="6 8" background="#262626" borderWidth="1"/>
<Input kind="number" value="12abc"/>   <!-- starts as 12: what a number can't hold is dropped -->
```

## Values

**Colors:** `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(255, 0, 0)`, `rgba(255, 0, 0, 0.5)` (alpha 0 to 1, or a
percentage), `transparent`, and a few names (`black white red green lime blue yellow cyan magenta orange purple pink
gray grey silver brown navy teal`). Alpha is straight (not premultiplied).

**Sizes are in logical pixels.** The canvas scale (`Canvas::SetScale`, see [scale.md](scale.md)) turns them into the
physical pixels that are drawn, so a 200 wide element is 200 wide at every display scale, and `GetRect()` and the
boxes an editor reads are in the same units.

**Numbers** are plain (`12`, `0.5`); a `px` after a length is allowed and means nothing more. **Times** are `0.3s`,
`300ms`, or a bare number of seconds. **Fractions** are `0.5` or `50%`. **Angles** are degrees (`90` or `90deg`).

**Booleans** are `true` or `false` (also `yes`/`no`, `on`/`off`).

**Words** (`ease-in-out`, `vertical`, `semibold`) ignore case, `-` and `_`: `easeInOut` and `EASE_IN_OUT` are the same.

**`none`** turns off an optional thing (`shadow="none"`, `gradient="none"`, `inset:left="none"`), and **`inherit`**
hands a text property back to the parent (`fontSize="inherit"`), which is how a child undoes what a theme gave it.

**Lists** (`padding`, `cornerRadius`, `inset`) are one to four values, in CSS's order: top right bottom left. Two
values are vertical then horizontal.

**Sizes** (`width`, `height`) are a number of pixels, a percentage, `fill`, or `auto`.

## Variables, themes and classes

### Variables

```xml
<Var name="accent" value="#3b82f6"/>
<Stack background="$accent" shadow="0 4 12 $shadowColor"/>
```

`$name` is replaced anywhere inside an attribute value (not in text between tags; write `$$` for a dollar sign).
Variables can use earlier ones, can be defined before or after the elements that use them, and a `<Var>` inside a
`<Theme>` works the same. An unknown variable is an error.

### Themes

```xml
<Theme>
    <Button background="#0060cb" background:hover="#2282ed" cornerRadius="8" padding="8 12"/>
    <Class name="muted" foreground="#8b93a1" fontSize="13"/>
    <Class name="big" fontSize="30" for="Button"/>
</Theme>

<Button/>                              <!-- gets the Button rule -->
<Button classes="big"/>                <!-- ... and the "big" class -->
<Text classes="muted">Quiet</Text>
```

Rules are applied in this order, each over the last, so **the element's own attributes always win**:

1. the theme's rules for the element's name (`<Button .../>`), in the order written;
2. the theme's classes, in the order the element lists them in `classes` (and, for one class, its rules in the order
   written). A `<Class for="Button">` only applies to Buttons;
3. the element's own attributes.

`<Defaults>` is a rule for *every* element, under all of those: `<Defaults cornerRadius="6" transition="0.15s"/>`, directly
inside `<Canvas>` or inside a `<Theme>`, gives each element that has those attributes that look unless the theme, a class
or the element says otherwise (an attribute an element can't take, like `src` on a Stack, is skipped for it). It is how a
file declares its house style once.

A theme's attributes are checked where they are written, so a typo is reported once, at the theme. Inside a theme
the tags are styles, so they are written self-closing.

Colors and sizes are *not* inherited from a parent by any attribute except the text ones: `foreground`, `fontFamily`,
`fontSize`, `fontWeight`, `fontStyle`, `textShadow` and `textAlign` pass down to everything inside an element
unless a child sets its own (or `inherit`s explicitly to undo a theme's).

## Including files, stylesheets and live variables

### Include

`<Include src="parts/header.xml"/>` puts another XML file where it stands, before anything is read, so the result is exactly as
if you had pasted the file in. It can hold any part of a layout: elements, `<Var>`s, `<Animation>`s, a `<Theme>`, `<Defaults>`,
or all of them.

```xml
<Canvas>
    <Include src="shared/colors.xml"/>        <!-- Vars and a Theme -->
    <Include src="shared/animations.xml"/>    <!-- Animations -->
    <Stack>
        <Include src="parts/header.xml"/>     <!-- a piece of the layout -->
        <Include src="parts/footer.xml"/>
    </Stack>
</Canvas>
```

- A file whose root is `<Canvas>` contributes what is inside it (its own attributes are ignored). A file whose root is
  `<Stylesheet>` is a theme (below). Any other root is one element, taken as it is.
- Paths are relative to the file that has the `<Include>`, so a part can include its own parts. Inside an included file, an
  `<Image src>` is relative to *that* file; Pincel rewrites it so it means the same thing wherever the file is included from.
- Order is meaning, as ever: later definitions beat earlier ones. A `<Var>` or `<Animation>` from an included file may have the
  same name as an earlier one and simply replaces it (that is how a stylesheet restyles a layout); two in the *same* file are
  still an error.
- Mistakes in an included file are reported as `parts/header.xml:3:9: message`, at the line of the `<Include>`. An include
  that includes itself, directly or around a loop, is caught, and includes go no more than 16 deep.
- `src` can't use a `$variable` (the files have to be known before variables are read).
- A host with no files (a browser) supplies them: `pincel.js` fetches every file a layout includes, and `register_file` in Rust
  does the same job.
- **SVG:** an `<Image src="logo.svg">` works in the browser build, where the browser decodes it. The native engine decodes
  PNG and JPEG only; it has no SVG rasterizer yet, and `<Include>` does not take SVG markup.

### Stylesheets and themes

A theme is a file of shared definitions with *variants*: a dark and a light look, a compact one, a holiday one. Fonts, colors,
images, backgrounds and animation keyframes all go through variables, theme rules and animations, so a variant can change any
of them.

```xml
<!-- theme.xml -->
<Stylesheet default="dark">
    <Var name="font" value="Sans"/>                          <!-- in every variant -->
    <Theme><Defaults fontFamily="$font" transition="0.15s"/></Theme>
    <Animation name="appear" duration="0.3s"><Keyframe at="from" opacity="0"/></Animation>

    <Variant name="dark">
        <Var name="surface" value="#14161a"/>
        <Var name="text" value="#e8eaed"/>
        <Var name="logo" value="img/logo-dark.png"/>
        <Theme><Class name="panel" background="#1f2329" cornerRadius="12"/></Theme>
    </Variant>
    <Variant name="light">
        <Var name="surface" value="#f4f5f7"/>
        <Var name="text" value="#1b1d21"/>
        <Var name="logo" value="img/logo-light.png"/>
        <Theme><Class name="panel" background="#ffffff" cornerRadius="12"/></Theme>
        <Animation name="appear" duration="0.5s"><Keyframe at="from" opacity="0"/></Animation>
    </Variant>
</Stylesheet>

<!-- layout.xml -->
<Canvas background="$surface" foreground="$text">
    <Stylesheet src="theme.xml" variant="dark"/>             <!-- or <Include src="theme.xml" variant="dark"/> -->
    <Image src="$logo" width="120" height="40"/>
    <Stack classes="panel" animation="appear"/>
</Canvas>
```

- `<Stylesheet src="theme.xml" variant="dark"/>` is `<Include>` for a theme file. Its shared definitions and the chosen
  variant's go where the tag stands, so they **apply over the layout's own** earlier definitions: put the `<Stylesheet>` after
  the layout's `<Var>`s and `<Theme>` if the theme should win, before them if the layout should.
- Which variant: the tag's `variant`, else the host's choice (`canvas->SetVariant("light")`, `ui.setVariant("light")`, or a
  server's `POST /_pincel/variant`), else the stylesheet's `default`. A variant that doesn't exist is an error that names it.
- Switching the variant loads the layout again with the other look. Several stylesheets can be included; each picks its own
  variant the same way.
- Images and backgrounds in a theme are variables holding a path or a color, used as `src="$logo"` and `background="$surface"`.

### Element types

A theme can name a new element for one that exists. `<Element name="List" extends="Stack">` makes `<List>` a stack: it takes the
Stack's children and attributes, and the attributes written on the definition are its defaults. The element's own attributes, written
where it is used, override them (a `classes` written at the use replaces the definition's `classes`):

```xml
<Theme>
    <Element name="List" extends="Stack" gap="4" classes="list"/>
    <Element name="ListItem" extends="Row" classes="list-item"/>
    <Element name="Panel" extends="List" padding="12"/>
</Theme>
<List>
    <ListItem><Text>First</Text></ListItem>
</List>
```

- `extends` names a built-in element or another type, and types chain (`Panel` above is a List is a Stack). A chain that loops is an error.
- A type's defaults are checked like any attributes, so a bad one is reported where the type is used.
- A type cannot take the name of an element (`<Element name="Stack">` is an error), and `<Element>` belongs in a `<Theme>`.
- A tag that is neither a built-in element nor a type is still an error: `<Foo/>` says `unknown element <Foo>`.

### Element types in the host

A host type is the Rust version of `class List : Stack { ... }`. Rust has no inheritance, so the type is a `#[repr(transparent)]`
wrapper around the element, and `Deref` gives it the base's methods:

```rust
use pincel_core::element::{Element, ElementType};

#[repr(transparent)]
pub struct List(Element);

impl std::ops::Deref for List {
    type Target = Element;
    fn deref(&self) -> &Element { &self.0 }
}

// SAFETY: `List` is `#[repr(transparent)]` over exactly one `Element`.
unsafe impl ElementType for List {
    const NAME: &'static str = "List";  // the tag in layouts: <List>
    const BASE: &'static str = "Stack"; // what it is built as
}

canvas.register_type::<List>()?;                              // the layout is loaded again with <List> valid
let list: &List = canvas.root.find("orders").unwrap().as_type::<List>().unwrap();
```

`<List>` then works in any layout, and the element it builds is a `Stack` with `type_name() == Some("List")`. `as_type` and
`as_type_mut` return `None` for any other element. A host type can't take the name of an element, and an unknown tag stays an error.
Layouts can also define types with `<Element>` (above); a host type and a layout's `<Element>` can't share a name.

### Variables from the host

A program can give a layout values instead of editing its text. `$score` anywhere in an attribute follows:

```cpp
canvas->SetVariable("score", "120");     // wins over <Var name="score">, and works even if the layout doesn't declare it
canvas->SetVariable("accent", "#22c55e");
canvas->ClearVariable("accent");          // back to the layout's own value
canvas->SetVariant("light");              // the stylesheets' light variant
canvas->Reload();                         // read the files again (a changed <Include>d file shows up)
```

Rust: `canvas.set_variable(name, value)`, `set_variables(&[...])` (one load for several), `clear_variable`, `set_variant(Some("light"))`
and `reload()`. C: `pincel_canvas_set_variable`, `pincel_canvas_clear_variable`, `pincel_canvas_set_variant`, `pincel_canvas_reload`.
In the browser: `ui.setVar("score", 120)`, `ui.setVars({...})`, `ui.setVariant("light")`, `ui.reload()`.

- A host's value wins over any `<Var>` of that name, including ones from stylesheets, and variables built from it
  (`<Var name="label" value="Score $score"/>`) see the new value.
- Each change loads the layout again, all or nothing: if the layout can't load with the value (`width="$w"` given `wide`), nothing
  changes and the mistakes come back. Loading again makes new elements, so handles from before are invalid and state kept in
  elements (an input's text, a switch's position) starts over; scroll position is kept. Use it for values that change now
  and then (a score, a theme, a language), and the element setters (`SetOpacity`, `SetText`) for every frame.
- **Live updates from a server:** Pincel's optional web server (see [server.md](server.md)) pushes variables, variant changes and
  reloads to every page and program over a Server-Sent Events stream, so a layout can be driven from another machine.

## Attribute reference

<!-- BEGIN GENERATED REFERENCE -->
### Identity

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `id` | text | — | every element | A name for the element, which `Canvas::Find` and anchors (`@id`) use. It shouldn't contain spaces. |
| `classes` | text | — | every element | Space-separated names of `<Class>` rules in the `<Theme>` to take styles from. Later classes win over earlier ones, and the element's own attributes win over all of them. |
| `visible` | `true` or `false` | `true` | every element | Whether the element is shown at all. A hidden one takes no room, draws nothing and gets no input, and its animation starts over when it is shown again. |

### Content

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `text` | text | — | Text | The text, as an alternative to writing it between the tags. |
| `whitespace` | `collapse`, `preserve` | `collapse` | Text, RichText | `collapse` turns every run of spaces and line breaks in the text into one space, as HTML does. `preserve` keeps the text exactly as written. |
| `src` | text | — | Image | The path of a PNG or JPEG file, relative to the layout file. In a browser it is the URL the page fetches (any format the browser shows), relative to the layout. |
| `imageFilter` | `smooth`, `nearest` | `smooth` | Image | How the image is sampled when it isn't drawn at its own size: `smooth` for photos, `nearest` to keep pixel art crisp. |
| `kind` | `text`, `multiline`, `number` | `text` | Input | What the input takes: one line, several lines, or a number. |
| `placeholder` | text | — | Input | Dimmed text shown while the input is empty. |
| `maxLength` | whole number | `0` | Input | The most characters the input takes; 0 means no limit. |
| `wrap` | `true` or `false` | `false` | Input | Whether a line too long for the input is wrapped onto more rows instead of scrolling sideways. |
| `wrapMarker` | text | — | Input | Dimmed text drawn at the start of each row that carries on from the one above, such as `↳`. |
| `selectionColor` | color | `#3390ff73` | Input | The color behind selected text. |
| `value` | text | — | Input | What the input starts out containing. Text it wouldn't accept for its `kind` is dropped. |
| `on` | `true` or `false` | `false` | Switch | Whether the switch starts out on. Clicking it flips it, and the program reads it with `Element::SwitchOn()`. |
| `selected` | whole number | `0` | Select | Which option (counting from 0) is picked to start with. Clicking the select opens it, and clicking an option picks it. |
| `open` | `true` or `false` | `false` | Modal | Whether the modal starts out shown. Open and close it from a trigger (`on:click="open(#id)"`, `close(#id)`), or code; it shows its content centered over a scrim, which is its `background`. |

### Layout

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `orientation` | `vertical`, `horizontal` | `vertical` | Stack, Button, Select | Which way a Stack or Button puts its children: one under the other, or side by side. |
| `gap` | px (0 or more) | `0` | Stack, Button, Select | The space between the children of a stack, in pixels. |
| `alignItems` | `start`, `center`, `end` | `start` | Stack, Button, Select | Where a stack puts its children in the room left over, on both axes (see `alignItems:x` and `alignItems:y`). |
| `alignItems:x` | `left`, `center`, `right` | `start` | Stack, Button, Select | Where a stack puts its children horizontally: `start` (or `left`), `center` or `end` (or `right`). |
| `alignItems:y` | `top`, `center`, `bottom` | `start` | Stack, Button, Select | Where a stack puts its children vertically: `start` (or `top`), `center` or `end` (or `bottom`). |
| `alignSelf` | `auto`, `start`, `center`, `end` | `auto` | every element | Where this element goes across its parent stack, in place of the stack's `alignItems`. `auto` goes with the stack. |
| `overflow` | `visible`, `hidden`, `scroll` | `visible` | Stack, Button, Select | What happens to children that don't fit: `visible` draws them outside, `hidden` cuts them off, `scroll` cuts them off and lets the mouse wheel scroll them into view (the element needs a size on that axis). |
| `stickToEnd` | `true` or `false` | `false` | Stack, Button, Select | For a scrolling element: stay scrolled to the end as content is added, as a chat log does. |

### Size

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `width` | px, percentage, `fill` or `auto` | `auto` | every element | The width of the border box: a number of pixels, a percentage of the room in the parent (after this element's margin), `fill` for all of it (or a share of what is left, along a horizontal stack), or `auto` to fit the content. |
| `height` | px, percentage, `fill` or `auto` | `auto` | every element | The height of the border box: a number of pixels, a percentage of the parent's height (which needs a parent with a height of its own), `fill` for all of it (or a share of what is left, along a vertical stack), or `auto` to fit the content. |
| `minWidth` | px (0 or more) | `0` | every element | The least width the border box may have. |
| `maxWidth` | px (0 or more) | `0` | every element | The most width the border box may have; 0 means no limit. Text wraps at it. |
| `minHeight` | px (0 or more) | `0` | every element | The least height the border box may have. |
| `maxHeight` | px (0 or more) | `0` | every element | The most height the border box may have; 0 means no limit. |
| `weight` | number | `0` | every element | How the room a stack has left over along its length is shared: an element with a weight grows by its share, in proportion to the weights. 0 keeps the content's size. |

### Spacing

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `margin` | 1 to 4 values (top right bottom left) | `0` | every element | margin (the space outside the border) in pixels: one value for every side, two for vertical and horizontal, or four for top, right, bottom and left, as in CSS. Replaces anything set by the parts below. |
| `margin:base` | px (0 or more) | `0` | every element | The margin (the space outside the border) on every side that nothing more specific sets. |
| `margin:x` | px (0 or more) | — | every element | The margin (the space outside the border) on the left and right. |
| `margin:y` | px (0 or more) | — | every element | The margin (the space outside the border) on the top and bottom. |
| `margin:top` | px (0 or more) | — | every element | The margin (the space outside the border) on the top. |
| `margin:right` | px (0 or more) | — | every element | The margin (the space outside the border) on the right. |
| `margin:bottom` | px (0 or more) | — | every element | The margin (the space outside the border) on the bottom. |
| `margin:left` | px (0 or more) | — | every element | The margin (the space outside the border) on the left. |
| `padding` | 1 to 4 values (top right bottom left) | `0` | every element | padding (the space between the border and the content) in pixels: one value for every side, two for vertical and horizontal, or four for top, right, bottom and left, as in CSS. Replaces anything set by the parts below. |
| `padding:base` | px (0 or more) | `0` | every element | The padding (the space between the border and the content) on every side that nothing more specific sets. |
| `padding:x` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the left and right. |
| `padding:y` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the top and bottom. |
| `padding:top` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the top. |
| `padding:right` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the right. |
| `padding:bottom` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the bottom. |
| `padding:left` | px (0 or more) | — | every element | The padding (the space between the border and the content) on the left. |

### Border

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `borderWidth` | 1 to 4 values (top right bottom left) | `0` | every element | border width in pixels: one value for every side, two for vertical and horizontal, or four for top, right, bottom and left, as in CSS. Replaces anything set by the parts below. |
| `borderWidth:base` | px (0 or more) | `0` | every element | The border width on every side that nothing more specific sets. |
| `borderWidth:x` | px (0 or more) | — | every element | The border width on the left and right. |
| `borderWidth:y` | px (0 or more) | — | every element | The border width on the top and bottom. |
| `borderWidth:top` | px (0 or more) | — | every element | The border width on the top. |
| `borderWidth:right` | px (0 or more) | — | every element | The border width on the right. |
| `borderWidth:bottom` | px (0 or more) | — | every element | The border width on the bottom. |
| `borderWidth:left` | px (0 or more) | — | every element | The border width on the left. |
| `borderColor` | color | `#000000` | every element | The color of the border. |

### Colors

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `accent` | color | `#3b82f6` | Switch | The color of a switch's track while it is on. The `background` is the track while it is off, and the `foreground` is the knob. |
| `background` | color | `transparent` | every element | The color behind the element; on `<Canvas>` it is the color of the whole canvas. |
| `background:hover` | color | — | every element | What the background is while the cursor is over the element. `none` turns it off. It fades if the element has a `transition`. |
| `background:pressed` | color | — | every element | What the background is while the left button is down on the element (it takes the hover color if there is none). `none` turns it off. |
| `gradient` | `from to angle` | — | every element | A two-color gradient in place of the background: `from to angle`, the angle (CSS's: 0 runs up, 90 to the right, 180 down) being optional. `none` removes it. |
| `gradient:from` | color | — | every element | The color the gradient starts with. |
| `gradient:to` | color | — | every element | The color the gradient ends with. |
| `gradient:angle` | degrees | `180` | every element | The direction of the gradient in degrees: 0 runs up, 90 to the right, 180 down, 270 to the left. |

### Shape

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `cornerRadius` | 1 to 4 px values (top-left top-right bottom-right bottom-left) | `0` | every element | How round the corners are, in pixels: one value, or two (top-left and bottom-right, then the others), or four (top-left, top-right, bottom-right, bottom-left). Radii that don't fit are scaled down together, so a big one makes a pill or a circle. |
| `cornerRadius:topLeft` | px (0 or more) | — | every element | The radius of the top-left corner. |
| `cornerRadius:topRight` | px (0 or more) | — | every element | The radius of the top-right corner. |
| `cornerRadius:bottomRight` | px (0 or more) | — | every element | The radius of the bottom-right corner. |
| `cornerRadius:bottomLeft` | px (0 or more) | — | every element | The radius of the bottom-left corner. |
| `cornerRadius:top` | px (0 or more) | — | every element | The radius of both top corners. |
| `cornerRadius:bottom` | px (0 or more) | — | every element | The radius of both bottom corners. |
| `cornerRadius:left` | px (0 or more) | — | every element | The radius of both left corners. |
| `cornerRadius:right` | px (0 or more) | — | every element | The radius of both right corners. |

### Effects

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `opacity` | 0 to 1, or a percentage | `1` | every element | How see-through the element and everything in it is: 1 (or 100%) is as drawn, 0 is invisible. It fades with `transition`. An invisible element still takes room and gets input. |
| `translateX` | number | `0` | every element | Moves the element and what is in it this many pixels to the right when it is drawn, without changing the room it takes. It moves with `transition`. |
| `translateY` | number | `0` | every element | Moves the element and what is in it this many pixels down when it is drawn, without changing the room it takes. It moves with `transition`. |
| `scale` | number | `1` | every element | Makes the element and everything in it this many times as big when it is drawn (`1.1` or `110%`), about its center, without changing the room it takes. Text scales with it, and the mouse follows it. It moves with `transition`, and can be a state (`hover:scale` set to `1.05`) or a keyframe. |
| `shadow` | `x y blur spread color` | `none` | every element | A soft shadow behind the box: `x y blur spread color`, where the spread and color are optional, like `0 4 12 #00000066`. `none` removes it. It is drawn behind the element, so give the element an opaque background. |
| `shadow:x` | whole number | `0` | every element | How far right the shadow is moved. |
| `shadow:y` | whole number | `0` | every element | How far down the shadow is moved. |
| `shadow:blur` | px (0 or more) | `0` | every element | How far the shadow fades out past its edge, in pixels. |
| `shadow:spread` | whole number | `0` | every element | How much bigger (or, if negative, smaller) than the box the shadow is. |
| `shadow:color` | color | `#00000059` | every element | The color of the shadow, with its opacity in the alpha. |

### Text

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `foreground` | color | `inherit` | every element | The text color, which everything inside the element inherits. `inherit` takes the parent's. |
| `fontFamily` | text | `inherit` | every element | The font family: `sans`, `mono`, or the name of one registered with `font::register_family`. `inherit` takes the parent's. |
| `fontSize` | px (0 or more) | `16` | every element | The size of the text in pixels. `inherit` takes the parent's. |
| `fontWeight` | whole number | `400` | every element | How heavy the text is: a number from 1 to 1000 or a word (thin 100, light 300, normal 400, medium 500, semibold 600, bold 700, black 900). A font family with several weights uses the closest one; the built-in Sans and Mono have a regular and a bold face, so 600 and up is bold in them. `inherit` takes the parent's. |
| `fontStyle` | `normal`, `italic` | `inherit` | every element | Normal or italic text. `inherit` takes the parent's. |
| `textAlign` | `left`, `center`, `right` | `inherit` | every element | Where each line of text sits in the room its element has (which only matters when that is more than the text needs). `inherit` takes the parent's. |
| `textShadow` | `dx dy color` | `inherit` | every element | A hard-edged copy of the text behind it: `dx dy color`. `none` turns off one that is inherited, and `inherit` takes the parent's. |

### Placement

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `position` | `flow`, `absolute`, `fixed` | `flow` | every element | `flow` puts the element in its parent's stack. `absolute` takes it out, to be placed by `inset` or anchors against its parent. `fixed` is the same against the whole canvas, and it stays put as the page scrolls. An element with anchors is placed even if this says `flow`. |
| `inset` | 1 to 4 values (top right bottom left) | `none` | every element | For a placed element: how far in from the top, right, bottom and left of what it is placed against, as in CSS (one to four values). Both sides of an axis with no size stretch the element between them. `none` clears them. |
| `inset:top` | whole number | `none` | every element | How far in from the top. `none` clears it. |
| `inset:right` | whole number | `none` | every element | How far in from the right. `none` clears it. |
| `inset:bottom` | whole number | `none` | every element | How far in from the bottom. `none` clears it. |
| `inset:left` | whole number | `none` | every element | How far in from the left. `none` clears it. |
| `inset:centerX` | `true` or `false` | `false` | every element | Centers a placed element horizontally, whatever `inset:left` and `inset:right` say. |
| `inset:centerY` | `true` or `false` | `false` | every element | Centers a placed element vertically, whatever `inset:top` and `inset:bottom` say. |
| `center` | `none`, `x`, `y`, `both` | `none` | every element | Centers a placed element: `x`, `y` or `both`. |

### Anchors

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `anchor` | `@id`, `parent` or `screen` | — | every element | Makes the element fill a target: all four edges against the same edges of `parent`, `screen` or `@id` (a sibling). |
| `anchor:left` | `target` or `target.edge` | — | every element | Puts the element's left edge against an edge of a target: `parent`, `screen` or `@id`, optionally followed by `.left`, `.right` or `.centerX` (the same edge if none is named). `none` clears it. |
| `anchor:right` | `target` or `target.edge` | — | every element | Puts the element's right edge against an edge of a target (see `anchor:left`). |
| `anchor:top` | `target` or `target.edge` | — | every element | Puts the element's top edge against an edge of a target: `parent`, `screen` or `@id`, optionally followed by `.top`, `.bottom` or `.centerY`. |
| `anchor:bottom` | `target` or `target.edge` | — | every element | Puts the element's bottom edge against an edge of a target (see `anchor:top`). |
| `anchor:centerX` | `target` or `target.edge` | — | every element | Centers the element horizontally on the center of a target: `parent`, `screen` or `@id`. |
| `anchor:centerY` | `target` or `target.edge` | — | every element | Centers the element vertically on the center of a target: `parent`, `screen` or `@id`. |
| `anchor:biasX` | 0 to 1, or a percentage | `0.5` | every element | Where an element with a width goes between a left and a right anchor: 0 against the left one, 1 against the right, 0.5 in the middle. |
| `anchor:biasY` | 0 to 1, or a percentage | `0.5` | every element | Where an element with a height goes between a top and a bottom anchor: 0 against the top one, 1 against the bottom, 0.5 in the middle. |
| `below` | `@id`, `parent` or `screen` | — | every element | Puts the element's top edge against the bottom of the target (`@id`), so it sits under it. |
| `above` | `@id`, `parent` or `screen` | — | every element | Puts the element's bottom edge against the top of the target (`@id`), so it sits over it. |
| `rightOf` | `@id`, `parent` or `screen` | — | every element | Puts the element's left edge against the right of the target (`@id`), so it sits beside it. |
| `leftOf` | `@id`, `parent` or `screen` | — | every element | Puts the element's right edge against the left of the target (`@id`), so it sits beside it. |
| `dock` | side words | — | every element | Attaches the element to sides of its parent (or what `dock:to` says), in one go: any of `left`, `right`, `top`, `bottom`, `centerX`, `centerY`, `center`, `horizontal`, `vertical` and `fill`, like `dock="right vertical"` for a sidebar. |
| `dock:to` | `@id`, `parent` or `screen` | `parent` | every element | What `dock` attaches to: `parent`, `screen` or `@id`. |

### Animation

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `autoHide` | time (`0.3s`, `300ms`) | `0` | every element | Hides the element this long after it is shown (a snackbar or toast): `3s`. 0 never hides it. Show it again and the time starts over. While one waits to hide, the canvas counts as animating. |
| `transition` | `time easing` | `none` | every element | Makes a change to the element's colors, opacity or translation ease in instead of jumping: a time and optionally an easing, like `0.2s ease-out`. `none` turns it off. |
| `transition:duration` | time (`0.3s`, `300ms`) | `0s` | every element | How long a change takes, like `0.2s` or `200ms`. |
| `transition:easing` | `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out` | `ease` | every element | How a change speeds up and slows down. |
| `animation` | `name time easing delay count direction fill` | `none` | every element | Plays an `<Animation>`: its name, then in any order a duration, an easing, a delay, a count (or `infinite`), a direction and a fill mode, like `pop 0.3s ease-out`. It plays when the element first appears, and again each time it is shown after being hidden. `none` removes it. |
| `animation:name` | text | — | every element | The name of the `<Animation>` to play. |
| `animation:duration` | time (`0.3s`, `300ms`) | — | every element | How long one run takes. |
| `animation:delay` | time (`0.3s`, `300ms`) | `0s` | every element | How long to wait before starting. |
| `animation:iterations` | number | `1` | every element | How many runs, or `infinite`. |
| `animation:direction` | `normal`, `reverse`, `alternate`, `alternate-reverse` | `normal` | every element | Whether runs go forwards, backwards, or alternate. |
| `animation:easing` | `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out` | `ease` | every element | The easing between one keyframe and the next. |
| `animation:fill` | `none`, `forwards`, `backwards`, `both` | `none` | every element | What the element looks like outside the animation's run: `forwards` keeps the last look, `backwards` has the first during the delay, `both` does both. |

### Responsive

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `compactBelow` | px (0 or more) | `600` |  | The canvas width, in logical pixels, below which the `compact` state holds (a phone). `compact:`, `medium:` and `expanded:` rules on any element then apply. |
| `expandedFrom` | px (0 or more) | `900` |  | The canvas width, in logical pixels, from which the `expanded` state holds (a desktop). Between `compactBelow` and this is `medium`. |

### Interaction

| Attribute | Value | Default | Applies to | What it does |
|---|---|---|---|---|
| `dismiss` | `true` or `false` | `true` | Modal | Whether clicking the scrim (the dim area around the content) or pressing Escape closes the modal. Turn it off for a dialog that has to be answered. |
| `cursor` | `default`, `pointer`, `text`, `grab`, `grabbing`, `not-allowed`, `crosshair`, `ew-resize`, `ns-resize`, `nwse-resize`, `nesw-resize`, `move`, `wait`, `none` | `auto` | every element | The mouse cursor over the element and what is inside it, unless something inside sets its own. By default it is an I-beam over an Input, and the arrow elsewhere; `auto` goes back to that. |
| `pointerEvents` | `auto`, `none` | `auto` | every element | `none` lets the mouse go straight through the element to what is under it (what is inside it can still be clicked), which is how a full-screen HUD leaves the game clickable. |
<!-- END GENERATED REFERENCE -->

## How layout works

### The box model

From outside in: **margin**, **border**, **padding**, **content**. `width` and `height` are the size of the *border
box* (border and padding included), and `auto` (the default) takes the size from the content. Margins are outside
that size, and are the space the element takes in its parent.

`margin`, `padding` and `borderWidth` are each four numbers. Written as a list (`padding="4 8"`) the shorthand
*replaces* everything the element had for it. The parts then adjust it, and when they disagree the more specific wins:
`:top`/`:right`/`:bottom`/`:left`, then `:x` and `:y`, then `:base`. Setting parts one after another works as you would
expect: `padding:base="8" padding:x="12" padding:top="2"` is top 2, right 12, bottom 8, left 12.

### Sizes

On each axis the size is, in order of precedence:

1. **pixels** (`width="120"`);
2. **a percentage** (`width="50%"`): that share of the parent's content box on that axis, *after* the element's own
   margin (so `width="100%" margin="10"` fits inside the parent with 10 to spare). A percentage of the parent's
   **height** needs a parent whose height doesn't come from its children (a pixel height, a percentage or `fill`
   of its own, or stretched between two anchors); otherwise it is as if it were `auto`, as in CSS;
3. **`fill`**: across a stack, the whole width (vertical stack) or height (horizontal stack, when it has a height); along a
   stack, a share of the room left over, as if `weight="1"` (see below);
4. **the content's size**.

`minWidth`, `maxWidth`, `minHeight` and `maxHeight` then limit the result (a max of 0 means no limit, and the minimum wins
if they disagree). Text wraps at `maxWidth`.

### Sharing room along a stack: `weight` and `fill`

An element with a `weight` grows, along its stack, by its share of the room left over after everything else (and the
gaps): room × weight ÷ total weight. A `fill` along the stack counts as weight 1. This only does anything when the
stack has a length of its own: a `<Row width="fill">` has room to share, a `<Row>` sized by its content doesn't.

```xml
<Row width="fill" gap="8">
    <Button><Text>Back</Text></Button>
    <Stack weight="1" height="34"/>      <!-- one share -->
    <Stack weight="2" height="34"/>      <!-- two shares -->
    <Button><Text>Next</Text></Button>
</Row>
```

### Alignment

`alignItems` (or `alignItems:x` and `alignItems:y`) says where a stack puts its children in the room left over: on the
stack's length it moves the whole run (centering, or pushing to the end); across it, each child is placed in the room it
has. `alignSelf` on a child overrides the *across* part for that child. `textAlign` places each line of a Text in the
room its element has, which only shows when that is wider than the text (give it a `width`, or `width="fill"`).

### Scrolling and clipping

`overflow="hidden"` cuts children off at the element's padding box; `overflow="scroll"` also lets the mouse wheel
scroll them (the element needs a size on that axis). `stickToEnd="true"` keeps a scrolling element at its end as
content is added, for a chat log. The page itself also scrolls when the content is taller than the canvas. Elements
that are placed (below) don't scroll with their parent's content, but are clipped by it.

## Attaching elements: anchors, insets and docking

An element is normally *in flow*: its parent's stack decides where it goes. An element can instead be **placed**, which
takes it out of the stack (it takes no room and moves nothing) and puts it against something else, drawn over the
elements in the flow. There are three ways to place one, and they combine.

### `position` and `inset`

| `position` | Placed against | Scrolls with the page? |
|---|---|---|
| `flow` (default) | its parent's stack | yes |
| `absolute` | its parent's *padding box* (inside its border) | yes |
| `fixed` | the whole canvas | no |

`inset` (or `inset:left`, `:top`, `:right`, `:bottom`) says how far in from each edge of that box. The rules:

- a side that is set puts that edge that far in from that side of the box;
- both sides of an axis set, with no size on that axis, **stretches** the element between them (with a size, the left
  or top one wins);
- `inset:centerX` / `inset:centerY` (or `center="both"`) center it, whatever the sides say;
- nothing set on an axis puts the element at its start.

`margin` is extra space inside the inset.

### Anchors

Anchors attach an edge of the element to an edge of **something else**, the way Android's RelativeLayout and
ConstraintLayout do. Any element with an anchor is placed (it is taken out of the flow even if `position` says `flow`).

```xml
<Stack id="panel" position="absolute" inset:left="40" inset:top="30" width="100" height="50"/>

<!-- Attached to the right side of the panel, tops lined up -->
<Stack width="20" height="10" anchor:left="@panel.right" anchor:top="@panel.top"/>
<!-- Centered under it -->
<Stack width="20" height="10" anchor:centerX="@panel" below="@panel"/>
<!-- Stuck to the bottom-right corner of the window, 12 px in -->
<Stack position="fixed" width="40" height="40" anchor:right="screen.right" anchor:bottom="screen.bottom" margin="0 12 12 0"/>
```

**Targets** are written:

- `parent`: the element's parent, inside its border (its padding box);
- `screen`: the canvas's visible area. A `position="fixed"` element stays there as the page scrolls; an `absolute`
  one is placed against the screen as it is before scrolling, and scrolls with the content;
- `@id`: a **sibling** (an element with the same parent) with that id.

An **edge** can follow the target after a dot: `.left` `.right` `.centerX` for the horizontal anchors, `.top` `.bottom`
`.centerY` for the vertical ones (`.start`, `.end` and `.center` also work for either). With no edge, it is the same edge of
the target: `anchor:left="parent"` is `anchor:left="parent.left"`.

| Attribute | Puts |
|---|---|
| `anchor:left`, `anchor:right` | the element's left / right edge against that edge of the target |
| `anchor:top`, `anchor:bottom` | the element's top / bottom edge against that edge of the target |
| `anchor:centerX`, `anchor:centerY` | the element centered on the target's center, on that axis |
| `anchor:biasX`, `anchor:biasY` | where an element with a size goes between two anchored edges: 0 against the first, 1 against the second, 0.5 (the default) in the middle |
| `anchor="@id"` | all four edges against the same four edges: the element fills the target |
| `below`, `above`, `rightOf`, `leftOf` | shorthands: `below="@a"` is `anchor:top="@a.bottom"`, `above="@a"` is `anchor:bottom="@a.top"`, `rightOf="@a"` is `anchor:left="@a.right"`, `leftOf="@a"` is `anchor:right="@a.left"` |

Per axis, anchors behave like insets:

- one edge anchored puts that edge there, and `margin` is the gap;
- both edges anchored, with no size on that axis, stretches the element between them;
- both edges anchored, with a size, puts it between them at `anchor:bias*` of the way;
- a center anchor centers it on the target, whatever the edges say.

Anchors on one axis replace any `inset` on that axis; the other axis can still use its insets.

Things to know:

- **Order doesn't matter.** An element can be written before the sibling it is attached to; Pincel places things in the
  order their anchors need.
- **A sibling that is hidden, or that isn't there, means the parent.** (At load time a missing id is an error, but a
  sibling hidden later by the program leaves the element attached to its parent instead of crashing the layout.)
- **Loops are an error** at load time: `a` below `b` below `a` has no place to start. The message lists the loop.
- Anchoring across `fixed` and scrolling content is not meaningful, since one moves and the other doesn't: attach
  fixed elements to `screen`, `parent` or other fixed siblings.
- A **screen** anchor makes the layout depend on the canvas's height, so it is laid out again when the canvas is resized
  in either direction, not only in width.

### Docking

`dock` is a shorthand for attaching sides of the parent (or `dock:to`'s target) in one go: any of `left`, `right`, `top`,
`bottom`, `centerX`, `centerY`, `center`, `horizontal` (left and right), `vertical` (top and bottom) and `fill`.

```xml
<Stack position="fixed" dock="right vertical" width="240"/>         <!-- a sidebar on the window's right border -->
<Row position="fixed" dock="bottom horizontal" height="40"/>        <!-- a bar along the bottom -->
<Stack position="fixed" dock="center" width="300" height="200"/>    <!-- a dialog in the middle -->
<Stack position="fixed" dock="top right" dock:to="screen" margin="8"/>
```

With `position="absolute"` or `flow`, `dock` attaches to the parent; with `position="fixed"`, the parent is the whole canvas.

## Opacity, movement and effects

### `opacity`

`opacity="0.5"` makes the element, and everything inside it, half as opaque. Opacities multiply down the tree
(`0.5` inside `0.5` is `0.25`), so an element can be faded by fading its parent.

- It **multiplies the alpha of everything drawn**: backgrounds, borders, gradients, shadows, text, text shadows,
  images, carets and selections. It is applied as the draw commands are made, so drawing costs the same as without it.
- It is applied to each thing drawn, not to the finished group. A faded element whose children overlap each
  other (translucent over translucent) shows them through one another; for the usual case, an opaque panel
  with text on it, the result is the same as fading the finished panel.
- An invisible element (`opacity="0"`) **still takes room and still gets the mouse**. Use `visible="false"` to remove it.
- It fades smoothly if the element has a `transition`.

### `translateX` and `translateY`

Move the element and everything in it by that many pixels when it is drawn, **without changing the room it takes or
where its siblings go**. The mouse follows it (what you see is what you click). They move smoothly with `transition`,
and keyframes can animate them, which makes them the right tool for slide-in and shake effects.

### `scale`

`scale="1.1"` (or `110%`) draws the element and everything in it that many times as big, about its center, **without changing the
room it takes**. Text is drawn at the larger size, borders stay at least a pixel, and the mouse finds the element where it is
drawn. It fades with `transition`, can be a state (`hover:scale="1.05"` is the classic "pop" on a button) and a keyframe
(`<Keyframe at="from" scale="0.8"/>`). There is no `rotate`: that needs a renderer that can draw tilted boxes. A scaled
Input still places its caret for a click as if it were not scaled.

### Corners

`cornerRadius="12"` rounds every corner; `cornerRadius="12 12 0 0"` is top-left, top-right, bottom-right, bottom-left
(two values are the diagonals, as in CSS), and `cornerRadius:topLeft` and the others set one corner (`:top`, `:bottom`,
`:left`, `:right` set two). A corner is rounded smoothly (anti-aliased). Where neighbouring radii would overlap, all of
them are scaled down together, so `cornerRadius="999"` makes a pill or a circle. A child that fills a rounded parent
needs the same radii to match its corners (the inside of a border is rounded by the radius minus the border).

### Shadows

`shadow="0 4 12 #00000066"` is `x y blur spread color` (spread and color are optional), or use `shadow:x`, `:y`,
`:blur`, `:spread` and `:color`. The shadow follows the rounded corners, is drawn **behind** the element and (like
the element) is clipped by a scrolling parent.

- It is made of a handful of stacked translucent boxes (at most ten) arranged to match a Gaussian blur, so it is cheap and
  has no extra texture. Blur is clamped to 500 px.
- Because it is *behind* the element, it also shows through a translucent background. Give a shadowed
  element an opaque `background` for the usual look.

### Gradients

`gradient="#6366f1 #ec4899 120"` is `from to angle`, or use `gradient:from`, `:to` and `:angle`. The angle is CSS's: 0 runs
bottom to top, 90 left to right, 180 (the default) top to bottom. The ends land exactly on the corners. It is drawn in
place of the `background` (which, and `background:hover`, is ignored while there is a gradient), inside the border, and
follows the rounded corners. Colors are mixed as premultiplied colors, so `gradient="#ff0000 transparent"` fades to
nothing without going gray. The gradient is drawn per pixel only for the elements that have one.

## States

A property can be made conditional on what the user is doing to the element: `hover` (the cursor is over it or something in
it), `active` (also `pressed`: the left button is down on it) and `focus` (it has keyboard focus). Put the state before or
after the property, in either order, and combine several:

```xml
<Button background="#0060cb" borderWidth="1" borderColor="#9ac8ff" transition="0.15s"
        hover:background="#2282ed" active:background="#00498f" borderWidth:hover="3"
        hover:opacity="0.9" hover:translateY="-1" hover:focus:borderColor="#ffffff"/>
```

The properties that can depend on a state are `background`, `borderColor`, `foreground`, `cornerRadius`, `borderWidth`,
`padding`, `margin`, `gap`, `width`, `height`, `fontSize`, `fontWeight`, `opacity`, `translateX`, `translateY` and `scale`, which
fade with the element's `transition` (`width` and `height` ease too, between two fixed sizes), and `shadow`, `gradient` and `textAlign`, which switch
when the state does (`hover:shadow="0 6 16 #00000066"`, or `none` to take one away). A rule that needs more states beats one that needs
fewer, and among equals the later one wins; `unset` removes a property from a state's rule.

Two more properties, `visible` and `orientation`, are structural: they replace the element's own value as soon as the states hold, and
give it back when they stop. They are made for the responsive states below.

### Responsive layouts

Besides what the mouse does, an element can depend on the size and shape of the canvas, with the same syntax. These states are
true for every element at once:

| State | Holds when the canvas is |
|---|---|
| `compact` | narrower than 600 logical pixels (a phone) |
| `medium` | from 600 up to 900 (a tablet, or a small window) |
| `expanded` | 900 or wider (a desktop) |
| `portrait` | taller than it is wide |
| `landscape` | at least as wide as it is tall |

```xml
<Canvas compactBelow="480" expandedFrom="1024">
    <Row orientation="horizontal" compact:orientation="vertical" gap="16" compact:gap="8" padding="24" compact:padding="12">
        <Stack id="sidebar" width="240" compact:visible="false"/>
        <Stack id="content" weight="1" portrait:padding="8"/>
    </Row>
</Canvas>
```

`compactBelow` and `expandedFrom` on the `<Canvas>` move the two breakpoints (the host can too: `canvas->SetBreakpoints(480, 1024)`).
They combine with the others like any states (`compact:hover:background`, `landscape:expanded:width`), and change layout when the
canvas is resized, with no code. The size that counts is the canvas's *logical* size, so a Retina screen and a 1x one at the same
logical width pick the same class. Rules on `<Canvas>` itself work too.

### Triggers

A trigger is something an element does by itself when something happens to it. It is an `on:` attribute with an event and a list of
actions, separated by `;`:

```xml
<Button id="menu" on:click="toggle(#drawer); play(pop)"
        on:hover="set(scale=1.05)" on:leave="set(scale=1)"/>
<Stack id="drawer" visible="false" on:show="play(slide-in)" on:hide="emit(drawer-closed)"/>
<Switch id="sound" on:change="emit(sound-toggled)"/>
```

| Event | The moment... |
|---|---|
| `hover` / `leave` | the cursor arrives over the element (or something in it) / leaves |
| `press` / `release` | the left button goes down on it / comes up after a press that began on it |
| `click` | the press and the release were both on it |
| `focus` / `blur` | it gets / loses keyboard focus |
| `show` (also `load`) / `hide` | it becomes shown (when it first appears, and each time it comes back) / stops being shown |
| `change` | a Switch flipped, a Select picked another option, or an Input's text changed |

| Action | Does |
|---|---|
| `play(name)`, `play(name 0.5s ease-out, #id)` | starts an `<Animation>` from the beginning (on this element, or the one with that `id`) |
| `set(attr=value)`, `set(#id, attr=value)` | sets any attribute, as `Set("attr", "value")` does, so `transition` eases it |
| `toggle(#id)`, `show(#id)`, `hide(#id)` | flips, shows or hides an element (this one without an argument) |
| `open(#id)`, `close(#id)` | the same as `show` and `hide`, in the words you use for a `<Modal>` |
| `emit(name)` | tells the host: the hook for game or app code |

An action can name any element in the canvas with `#id`, not only a sibling. A `set` that doesn't work (an unknown attribute, a bad
value) is skipped quietly at run time, because a layout can be edited while it runs; the same text in an `on:` attribute is checked when
the file loads for the event, the action's name, its shape and the animation `play` names.

**Hooks for the host.** `emit(name)` queues an event the host reads once a frame:

```cpp
while (auto event = canvas->PollEvent())   // event->name, event->element (the id of the element that raised it)
{
    if (event->name == "play") StartGame();
}
```

(Rust: `canvas.take_events()`; C: `pincel_canvas_take_event`.) At most 1024 wait unread; the oldest are dropped after that. Events
queue while the canvas is drawn, so they arrive with the frame that caused them.

Colors, radius, border width, opacity and translation are *paint-only*: they never move anything. (A border always draws
inside the box, over the padding, so a border that grows on hover moves nothing.) The others change layout while they
change. Everything here is also how `SetStyle("hover:border_width", "3")` works from code; the full rules are in
[state-styles.md](state-styles.md). The older `background:hover` and `background:pressed` are kept, and are the same as
`hover:background` and `active:background`.

## Animation

### Transitions

`transition="0.2s ease-out"` makes a *change* to an element's **colors** (`background`, `borderColor`, `foreground`),
**`opacity`**, **`translateX`** and **`translateY`** ease in over that time instead of jumping, whatever causes the change:
the mouse moving over `background:hover`, the program calling `SetOpacity`, or `Set("opacity", "0")`. Changing it again halfway
starts from what is showing, so it never jumps. Easings are `linear`, `ease` (the default), `ease-in`, `ease-out` and `ease-in-out`, and for more character:

| Easing | Feels like |
|---|---|
| `ease-in-back`, `ease-out-back`, `ease-in-out-back` | pulls back before going, or overshoots the end and settles |
| `bounce` | drops to the end and bounces there |
| `elastic` | overshoots and wobbles in, like a plucked string |
| `spring` | a damped spring: overshoots and settles |
| `cubic-bezier(x1, y1, x2, y2)` | any CSS curve (x1 and x2 between 0 and 1; y can go past to overshoot) |
| `steps(n)` | jumps in n equal steps instead of moving smoothly (`step-end` is `steps(1)`) |

`width` and `height` transition too, but only between two fixed sizes: an `auto` size has nothing to ease from, so it changes at
once. Gradients and shadows don't transition yet; they change at once.

### Keyframe animations

```xml
<Animation name="pop" duration="0.35s" easing="ease-out" fill="both">
    <Keyframe at="0%"   opacity="0" translateY="16"/>
    <Keyframe at="100%" opacity="1" translateY="0"/>
</Animation>

<Stack animation="pop"/>                       <!-- as defined -->
<Stack animation="pop 0.6s 0.2s"/>              <!-- a different duration, and a delay -->
<Stack animation="pulse 1s ease-in-out infinite alternate"/>
```

A `<Keyframe>` has an `at` (`0%` to `100%`, or `from`/`to`) and any of `opacity`, `translateX`, `translateY`, `scale`, `width`,
`height`, `cornerRadius`, `background`, `borderColor`, `foreground`, and an `easing` for the way from it to the next keyframe
(`<Keyframe at="from" scale="1" easing="spring"/>`), which beats the animation's own. `width` and `height` take room, so what is
around the element moves as it grows; an `auto` size starts from the first keyframe's value, so give `from` a size to grow from. Things a keyframe leaves out aren't animated by it; a property that is set at some points
but not at the start or end is mixed with **the element's own value** there (so `<Keyframe at="50%" opacity="0"/>` alone
dips from the element's opacity to 0 and back).

An element's `animation` is its name followed, in any order, by:

| | |
|---|---|
| a time | the first is the **duration**, the second the **delay** |
| an easing | between one keyframe and the next |
| a number, or `infinite` | how many runs (fractions stop part-way through a run) |
| `normal` `reverse` `alternate` `alternate-reverse` | which way each run goes |
| `none` `forwards` `backwards` `both` | the **fill**: `forwards` keeps the last look after the end, `backwards` shows the first look during the delay |

or the parts, `animation:name`, `:duration`, `:delay`, `:iterations`, `:direction`, `:easing`, `:fill`. What the element doesn't
say comes from the `<Animation>`'s own attributes, which come from these defaults: 1 second, no delay, once, normal direction,
`ease`, no fill.

**When it plays.** An animation starts when its element is first drawn *shown* (`visible`, and everything it is inside
visible), and starts over each time it is shown again after being hidden. A host can restart one with `RestartAnimation()`.
While it plays (including during its delay), it overrides what the style and transitions say for the properties it
animates; when it ends, the element goes back to its style unless the fill holds the last look.

**The host and the clock.** `canvas->IsAnimating()` is true while anything is animating or transitioning, so a host
that only draws when something changed should keep drawing while it is. An `infinite` animation is always animating, so
the host never idles; use it only where it earns that. Give the canvas your own clock with `SetTime(seconds)` (time
that only goes forward) to pause animations with a game.

### Hiding itself: `autoHide`

`autoHide="3s"` hides an element that long after it is shown: a snackbar or a toast that a trigger shows (`on:click="show(#toast)"`) and
that goes away by itself. Showing it again starts the time over. While one is waiting to hide, `IsAnimating()` is true, so a host that
draws only when something changed keeps drawing until it is gone.

## Errors

Every problem in a file is reported, with its position, in the form editors understand:

```text
page.xml:2:10: `padding`: `x` isn't a number
page.xml:2:22: unknown attribute `nope`
page.xml:3:3: unknown element <Bogus> (the elements are Stack, Row, Column, Button, Text, RichText, Image, Input)
page.xml:5:10: `opacity`: `3` has to be between 0 and 1 (or 0% and 100%)
```

Messages say what was expected, and misspelled attributes get a suggestion (`unknown attribute `paddin` (did you mean
`padding`?)`). Besides bad values, the checks include: an attribute that doesn't apply to that kind of element
(`src` on a Text); `classes` or `animation` naming something undefined; `$var`s that don't exist; text where only
elements go; definitions in the wrong place; an anchor to a sibling that doesn't exist, to the element itself, or in a
loop (`anchors form a loop: @a → @b → @a`); a `<Keyframe>` without an `at`; and XML that isn't well formed (a closing
tag that doesn't match, an unquoted attribute, a duplicate attribute, an unknown entity).

A file that can't be read is reported as line 0. In Rust the errors are `LoadError { file, diagnostics: Vec<Diagnostic {
line, column, message }> }`, which prints as the lines above.

## Performance

- **Loading** parses the file once and builds the tree; it is proportional to the file's size. Nothing is re-parsed
  during drawing.
- **Layout measures each element once per pass.** Measuring an element measures everything inside it, and laying a tree
  out used to measure each element again for every level of nesting above it. The sizes are now remembered for the length
  of one layout pass (and forgotten at the start of the next, because the tree may have changed), which made layout about
  three times faster for everything, animated or not.
- **A frame where nothing changed costs almost nothing**, as before: no layout, no drawing, the same texture version.
  Opacity, movement, gradients, shadows and anchors add nothing to that.
- **Opacity and movement are applied when the draw commands are made** (opacity is one multiply over that element's own
  commands, movement is a shift of where it is laid out), not as a pass over the screen or an off-screen layer, so a faded
  or moved element draws the same number of things as an unfaded one.
- **While something animates or transitions, the tree is laid out again each frame** (that is how colors have always
  faded). That is cheap for a HUD or a window and noticeable for a very large tree, so animate small subtrees, and avoid
  `animation:iterations="infinite"` on things that don't need it.
- **Shadows** add up to ten boxes to the element's own, **gradients** shade per pixel, and only on the elements that
  have them. Keep large shadows to a few elements. Prefer `blur` under about 40.
- **The GPU path** (`BuildDrawData`) carries gradients in the vertices' colors and opacity in the images' vertex alpha, so a
  renderer that already multiplies by vertex color shows them with no changes. Per-corner radii are in
  `DrawCommand::radii` (and `radius` is the largest, for a renderer that draws one).
- Anchors are resolved by walking an element's siblings; they cost nothing for an element without any.

Measured on a development machine (release build, CPU rasterizer) with `cargo test --release bench_markup -- --ignored
--nocapture` and `cargo test --release bench_frame -- --ignored --nocapture` in `src/pincel/rust`:

| | before the measurement cache | now |
|---|---|---|
| Layout of a 25-element page (the original benchmark) | 0.59 ms | 0.18 ms |
| Full draw of that page at 1920x1080 | 0.70 ms | 0.29 ms |
| Idle frame, same page | 0.004 ms | 0.004 ms |
| Full redraw of a 1,000-element page with shadows | 39.5 ms | 11.7 ms |
| A frame with 50 of its cards animating (everything laid out again) | 59.3 ms | 24.8 ms |
| `load_xml` of that page (43 KB) | 9.3 ms | 7.2 ms |

An idle frame costs the same as before, since none of the new features do any work unless something changed.

## Setting things from code

Everything a layout can say can be set from code with the same parser. `Set` takes attribute names as written in a
layout, and `SetStyle` takes the style system's spelling with states (`hover:border_width`); each accepts the other's
keys, so they are two doors to the same room:

```cpp
auto card = canvas->Find("card");
card->Set("padding", "8 12");
card->Set("anchor:left", "@sidebar.right");
card->Set("shadow", "0 4 12 #00000066");
card->Set("animation", "pop 0.3s");             // an <Animation> already loaded, or defined from code
if (!card->Set("paddin", "8")) std::cerr << Pincel::LastError();   // unknown attribute `paddin` (did you mean `padding`?)

card->SetOpacity(0.5f);          // the cheap path, for every frame
card->SetTranslate(0, 12);
card->RestartAnimation();
```

Rust: `pincel_core::markup::set_attribute(&mut element, "padding", "8", base_dir)`, and a field of `element.style` can
be set directly (with `dirty::set` or `dirty::invalidate`). Each `Set` settles on its own, so `dock` and `dock:to`, which
only make sense together, can't be set in separate calls: set the anchors directly instead (`Set("anchor:bottom",
"screen")`), or use the XML.

Animations can be defined from Rust with `anim::define(Arc<Keyframes>)`; the ones in a layout file are defined for you.

Triggers are attributes too, so `card->Set("on:click", "toggle(#drawer); emit(opened)")` adds one at run time (it is checked like
the file would be). Reading what layouts raise, and the responsive and default-layout calls:

```cpp
while (auto event = canvas->PollEvent())          // each emit(name): event->name, event->element
    Handle(event->name, event->element);
canvas->SetBreakpoints(480, 1024);                  // where compact ends and expanded starts
canvas->SetDefaultLayout("ui/home.xml");            // then canvas->LoadDefault()
```

Rust: `canvas.take_events()` / `take_event()`, `canvas.breakpoints = (480, 1024)`, `canvas.set_default_layout(path)` and
`canvas.load_default_layout()`. C: `pincel_canvas_take_event`, `pincel_canvas_set_breakpoints`,
`pincel_canvas_set_default_layout`, `pincel_canvas_load_default_layout`.

## Building a visual editor

The layout format is meant to be edited by a tool. This section collects what a tool needs.

### The schema

`Pincel::MarkupSchema()` (C++), `pincel_markup_schema_json()` (C) and `markup::schema_json()` (Rust) return a JSON
document, generated from the same table as the loader, so it can't drift from what the loader accepts:

```json
{
  "version": 1,
  "elements": [
    { "tag": "Stack", "contains": "elements", "description": "...", "definition": false, "attributes": [] },
    { "tag": "Keyframe", "contains": "nothing", "description": "...", "definition": true,
      "attributes": [ { "name": "at", "description": "..." }, ... ] }
  ],
  "attributes": [
    { "name": "padding:x", "type": "px", "group": "Spacing", "default": "", "description": "...",
      "appliesTo": ["Stack", "Row", "Column", "Button", "Text", "RichText", "Image", "Input", "Canvas"] }
  ]
}
```

- `elements` lists every tag. A `definition: true` tag (`Theme`, `Class`, `Var`, `Animation`, `Keyframe`, `Span`) isn't an
  element in the tree; its own attributes are listed in `attributes` on the element entry.
- `attributes` lists every attribute for the elements that aren't definitions, with where it applies.
- Build the property inspector from it: one section per `group`, a row per attribute, filtered by the selected
  element's tag (`appliesTo`).
- `states` lists what a rule can depend on (`hover`, `active`, `focus`, and the responsive `compact`, `medium`, `expanded`,
  `portrait`, `landscape`), and `stateProperties` the properties such a rule can set: together they make a "rules" editor
  (`hover:compact:background`). `triggers` lists the `events` and `actions` an `on:<event>` attribute takes, for a trigger
  editor; the designer reads and writes the action text with the grammar in [Triggers](#triggers).
- Hooks: every `emit(name)` in a layout is a name the program listens for, so a tool can list them (the designer puts them
  in the C++ header and the web page). To preview triggers, drive the canvas with real pointer input
  (`pincel_canvas_set_input`) and read `pincel_canvas_take_event` after each frame; a trigger needs a press and a
  release in *separate* frames to count as a click.

### Which control for which `type`

| `type` | Control |
|---|---|
| `color` | color picker with alpha, plus a text box; a way to pick a `$variable` |
| `px`, `int` | number spinner (`px` is 0 or more, `int` can be negative), drag-to-scrub |
| `number`, `fraction` | number spinner or slider; `fraction` is 0 to 1 and can be shown as a percentage |
| `bool` | checkbox |
| `string`, `text` | text box |
| `enum:a\|b\|c` | dropdown of the choices |
| `time` | number with `s` / `ms` |
| `angle` | number with a dial |
| `extent` | a segmented control: `auto` / px / `%` / `fill`, with a number box for the last two |
| `sides` | one box, with a linked/unlinked toggle that expands to top, right, bottom, left (the `:top`... parts) |
| `radii` | the same, for four corners |
| `shadow`, `gradient`, `text-shadow`, `transition`, `animation` | a compound editor (below); the shorthand is what it writes |
| `anchor`, `target`, `dock` | a target picker (`parent`, `screen`, or a sibling chosen from a list) plus an edge picker |

**Families.** An attribute with a colon is a part of the attribute before it (`padding:x` is a part of `padding`;
`anchor:left` is one of the anchors). Show one control for the family, with the parts as its "advanced" mode.

### Reading and writing

- **Edit the XML, not the tree.** Keep your own XML document model so comments, ordering and indentation survive
  (Pincel's parser drops comments), and check your output by loading it.
- **Emit canonical values.** Write the shortest correct form: `padding="8"` rather than four parts when all sides
  are equal; the list form when they aren't. Write only what differs from the default, which the schema's `default`
  tells you. Never write an attribute the schema doesn't list: unknown attributes are an error.
- **The shorthand replaces the parts.** If an element has `padding="8"` and the user edits the top, write
  `padding="2 8 8 8"` (or add `padding:top="2"` after it), not `padding:top` *before* the shorthand, which would be
  replaced.
- **Definitions** (`Var`, `Animation`, `Theme`) go directly inside `<Canvas>` and can be listed in any order. Offer them as
  panels: a variables table, an animation editor, a style-rules editor. Let any color field pick a variable (`$accent`).

### Live preview

1. Serialize the document and call `canvas->LoadFromString(xml, baseDir)`.
2. If it returns `false`, show `Pincel::LastError()` in a problems panel (one problem per line, `file:line:column:
   message`) and **leave the previous picture on screen**: loading is all-or-nothing, so the canvas still shows the last
   good state. Map `line:column` back to the node you serialized to highlight it.
3. Call `canvas->Draw()` or `DrawCommands()` as usual.

Reloading everything on each change is fine for hand-sized layouts. For continuous drags (resizing, moving), apply the
change with `element->Set(...)` for the frame and write the XML on release; that avoids a reload per mouse move.

### Selecting things on the canvas

- The tree you get from a layout mirrors the file: the `i`-th child of the canvas's root is the `i`-th *element* (not
  definition) inside `<Canvas>`, and the same goes for the children of any Stack or Button (a Button's loose text is a
  `Text` child, in order). So an editor can map a clicked element to its XML node by index with `Child(i)` and
  `Parent()`.
- `Element::GetRect()` is the element's border box in canvas pixels as of the last draw (scroll and translation applied),
  for drawing selection outlines and handles.
- To find elements from your own code, give them ids: `Canvas::Find` returns the first element with an id. An editor can
  add `id`s to everything it wants to select, but should strip the ones it made up when it saves.
- Hit-testing the canvas itself: `Element::IsHovered()` works for the element under the cursor, and the mouse can be moved
  and clicked through `Canvas::SetInput`, so an editor can run the layout in a "preview" mode with a live mouse.

### What gestures should write

| Gesture | Writes |
|---|---|
| Drag in a stack | reorders the element among its siblings (move the XML node) |
| Resize handle | `width` / `height` in pixels; double-click for `auto`; drag with a modifier for `%` or `fill` |
| Move a placed element | `inset:left` / `inset:top` (or the right / bottom side, whichever it is nearest) |
| Drag a placed element to a border or edge | `dock` (or the matching `anchor:` attributes) |
| Drag near a sibling's edge | `anchor:left="@id.right"`, `below="@id"` and so on (the sibling needs an id: add one) |
| Drag a handle between two anchors | `anchor:biasX` / `anchor:biasY` |
| Alt-drag to nudge visually | `translateX` / `translateY` |
| A "link" toggle on spacing | the shorthand list, instead of the parts |

### Validation the editor should do early

The loader reports these, but an editor can stop them before they happen: ids that anchors refer to must exist among
the element's siblings; no anchor loops; `weight` and `fill` only matter in a stack that has a length of its own;
`overflow="scroll"` needs a size; percentage heights need a parent with a height; `src` paths exist. Anchor targets
should be offered as a list of the siblings that have ids.

### Animation timeline

An `<Animation>` is a duration, easing and a list of keyframes at `0..1` each with some of
`opacity translateX translateY scale width height cornerRadius background borderColor foreground` (and an `easing` per keyframe), so a timeline with a row per property is a good fit. To scrub
it, draw once at time 0 so the animation starts there, then `canvas->SetTime(t)` and draw again (the
`xml_demo` example does exactly this). Use a different `Canvas` clock only for the preview.

### Things the editor shouldn't expect

Pincel's loader keeps no comments, doesn't preserve unknown attributes (they are errors), doesn't merge duplicate theme
rules into one, and renumbers nothing: what the editor writes is what loads.

## Coming from Android or CSS

| Android | Pincel |
|---|---|
| `LinearLayout` vertical / horizontal | `<Stack>` / `<Row>` |
| `wrap_content` / `match_parent` | `width="auto"` / `width="fill"` |
| `layout_weight` | `weight` |
| `layout_margin` / `padding` | `margin` / `padding` |
| `gravity` | `alignItems` (on the container) |
| `layout_gravity` | `alignSelf` |
| `RelativeLayout`: `alignParentRight` | `anchor:right="parent"` (or `dock="right"`) |
| `layout_below`, `layout_above`, `layout_toRightOf`, `layout_toLeftOf` | `below="@id"`, `above="@id"`, `rightOf="@id"`, `leftOf="@id"` |
| `layout_centerInParent` | `dock="center"` |
| `ConstraintLayout`: `layout_constraintStart_toEndOf` | `anchor:left="@id.right"` |
| `layout_constraintHorizontal_bias` | `anchor:biasX` |
| `alpha` | `opacity` |
| `translationX` / `translationY` | `translateX` / `translateY` |
| `elevation` | `shadow` |
| `ObjectAnimator` | `<Animation>` with `<Keyframe>`s |
| `values-sw600dp` / `layout-land` resource folders | `compact:` / `medium:` / `expanded:` and `portrait:` / `landscape:` on any property |
| `OnClickListener` / `android:onClick` | `on:click="emit(name)"`, read with `PollEvent()` |
| `Switch` / `Spinner` | `<Switch>` / `<Select>` |
| `minWidth`, `maxWidth` ... | the same |

| CSS | Pincel |
|---|---|
| `width: 50%` | `width="50%"` |
| `flex: 1` / `flex-grow` | `weight="1"` |
| `align-items` / `align-self` | `alignItems` / `alignSelf` |
| `position: absolute` / `fixed` + `top` `left` | `position="absolute"` / `"fixed"` + `inset:top` `inset:left` |
| `inset: 0` | `inset="0"` |
| `border-radius: 8px 8px 0 0` | `cornerRadius="8 8 0 0"` |
| `box-shadow: 0 4px 12px #0006` | `shadow="0 4 12 #00000066"` |
| `linear-gradient(120deg, a, b)` | `gradient="a b 120"` |
| `opacity` | `opacity` |
| `transform: translate(..)` | `translateX` / `translateY` |
| `transition: 0.2s ease-out` | `transition="0.2s ease-out"` |
| `animation: pop 0.3s` and `@keyframes` | `animation="pop 0.3s"` and `<Animation>` |
| `var(--accent)` | `$accent` |
| `.card { }` | `<Class name="card">` and `classes="card"` |
| `:hover`, `:active`, `:focus` | `hover:background`, `active:opacity`, `focus:borderColor` (any property in the list under [States](#states)) |
| `@media (max-width: 600px)` | `compact:` (`compactBelow` moves it); `@media (orientation: portrait)` is `portrait:` |
| `@media (min-width: 900px)` | `expanded:` (`expandedFrom` moves it) |
| `onclick`, `addEventListener` | `on:click="emit(name)"`, and `ui.on("name", ...)` in the browser |
| `transition-timing-function: cubic-bezier(..)`, `steps(n)` | the same, in `transition` and `animation` |
| `pointer-events: none` | `pointerEvents="none"` |

## Limits and what is not here yet

- A Select opens in place (it pushes what is below it down) instead of floating over it, because there are no overlay layers yet.
  A Switch and a Select don't take keyboard focus.
- Opacity is applied to each thing drawn, not to the finished group (see [Opacity, movement and effects](#opacity-movement-and-effects)).
- `transition` covers sizes only between two fixed values; shadows and gradients change at once, and keyframes don't animate them.
  There is no `rotate`: it needs a renderer that can draw tilted boxes.
- Triggers run on events the element can notice (the list under [Triggers](#triggers)); there is no timer event, no `on:scroll`
  and no condition inside a trigger. Keep logic in the host and use `emit`.
- A responsive `visible` or `orientation` overwrites what code set on the element while its states hold.
- States (`hover:`, `active:`, `focus:`) exist for the properties listed under [States](#states), not for everything (not
  anchors, position or colors of a Switch's knob). Other changes come from code or an animation.
- Anchors target siblings, `parent` and `screen`, not an element elsewhere in the tree.
- The built-in Sans and Mono have a regular and a bold face, so `fontWeight` is bold from 600 up in them. Families you load
  can have any number of weights (see `docs/fonts.md`), and the closest weight is used.
- Gradients have two colors and are linear. (A third stop would not fit the draw command a GPU renderer already reads.)
- Texture-based drawing (`Canvas::Draw`) draws every pixel on the CPU; for big canvases use the GPU path
  (`BuildDrawData`), which carries everything above.
- Per-corner radii are drawn exactly by the CPU rasterizer. A GPU renderer that draws one radius per box uses the
  largest (`DrawCommand::radius`); one that wants all four reads `DrawCommand::radii`.
