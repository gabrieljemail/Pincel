//! Loading a canvas from an XML layout file, and describing what such a file can say.
//!
//! ```
//! use pincel_core::canvas::Canvas;
//!
//! let mut canvas = Canvas::new();
//! canvas.load_xml(r##"
//!     <Canvas background="#262626" foreground="#f7f7f7">
//!         <Theme>
//!             <Button background="#0060cb" background:hover="#2282ed" cornerRadius="8" padding="8 12"/>
//!         </Theme>
//!         <Stack gap="8" padding="16">
//!             <Text fontSize="24" fontWeight="bold">Hello, World!</Text>
//!             <Button id="go"><Text>Go</Text></Button>
//!         </Stack>
//!     </Canvas>
//! "##, std::path::Path::new(".")).unwrap();
//! assert!(canvas.root.find("go").is_some());
//! ```
//!
//! `docs/XML.md` describes every element and attribute. The same table of attributes drives the loader and
//! [`schema_json`], so a tool that reads the schema always matches what the loader accepts.

pub mod attrs;
pub mod include;
mod load;
pub mod value;
pub mod xml;

pub use include::LoadOptions;
pub use load::{Diagnostic, LoadError, Page};

use std::fmt::Write;
use std::path::Path;

/// Reads a layout and returns it as a [`Page`], without touching any canvas. `file` is only for error messages, and
/// `base_dir` is what an image's `src` is relative to.
pub fn load(source: &str, base_dir: &Path, file: Option<&str>) -> Result<Page, LoadError> {
    load::load(source, base_dir, file)
}

/// Sets one attribute on an element that is already in a tree, exactly as the same attribute in a layout file would
/// (so `"opacity"`, `"0.5"`, or `"anchor:left"`, `"@sidebar.right"`). `base_dir` is what an image's `src` is relative
/// to. On a bad name or value nothing is changed for that attribute and the reason comes back. Attributes that go
/// together, like `dock` and `dock:to`, are set one call at a time, so each call settles on its own.
pub fn set_attribute(el: &mut crate::element::Element, name: &str, value: &str, base_dir: &Path) -> Result<(), String> {
    set_attribute_with(el, name, value, base_dir, false)
}

/// [`set_attribute`] using only the attribute table, so a name the table doesn't have is an error rather than something the
/// style system (state styles, other spellings) is asked about. The style system's own fallback uses this.
pub fn set_attribute_from_table(el: &mut crate::element::Element, name: &str, value: &str, base_dir: &Path) -> Result<(), String> {
    set_attribute_with(el, name, value, base_dir, true)
}

fn set_attribute_with(el: &mut crate::element::Element, name: &str, value: &str, base_dir: &Path, table_only: bool) -> Result<(), String> {
    use crate::element::ElementKind;
    let kinds = match el.kind {
        ElementKind::Stack(_) if matches!(el.widget, crate::element::Widget::Switch(_)) => attrs::SWITCH,
        ElementKind::Stack(_) if matches!(el.widget, crate::element::Widget::Select(_)) => attrs::SELECT,
        ElementKind::Stack(_) if matches!(el.widget, crate::element::Widget::Modal(_)) => attrs::STACK | attrs::MODAL,
        ElementKind::Stack(_) => attrs::STACK,
        ElementKind::Button(_) => attrs::BUTTON,
        ElementKind::Text(_) => attrs::TEXT,
        ElementKind::Image(_) => attrs::IMAGE,
        ElementKind::Input(_) => attrs::INPUT,
        ElementKind::Rich(_) => attrs::RICH,
    };
    let animations = std::collections::HashMap::new();
    let mut build = attrs::Build::new(el, kinds, base_dir, &animations);
    build.table_only = table_only;
    attrs::apply(&mut build, name, value, true)?;
    build.finish()?;
    crate::dirty::invalidate();
    Ok(())
}

/// What each element a layout can contain is, and what goes inside it.
struct TagInfo {
    tag: &'static str,
    /// The attribute kinds that apply to it, or 0 for a definition (which has attributes of its own).
    kinds: u16,
    contains: &'static str,
    doc: &'static str,
    /// For a definition: the attributes it takes, as `(name, description)`.
    own: &'static [(&'static str, &'static str)],
}

const TAGS: &[TagInfo] = &[
    TagInfo { tag: "Canvas", kinds: attrs::STACK | attrs::CANVAS, contains: "elements and definitions", doc: "The root of a layout file. Its attributes style the canvas: `background` is the canvas's own color, and `foreground`, `fontSize` and the other text attributes are inherited by everything. Definitions (`Var`, `Animation`, `Theme`) go directly inside it.", own: &[] },
    TagInfo { tag: "Stack", kinds: attrs::STACK, contains: "elements", doc: "A container that lays its children out one after another, vertically by default.", own: &[] },
    TagInfo { tag: "Row", kinds: attrs::STACK, contains: "elements", doc: "A Stack that is horizontal by default.", own: &[] },
    TagInfo { tag: "Column", kinds: attrs::STACK, contains: "elements", doc: "Another name for a vertical Stack.", own: &[] },
    TagInfo { tag: "Button", kinds: attrs::BUTTON, contains: "elements or text", doc: "A clickable container with a look of its own (rounded, lighter under the cursor, darker while pressed). Text written inside becomes its label.", own: &[] },
    TagInfo { tag: "Switch", kinds: attrs::SWITCH, contains: "nothing", doc: "A pill that is on or off. Clicking flips it and slides its knob across. `background` is the track when off, `accent` when on, `foreground` the knob; it is 44 by 24 unless it has a size.", own: &[] },
    TagInfo { tag: "Select", kinds: attrs::SELECT, contains: "Option elements", doc: "Shows the picked option, and opens to show all of them when clicked (give it a `width` so it keeps one size). Clicking an option picks it; a press anywhere else closes it.", own: &[] },
    TagInfo { tag: "Modal", kinds: attrs::STACK | attrs::MODAL, contains: "elements", doc: "A dialog layer: a scrim (its `background`, dim black by default) over the whole canvas with its content centered on top. Hidden until opened (`open(#id)` from a trigger, or `open=\"true\"`). Clicking the scrim or pressing Escape closes it unless `dismiss=\"false\"`. Put the dialog itself inside as an ordinary element.", own: &[] },
    TagInfo { tag: "Option", kinds: attrs::TEXT, contains: "text", doc: "One choice in a Select: Text with room around it, lighter under the cursor.", own: &[] },
    TagInfo { tag: "Text", kinds: attrs::TEXT, contains: "text", doc: "Text in the inherited font, wrapped to the room it has.", own: &[] },
    TagInfo { tag: "RichText", kinds: attrs::RICH, contains: "Span elements and text", doc: "Text in runs that look different, wrapped together as one piece of text.", own: &[] },
    TagInfo { tag: "Image", kinds: attrs::IMAGE, contains: "nothing", doc: "A PNG or JPEG file drawn into the element's box.", own: &[] },
    TagInfo { tag: "Input", kinds: attrs::INPUT, contains: "nothing", doc: "A field the user types into.", own: &[] },
    TagInfo { tag: "Span", kinds: 0, contains: "text", doc: "A run of text inside RichText.", own: &[("foreground", "The text color (`color` also works)."), ("fontWeight", "A weight from 100 to 900, or a word like bold."), ("fontStyle", "normal or italic."), ("underline", "Draws a line under the text."), ("strikethrough", "Draws a line through the text.")] },
    TagInfo { tag: "Theme", kinds: 0, contains: "style rules", doc: "Base styles. Inside it, an element name (like `Button`) with attributes is a style for every element of that name, and `Class` is a style an element opts into with `classes`.", own: &[] },
    TagInfo { tag: "Defaults", kinds: 0, contains: "nothing", doc: "Attributes for every element that can take them, as the lowest-priority style: the Theme, classes and the element's own attributes all win over it. Goes directly inside Canvas (or a Theme).", own: &[] },
    TagInfo { tag: "Include", kinds: 0, contains: "nothing", doc: "Puts another XML file here: elements, `Var`s, `Animation`s, a `Theme`, `Defaults`, or a whole `Canvas` or `Stylesheet`. Paths are relative to the file that includes it.", own: &[("src", "The path of the file to include."), ("variant", "For a stylesheet: which `Variant` to use (otherwise the host's choice, then the stylesheet's `default`).")] },
    TagInfo { tag: "Stylesheet", kinds: 0, contains: "Var, Animation, Theme, Defaults and Variant elements", doc: "As an element in a layout, another spelling of `Include` for a theme file. As the root of a file, a stylesheet: shared definitions, plus `Variant`s (dark, light...) one of which is chosen when it is included.", own: &[("src", "The path of the stylesheet to include (when used as an element)."), ("variant", "Which `Variant` to use (when used as an element)."), ("default", "(On the root of a stylesheet file) the variant used when nothing else chooses.")] },
    TagInfo { tag: "Variant", kinds: 0, contains: "Var, Animation, Theme and Defaults elements", doc: "One look of a stylesheet (`dark`, `light`, `compact`...), written inside its root. Its definitions apply only when it is the chosen variant.", own: &[("name", "What `variant` and the host call it.")] },
    TagInfo { tag: "Class", kinds: 0, contains: "nothing", doc: "A named style rule, inside a Theme. Its other attributes are the style.", own: &[("name", "What an element puts in `classes` to use it."), ("for", "Only applies to elements of this name, when set.")] },
    TagInfo { tag: "Var", kinds: 0, contains: "nothing", doc: "A named value, used as `$name` in any attribute value. Goes directly inside Canvas (or a Theme).", own: &[("name", "Letters, digits and `_`."), ("value", "What `$name` is replaced with. It can use earlier variables.")] },
    TagInfo { tag: "Animation", kinds: 0, contains: "Keyframe elements", doc: "A named keyframe animation, played by an element's `animation`. Goes directly inside Canvas (or a Theme).", own: &[("name", "What `animation` refers to it by."), ("duration", "How long one run takes (the default for elements that don't say)."), ("delay", "How long to wait before starting."), ("easing", "The easing between keyframes."), ("iterations", "How many runs, or `infinite`."), ("direction", "normal, reverse, alternate or alternate-reverse."), ("fill", "none, forwards, backwards or both.")] },
    TagInfo { tag: "Keyframe", kinds: 0, contains: "nothing", doc: "How an element looks at a point in an Animation.", own: &[("at", "Where in the run: `0%` to `100%`, `from` or `to`."), ("opacity", "The opacity at that point."), ("translateX", "How far right, in pixels."), ("translateY", "How far down, in pixels."), ("scale", "How many times as big."), ("width", "The width in pixels (it takes room, so what is around it moves)."), ("height", "The height in pixels."), ("cornerRadius", "The corner radius in pixels."), ("easing", "The easing from this keyframe to the next, instead of the animation's."), ("background", "The background color."), ("borderColor", "The border color."), ("foreground", "The text color.")] },
];

/// The properties a state (`hover:`, `active:`, `focus:`) can change, written as in a layout (`hover:opacity="0.8"` or
/// `opacity:hover="0.8"`). They are the ones the style system supports; see `docs/state-styles.md`.
pub const STATE_PROPERTIES: &[&str] = &["background", "borderColor", "foreground", "cornerRadius", "borderWidth", "padding", "margin", "gap", "width", "height", "fontSize", "fontWeight", "opacity", "translateX", "translateY", "scale", "shadow", "gradient", "textAlign", "visible", "orientation"];

fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// How a type from the attribute table is written in the reference.
fn describe_type(ty: &str) -> String {
    if let Some(choices) = ty.strip_prefix("enum:") {
        return choices.split('|').map(|c| format!("`{c}`")).collect::<Vec<_>>().join(", ");
    }
    match ty {
        "color" => "color",
        "px" => "px (0 or more)",
        "int" => "whole number",
        "number" => "number",
        "fraction" => "0 to 1, or a percentage",
        "bool" => "`true` or `false`",
        "string" => "text",
        "time" => "time (`0.3s`, `300ms`)",
        "extent" => "px, percentage, `fill` or `auto`",
        "sides" => "1 to 4 values (top right bottom left)",
        "radii" => "1 to 4 px values (top-left top-right bottom-right bottom-left)",
        "shadow" => "`x y blur spread color`",
        "gradient" => "`from to angle`",
        "text-shadow" => "`dx dy color`",
        "transition" => "`time easing`",
        "animation" => "`name time easing delay count direction fill`",
        "anchor" => "`target` or `target.edge`",
        "target" => "`@id`, `parent` or `screen`",
        "dock" => "side words",
        "angle" => "degrees",
        other => other,
    }
    .to_string()
}

/// The attribute reference as Markdown tables, one per group, generated from the same table the loader uses. It is
/// pasted into `docs/XML.md` between its `BEGIN`/`END` markers, and a test fails if the two disagree. To update the
/// document, run `cargo run --example xml_reference --no-default-features` and paste what it prints.
pub fn reference_markdown() -> String {
    const GROUPS: &[&str] = &["Identity", "Content", "Layout", "Size", "Spacing", "Border", "Colors", "Shape", "Effects", "Text", "Placement", "Anchors", "Animation", "Responsive", "Interaction"];
    let table = attrs::table();
    let cell = |text: &str| text.replace('|', r"\|");
    let mut out = String::new();
    for group in GROUPS {
        let defs: Vec<&attrs::AttrDef> = table.defs.iter().filter(|d| d.group == *group).collect();
        if defs.is_empty() {
            continue;
        }
        let _ = writeln!(out, "### {group}\n");
        out.push_str("| Attribute | Value | Default | Applies to | What it does |\n|---|---|---|---|---|\n");
        for def in defs {
            let default = if def.default.is_empty() { "\u{2014}".to_string() } else { format!("`{}`", def.default) };
            let _ = writeln!(out, "| `{}` | {} | {} | {} | {} |", def.name, cell(&describe_type(&def.ty)), cell(&default), attrs::kind_names(def.kinds), cell(def.doc));
        }
        out.push('\n');
    }
    out
}

/// Everything a layout file can say, as JSON, for tools (a visual editor, say) to build their forms from: the elements
/// and what goes in them, and every attribute with its type, group, default, description and the elements it applies
/// to. Types are the strings documented on [`attrs::AttrDef::ty`]; `enum:a|b|c` lists the choices.
pub fn schema_json() -> String {
    let mut out = String::from("{\"version\":1,\"elements\":[");
    for (i, tag) in TAGS.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"tag\":");
        json_string(&mut out, tag.tag);
        out.push_str(",\"contains\":");
        json_string(&mut out, tag.contains);
        out.push_str(",\"description\":");
        json_string(&mut out, tag.doc);
        out.push_str(",\"definition\":");
        out.push_str(if tag.kinds == 0 { "true" } else { "false" });
        out.push_str(",\"attributes\":[");
        for (j, (name, doc)) in tag.own.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            out.push_str("{\"name\":");
            json_string(&mut out, name);
            out.push_str(",\"description\":");
            json_string(&mut out, doc);
            out.push('}');
        }
        out.push_str("]}");
    }
    out.push_str("],\"states\":[\"hover\",\"active\",\"focus\",\"compact\",\"medium\",\"expanded\",\"portrait\",\"landscape\"],\"triggers\":{\"events\":[");
    out.push_str(&crate::trigger::EVENT_NAMES.iter().map(|(n, _)| format!("\"{n}\"")).collect::<Vec<_>>().join(","));
    out.push_str("],\"actions\":[\"play\",\"set\",\"toggle\",\"show\",\"hide\",\"emit\"]},\"stateProperties\":[");
    for (i, name) in STATE_PROPERTIES.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        json_string(&mut out, name);
    }
    out.push_str("],\"attributes\":[");
    for (i, def) in attrs::table().defs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str("{\"name\":");
        json_string(&mut out, def.name);
        out.push_str(",\"type\":");
        json_string(&mut out, &def.ty);
        out.push_str(",\"group\":");
        json_string(&mut out, def.group);
        out.push_str(",\"default\":");
        json_string(&mut out, def.default);
        out.push_str(",\"description\":");
        json_string(&mut out, def.doc);
        out.push_str(",\"appliesTo\":[");
        let applies: Vec<&TagInfo> = TAGS.iter().filter(|t| t.kinds & def.kinds != 0).collect();
        for (j, tag) in applies.iter().enumerate() {
            if j > 0 {
                out.push(',');
            }
            json_string(&mut out, tag.tag);
        }
        out.push_str("]}");
    }
    out.push_str("]}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_schema_lists_every_element_and_attribute() {
        let schema = schema_json();
        assert!(schema.starts_with("{\"version\":1,"));
        for def in &attrs::table().defs {
            assert!(schema.contains(&format!("\"name\":\"{}\"", def.name)), "{}", def.name);
        }
        for tag in TAGS {
            assert!(schema.contains(&format!("\"tag\":\"{}\"", tag.tag)), "{}", tag.tag);
        }
        assert!(schema.contains("\"type\":\"enum:vertical|horizontal\""));
        assert!(schema.contains("\"tag\":\"Switch\"") && schema.contains("\"tag\":\"Select\"") && schema.contains("\"tag\":\"Option\""));
        assert!(schema.contains("\"scale\""), "the state properties include scale");
    }

    #[test]
    fn the_schema_is_valid_json_with_strings_escaped() {
        let mut out = String::new();
        json_string(&mut out, "a \"b\" \\ \n \u{1}");
        assert_eq!(out, "\"a \\\"b\\\" \\\\ \\n \\u0001\"");
        // Balanced braces and brackets outside strings is a cheap check that nothing broke the structure.
        let schema = schema_json();
        let (mut depth, mut in_string, mut escaped) = (0i32, false, false);
        for c in schema.chars() {
            if in_string {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, '\\') => escaped = true,
                    (false, '"') => in_string = false,
                    _ => {}
                }
            } else {
                match c {
                    '"' => in_string = true,
                    '{' | '[' => depth += 1,
                    '}' | ']' => depth -= 1,
                    _ => {}
                }
                assert!(depth >= 0);
            }
        }
        assert_eq!((depth, in_string), (0, false));
    }

    #[test]
    fn the_reference_has_a_row_for_every_attribute() {
        let reference = reference_markdown();
        for def in &attrs::table().defs {
            assert!(reference.contains(&format!("| `{}` |", def.name)), "{}", def.name);
        }
        assert!(!reference.contains("\n\n\n"), "no blank runs");
    }

    #[test]
    fn the_reference_in_the_docs_is_up_to_date() {
        let docs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/XML.md")).replace("\r\n", "\n");
        let begin = "<!-- BEGIN GENERATED REFERENCE -->\n";
        let end = "<!-- END GENERATED REFERENCE -->";
        let (from, to) = (docs.find(begin).expect("docs/XML.md has the BEGIN marker") + begin.len(), docs.find(end).expect("docs/XML.md has the END marker"));
        assert_eq!(
            docs[from..to].trim(),
            reference_markdown().trim(),
            "the attribute reference in docs/XML.md is out of date: run `cargo run --example xml_reference --no-default-features` and paste its output between the markers"
        );
    }

    #[test]
    fn every_attribute_and_element_is_documented() {
        let docs = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/XML.md"));
        for def in &attrs::table().defs {
            assert!(docs.contains(&format!("`{}`", def.name)), "docs/XML.md doesn't mention the attribute `{}`", def.name);
        }
        for tag in TAGS {
            assert!(docs.contains(&format!("<{}", tag.tag)), "docs/XML.md doesn't mention <{}>", tag.tag);
        }
    }

    /// Every complete example in the documentation and the README (one that starts with the XML declaration or a
    /// `<Canvas>`, possibly after a comment, and doesn't include files) has to load.
    #[test]
    fn the_whole_documents_in_the_docs_load() {
        let files = [
            ("docs/XML.md", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../docs/XML.md"))),
            ("README.md", include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../README.md"))),
        ];
        for (name, text) in files {
            let text = text.replace("\r\n", "\n");
            let mut found = 0;
            for block in text.split("```xml\n").skip(1) {
                let block = block.split("```").next().unwrap();
                // Skip over leading comments to see what the document starts with.
                let mut start = block.trim_start();
                while let Some(rest) = start.strip_prefix("<!--") {
                    start = rest.split_once("-->").map_or("", |(_, after)| after).trim_start();
                }
                // An example that includes other files can't load on its own: those files are the reader's to write.
                let needs_files = start.contains("<Include") || start.contains("<Stylesheet src");
                if (start.starts_with("<?xml") || start.starts_with("<Canvas")) && !needs_files {
                    found += 1;
                    if let Err(error) = load(block, Path::new("."), Some(name)) {
                        panic!("an example in {name} doesn't load:\n{error}\n{block}");
                    }
                }
            }
            assert!(found >= 1, "{name} has a whole document to load");
        }
    }

    #[test]
    fn set_attribute_works_like_a_layout_attribute() {
        use crate::element::{Element, Orientation};
        let mut el = Element::stack(Orientation::Vertical);
        set_attribute(&mut el, "padding", "4 8", Path::new(".")).unwrap();
        assert_eq!(el.style.padding.resolve(), [4, 8, 4, 8]);
        set_attribute(&mut el, "dock", "bottom horizontal", Path::new(".")).unwrap();
        assert!(el.anchors.y.end.is_some() && el.anchors.x.start.is_some());
        assert!(set_attribute(&mut el, "dock:to", "parent", Path::new(".")).is_err(), "dock:to alone settles to nothing");
        assert!(set_attribute(&mut el, "src", "a.png", Path::new(".")).unwrap_err().contains("doesn't apply"));
        let before = crate::dirty::revision();
        set_attribute(&mut el, "gap", "3", Path::new(".")).unwrap();
        assert!(crate::dirty::revision() > before, "the canvas is told to draw again");
    }
}
