# Pincel
Pincel (Spanish for 'paintbrush') is a performant retained-mode UI rendering engine for video games and desktop applications. It is designed to be fast, easy to use, and scales with larger projects. It is written in C++ and Rust.

This project was created to replace Dear ImGui in Volcano Client, my Minecraft client also written in C++.

## Documentation
Guides are in [`docs/`](docs/README.md): [XML layouts](docs/XML.md) (elements, includes and stylesheets, animation, responsive states, triggers and hooks, and a reference of every attribute), [Pincel in the browser](docs/web.md) (WebAssembly), [the optional web server](docs/server.md) (live updates, hosting, proxying), display scale (DPI/Retina), state styles (`hover:` and friends), fonts and TrueType Collections, cursors and shortcuts, smooth scrolling, and headless testing. The [Pincel Layout Designer](../Pincel-LayoutApp) is a visual editor for the XML.

## How does it work?
First, there are three concepts you'll need to understand:
- Texture: An image stored on your GPU (Graphics Processing Unit) and shown on your screen in some way.
- Canvas: This has many meanings, but with Pincel it represents a set of elements that should be drawn to your screen.
- Element: In Pincel, an element is either a container (holds other elements) or a type of content such as text, images, etc.

There are two ways you'll interact with Pincel to draw your UIs:

### Elements
When you want to tell Pincel what you want to draw, you add a type of `Element` to the `Canvas`.
Pincel provides the following built-in Elements:
- `Text`: Draws text using style rules included in the Element, such as font, size, weight, color, etc.
- `RichText`: Text in runs that look different (a color, bold, italic, underline), wrapped together as one piece, such as a chat line.
- `Image`: Draws a texture from a provided image buffer, or reads a buffer from a provided file path.
- `Stack`: A container that organizes its children in order, either vertically or horizontally (`Row` and `Column` in XML).
- `Button`: A clickable container, such as a button that sends you to another page. It looks like a button already (rounded, lighter under the cursor, darker while pressed), and you read clicks with `WasClicked()`.
- `Input`: An interactable element that allows users to type text or numbers in one or more lines.
- `Switch`: A pill that toggles between ON and OFF when clicked, sliding its knob across.
- `Select`: Shows the picked option, and opens to show all of them when clicked. Its choices are `Option` elements.

Elements are stored in heap memory as a tree, like this:
```text
+------------------------+
|         Button         |
| Click: WasClicked()    |
| Style: { ... }         |
+------------------------+
    |                |
Image(...)      Text("...")
```

In C++, an `Element` is a small handle to an element that lives in the tree (which Rust owns), so it is cheap to copy and safe to keep after the element is removed (`IsValid()` says whether it still exists). New kinds of element are not something you can define from C++ yet; they are added to the Rust core (`ElementKind`).

There are two ways to get stuff in your tree:
- **Programatically:** Use the C++ API on `Canvas::Root()`, such as `root.AddText("...").SetFontSize(24)`, or `element.Set("padding", "8 12")`, which takes any attribute the XML does. Because the C++ API wraps the Rust core, you can also use Rust and link against the crate.
- **Declaratively:** Call `Pincel::Canvas::LoadFrom("...")` to load a whole tree from an XML file path (or `LoadFromString` for XML in memory). Both return `false`, and set `Pincel::LastError()` to every mistake in the file with its line and column, if the file is wrong, and then change nothing.

If using the XML approach, here is an example:
```xml
<!-- Only text properties are inherited by children, so all the text below is also light-on-dark, unless a child sets a value (or says "inherit" to take its parent's back). -->
<Canvas background="#262626" foreground="#f7f7f7">
	<!-- Variables are used as $name in any attribute value. -->
	<Var name="accent" value="#0060cb"/>

	<!-- Defines the base style properties for each element, and named classes. -->
	<Theme>
		<!-- These tags don't actually make an element, they are base styles because they are inside a <Theme> tag. That's also why they are self-closing here. -->
		<!-- Properties that have a colon after them are parts of the property before it: padding:base, padding:x, padding:y and padding:top/right/bottom/left. A part that is more specific wins (sides, then x and y, then base). -->
		<!-- A state like hover, active (or pressed) or focus can go on any property, in either order: background:hover and hover:background mean the same thing, and so does hover:opacity="0.8". They fade with the element's transition. Border width, colors, radius and opacity only repaint (the border draws inside the box, so nothing moves); padding, margin, gap, width, height and font size relayout. -->
		<Button background="$accent" background:hover="#2282ed" foreground="#f7f7f7" margin:top="8" alignItems:x="center" alignItems:y="center" padding:base="8" padding:x="12" cornerRadius="8" transition="0.12s ease-out"/>
		<!-- An element opts into a class with classes="..." (and the class can be limited to one element with for="Button"). -->
		<Class name="muted" foreground="#a9a9a9"/>
	</Theme>
	<Stack orientation="vertical">
		<Text fontSize="24" fontWeight="600" margin:bottom="8">Hello, World!</Text>
		<Text classes="muted">This page was created with XML and Pincel.</Text>
		<!-- Accessed with Canvas::Find("myButton") -->
		<Button id="myButton">
			<Text>Surprise Button</Text>
		</Button>
	</Stack>
</Canvas>
```

XML can do more than set a color and a size. Elements can be **faded** (`opacity`), **moved** (`translateX`, `translateY`), given **shadows**, **gradients** and a different radius on each corner, **animated** (transitions, and keyframe animations with `<Animation>`), and **attached** to each other or to the borders of the window the way Android's `RelativeLayout` and `ConstraintLayout` do (`anchor:left="@sidebar.right"`, `below="@title"`, `dock="bottom horizontal"`). Sizes can be pixels, percentages, `fill`, or a share of the room left (`weight`), with `minWidth` and `maxWidth` limits, and `margin` and `padding` can be given per side.

Beyond that, a layout can **respond** to the canvas and to the user, without any code:

- **Responsive:** every element can depend on the canvas size and shape (`compact:`, `medium:`, `expanded:`, `portrait:`, `landscape:`), so one file reflows from a phone to a desktop: `<Row compact:orientation="vertical" compact:gap="8"><Stack compact:visible="false"/></Row>`.
- **Triggers and hooks:** `on:click="toggle(#drawer); play(pop); emit(opened)"` runs actions when something happens to an element (hover, press, click, focus, show, hide, change). `emit` is a hook the program reads with `canvas->PollEvent()`.
- **Richer animation:** keyframes can animate `width`, `height`, `cornerRadius` and `scale`, each with its own easing (`spring`, `bounce`, `cubic-bezier(...)`, `steps(n)`...), and `<Defaults>` declares a house style for every element once.
- **Include and themes:** `<Include src="parts/header.xml"/>` puts another file (elements, variables, animations, a theme) where it stands, and a `theme.xml` `<Stylesheet>` with `<Variant>`s (dark, light...) restyles a layout: `<Stylesheet src="theme.xml" variant="dark"/>`.
- **Live variables:** a program (or a server pushing updates in real time) sets `$variables` and the layout follows: `canvas->SetVariable("score", "120")`, `canvas->SetVariant("light")`. The optional Rust web server hosts the web build, pushes those updates to every page and proxies other web apps.
- **Components:** [a library of ready-made components](docs/components.md) after JiniesLuna (buttons, chips, cards, lists, fields, navigation, feedback, dialogs and sheets), light and dark themes, a `<Modal>` element and `autoHide`; `web/index.html` is the showcase.
- **Switch and Select** elements, and a default layout a host declares once (`canvas->SetDefaultLayout("ui/home.xml")`).

Everything is described in [docs/XML.md](docs/XML.md): every element and attribute (generated from the table the loader uses, so it stays right), how layout, anchors, opacity and animation behave, and what a visual editor needs. A complete example is [src/pincel/rust/examples/layouts/showcase.xml](src/pincel/rust/examples/layouts/showcase.xml).

### In the browser

The same engine builds to WebAssembly (`powershell scripts\build_web.ps1`), so a layout runs in a web page: `web/pincel.js` loads `pincel.wasm`, draws into a `<canvas>`, forwards the mouse, touch and keyboard, and delivers hooks to JavaScript (`ui.on("opened", ...)`). See [docs/web.md](docs/web.md). The Pincel Layout Designer exports a ready-to-serve page (HTML, layout, loader and wasm) with one click.

### Textures
Pincel is not an engine that does the whole stack for you. Because Pincel is designed to be embedded, your application handles the graphics backend, while Pincel gives you the pixels or the draw data to render. (There is also an optional managed OpenGL window, `Pincel::CreateWindow()`, that does the graphics for you; the example application uses it.)
For the same reason, you also need to provide the input data Pincel uses to handle interactions.

There are three ways to get what Pincel drew:
- `Canvas::Draw()` rasterizes on the CPU into a `Texture` (RGBA8, premultiplied alpha) that you upload and draw as one quad. It only redraws, and tells you which rectangle changed, when something did.
- `Canvas::BuildDrawData()` gives vertices, indices and image and glyph atlas views, for a renderer that draws the boxes, glyphs and images on the GPU itself (gradients and opacity are in the vertex colors).
- `Canvas::DrawCommands()` gives the raw command list (the C `PincelDrawCmdList`).

Here is an example that describes what you need to do each frame:
```cpp
#include <Pincel/Pincel.hpp>
#include <cstdio>

using namespace Pincel;

Canvas canvas;
std::uint64_t uploadedVersion = 0;

// You call this in another file.
void MyInit(std::uint32_t width, std::uint32_t height) {
	Pincel::Init(); // Checks the pincel library is the version these headers are for.
	canvas.SetSize(width, height); // Usually the size of your framebuffer.
	canvas.SetBackground(Color::Hex("#262626"));
	if (!canvas.LoadFrom("pages/index.xml")) { // The example above.
		std::string_view why = Pincel::LastError(); // Every mistake, one per line: file:line:column: message
		std::fprintf(stderr, "%.*s\n", static_cast<int>(why.size()), why.data());
	}
}

// Called each frame by your graphics handler.
void MyDrawMethod() {
	// Provide inputs.
	MouseInput mouse; // x and y are in canvas pixels
	KeyboardInput keyboard;
	// ...fill them in from your own input system...
	canvas.SetInput(mouse, keyboard);

	// Rasterize a texture from Pincel.
	Texture* texture = canvas.Draw();
	if (texture->version != uploadedVersion) {
		// ...upload `texture->data` (or only `texture->dirty`) to the GPU...
		uploadedVersion = texture->version;
	}

	// Read what the user did to the elements.
	if (auto button = canvas.Find("myButton"); button && button->WasClicked()) {
		// ...
	}

	// Keep drawing while a transition or animation is running; an idle frame costs almost nothing.
	bool needsAnotherFrame = canvas.IsAnimating();
}
```

## Using Pincel
If you are convinced by the stuff above, you'll be happy to know that Pincel is tiny!
To use it, you have two options:
1. **Linking:** Build Pincel as a shared library (`-DPINCEL_BUILD_SHARED=ON` gives pincel.dll or pincel.so) and add it to your build system's link targets. `Pincel::Init()` refuses to start if the library and your headers are not the same version.
2. **Bundling:** Build it as the static library it is by default (pincel.lib or libpincel.a) and link that, with the header files from `src/pincel/cpp/include` in your include path.

You need a Rust toolchain (cargo, which builds the core) and a C++20 compiler (the build files expect clang with Ninja: `scripts/CMake.ps1`, then `scripts/build.ps1`).

If you need help getting started, just clone this repo, which creates an example desktop application (a notes app) with GLFW and OpenGL, and a benchmark.


## Using Pincel from Rust
The core is a normal Rust crate (`pincel_core`, in `src/pincel/rust`), so a Rust program can build its UI directly, without the C++ API or a DLL:
```toml
[dependencies]
pincel_core = { path = "../Pincel/src/pincel/rust", default-features = false }

# Pincel rasterizes every pixel on the CPU, which is unusably slow unoptimized. The profile settings in Pincel's own
# Cargo.toml don't apply to a dependency, so ask for them in your workspace.
[profile.dev.package.pincel_core]
opt-level = 3
```
`default-features = false` turns off the `ffi` feature, the C ABI that `pincel.dll` and the C++ API are built on, so those `pincel_*` symbols don't end up in your own binary or DLL. See `src/pincel/rust/examples/hello.rs` (`cargo run --example hello --no-default-features`) for a UI built in Rust and rasterized to a PNG, and `src/pincel/rust/examples/xml_demo.rs` (`cargo run --example xml_demo --no-default-features -- layouts/showcase.xml out.png 640 480 0.4`) for one loaded from XML with `canvas.load_xml_file(path)`.

One rule: don't hand a `Canvas` between your Rust copy of Pincel and a `pincel.dll`. Each copy has its own element registry, fonts and flags, so pointers and ids from one mean nothing to the other. Pass pixels or draw commands across instead.
