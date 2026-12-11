//! Turns a parsed layout file into an element tree.
//!
//! A file is read in two steps. First the definitions directly inside `<Canvas>` are collected, whatever their order:
//! `<Var>`s, then `<Animation>`s, then `<Theme>`s (whose values can use both). Then the elements are built, each from
//! its theme rules and then its own attributes. Every problem found is collected, with its line and column, so a file
//! with five mistakes reports five, and nothing is changed in the canvas unless the whole file is good.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use super::include::{self, LoadOptions};
use super::attrs::{self, Build, CANVAS, IMAGE, INPUT, RICH, SELECT, STACK, SWITCH, TEXT};
use super::value::{self, Parsed};
use super::xml::{self, Attr, Node, Pos, XmlElement};
use crate::anim::{AnimProps, Direction, FillMode, Keyframe, Keyframes, Timing};
use crate::element::{Element, ElementKind, Image, Orientation, TextSpan};
use crate::style::{Color, FontStyle};
use crate::text_input::InputKind;

/// One problem in a layout file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Everything that was wrong with a layout file. Loading changes nothing when this is returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadError {
    /// The file the layout came from, when it came from one.
    pub file: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl fmt::Display for LoadError {
    /// One problem per line, as `file:line:column: message`, which editors know how to jump to.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let file = self.file.as_deref().unwrap_or("<xml>");
        for (i, d) in self.diagnostics.iter().enumerate() {
            if i > 0 {
                writeln!(f)?;
            }
            write!(f, "{file}:{}:{}: {}", d.line, d.column, d.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for LoadError {}

/// A loaded layout, ready to be put in a canvas.
pub struct Page {
    /// Holds the style of the canvas's root, and everything that goes in it.
    pub root: Element,
    /// The canvas's own background color, when the file sets one.
    pub background: Option<Color>,
    /// The animations the file defines, which are also made available by name to the rest of the program.
    pub animations: Vec<Arc<Keyframes>>,
}

/// One attribute of a theme rule, as written.
struct Setting {
    name: String,
    value: String,
    pos: Pos,
}

struct ClassRule {
    /// Only applies to this tag, when set.
    tag: Option<String>,
    settings: Vec<Setting>,
}

#[derive(Default)]
struct Defs {
    vars: HashMap<String, String>,
    /// Values the host gave for variables; they win over the layout's own.
    overrides: std::collections::BTreeMap<String, String>,
    animations: HashMap<String, Arc<Keyframes>>,
    tag_rules: HashMap<String, Vec<Setting>>,
    class_rules: HashMap<String, Vec<ClassRule>>,
    /// The element types: from the theme's `<Element>`s and the host's registered ones. Each builds its base element with its
    /// own attributes, and the element it builds is named after it.
    element_types: HashMap<String, TypeDef>,
}

/// An element type: its name as written, the element it extends (a built-in tag or another type), and the attributes it sets by default.
#[derive(Clone)]
struct TypeDef {
    name: String,
    base: String,
    attrs: Vec<Attr>,
}

/// How deep `extends` may chain. Past this, the types are taken to loop.
const MAX_EXTENDS: usize = 8;

struct Ctx<'a> {
    defs: &'a Defs,
    base_dir: &'a Path,
    diags: &'a mut Vec<Diagnostic>,
    /// Whether the element being built is directly inside a `<Select>`, which is the only place an `<Option>` goes.
    in_select: bool,
}

impl Ctx<'_> {
    fn error(&mut self, pos: Pos, message: impl Into<String>) {
        self.diags.push(Diagnostic { line: pos.line, column: pos.column, message: message.into() });
    }
}

const KNOWN_TAGS: &str = "Stack, Row, Column, Button, Text, RichText, Image, Input, Switch, Select, Modal";

/// What a tag makes: the element, which attributes apply to it, and whether its children are other elements.
fn element_for(tag: &str) -> Option<(Element, u16)> {
    Some(match tag {
        "stack" | "column" => (Element::stack(Orientation::Vertical), STACK),
        "row" => (Element::stack(Orientation::Horizontal), STACK),
        "button" => (Element::button(Orientation::Horizontal), attrs::BUTTON),
        "text" => (Element::text(""), TEXT),
        "richtext" | "rich" => (Element::rich(Vec::new()), RICH),
        // The pixels are replaced when `src` is read.
        "image" => (Element::image(Image::from_rgba(1, 1, vec![0; 4]).unwrap()), IMAGE),
        "input" => (Element::input(InputKind::Text), INPUT),
        "switch" => (Element::switch(false), SWITCH),
        "select" => (Element::select(&[], 0), SELECT),
        "modal" => (Element::modal(), STACK | attrs::MODAL),
        // An option is only made inside a Select, which builds it itself.
        "option" => (Element::select_option(""), TEXT),
        _ => return None,
    })
}

fn is_definition(tag: &str) -> bool {
    matches!(tag, "theme" | "var" | "animation" | "class" | "keyframe" | "defaults")
}

/// Turns runs of whitespace into single spaces, and trims the ends.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Like [`collapse`], but an end that had whitespace keeps one space, so `Hello <Span>world</Span>` keeps its gap.
fn collapse_keeping_edges(text: &str) -> String {
    let body = collapse(text);
    if body.is_empty() {
        return if text.is_empty() { body } else { " ".to_string() };
    }
    let lead = if text.starts_with(char::is_whitespace) { " " } else { "" };
    let trail = if text.ends_with(char::is_whitespace) { " " } else { "" };
    format!("{lead}{body}{trail}")
}

/// Replaces `$name` with the variable's value (and `$$` with a dollar sign).
fn substitute(text: &str, pos: Pos, vars: &HashMap<String, String>, diags: &mut Vec<Diagnostic>) -> String {
    if !text.contains('$') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        if chars.peek().is_some_and(|&(_, n)| n == '$') {
            chars.next();
            out.push('$');
            continue;
        }
        let start = i + 1;
        let mut end = start;
        while let Some(&(j, n)) = chars.peek() {
            if n.is_alphanumeric() || n == '_' {
                end = j + n.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let name = &text[start..end];
        match vars.get(name) {
            Some(value) if !name.is_empty() => out.push_str(value),
            _ => {
                let message = if name.is_empty() { "a `$` has to be followed by a variable name (write `$$` for a dollar sign)".to_string() } else { format!("there is no <Var name=\"{name}\"> (variables are defined in the <Canvas>)") };
                diags.push(Diagnostic { line: pos.line, column: pos.column, message });
                out.push('$');
                out.push_str(name);
            }
        }
    }
    out
}

pub fn load(source: &str, base_dir: &Path, file: Option<&str>) -> Result<Page, LoadError> {
    load_with(source, base_dir, file, &LoadOptions::default())
}

/// [`load`], with values for variables and a choice of stylesheet variant from the host.
pub fn load_with(source: &str, base_dir: &Path, file: Option<&str>, options: &LoadOptions) -> Result<Page, LoadError> {
    let fail = |diagnostics: Vec<Diagnostic>| LoadError { file: file.map(str::to_string), diagnostics };
    let mut root = xml::parse(source).map_err(|e| fail(vec![Diagnostic { line: e.pos.line, column: e.pos.column, message: e.message }]))?;

    let mut diags = Vec::new();
    if matches!(value::word(&root.name).as_str(), "include" | "stylesheet") {
        return Err(fail(vec![Diagnostic { line: root.pos.line, column: root.pos.column, message: format!("a layout can't start with <{}>: put it inside a <Canvas>", root.name) }]));
    }
    let expansion = include::expand(&mut root, base_dir, options, &mut diags);
    let mut defs = Defs { overrides: options.vars.clone(), ..Defs::default() };
    // The host's types: named as the host wrote them, and built as their base.
    for (name, base) in &options.types {
        let key = value::word(name);
        if element_for(&key).is_some() || is_definition(&key) || key == "canvas" || key == "element" {
            diags.push(Diagnostic { line: 1, column: 1, message: format!("the host's element type `{name}` is already an element") });
            continue;
        }
        defs.element_types.insert(key, TypeDef { name: name.clone(), base: value::word(base), attrs: Vec::new() });
    }
    let is_canvas = value::word(&root.name) == "canvas";
    if is_canvas {
        collect_definitions(&root, &mut defs, &mut diags);
    }

    let mut root_el = Element::stack(Orientation::Vertical);
    root_el.style.pointer_events = crate::style::PointerEvents::None;
    let mut background = None;
    {
        let mut cx = Ctx { defs: &defs, base_dir, diags: &mut diags, in_select: false };
        if is_canvas {
            let (el, touched) = build_root(&mut cx, &root, root_el);
            root_el = el;
            if touched {
                background = Some(root_el.style.background);
                root_el.style.background = Color::TRANSPARENT;
            }
        } else {
            // Not a <Canvas>: the file is one element (a fragment), which goes in the canvas as it is.
            let mut child = Vec::new();
            if let Some(el) = build_element(&mut cx, &root) {
                child.push((el, root.pos));
            }
            let children = finish_children(&mut cx, child);
            for el in children {
                root_el.add_child(el);
            }
        }
    }

    if !diags.is_empty() {
        include::attribute(&mut diags, &expansion);
        diags.sort_by_key(|d| (d.line, d.column));
        diags.dedup();
        return Err(fail(diags));
    }
    let mut animations: Vec<Arc<Keyframes>> = defs.animations.into_values().collect();
    animations.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Page { root: root_el, background, animations })
}

// ---- Definitions -------------------------------------------------------------------------------

/// The elements a definition can be written directly inside: the canvas, or a theme.
fn definition_children(parent: &XmlElement) -> impl Iterator<Item = &XmlElement> {
    parent.elements()
}

fn collect_definitions(canvas: &XmlElement, defs: &mut Defs, diags: &mut Vec<Diagnostic>) {
    // Variables first, in the order written, so a variable can use an earlier one and everything else can use all.
    let var_sources = definition_children(canvas).flat_map(|c| {
        let inside_theme = (value::word(&c.name) == "theme").then(|| c.elements().collect::<Vec<_>>()).unwrap_or_default();
        std::iter::once(c).chain(inside_theme)
    });
    for x in var_sources.filter(|x| value::word(&x.name) == "var") {
        let allowed: &[&str] = &["name", "value"];
        reject_other_attrs(x, allowed, diags);
        let (Some(name), Some(raw)) = (x.attr("name"), x.attr("value")) else {
            diags.push(Diagnostic { line: x.pos.line, column: x.pos.column, message: "<Var> needs a `name` and a `value`".to_string() });
            continue;
        };
        let name = name.value.trim().to_string();
        // The host's value wins; otherwise the value as written (which can use the variables before it).
        let value = match defs.overrides.get(&name) {
            Some(given) => given.clone(),
            None => substitute(&raw.value, raw.pos, &defs.vars, diags),
        };
        if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
            diags.push(Diagnostic { line: x.pos.line, column: x.pos.column, message: format!("`{name}` isn't a usable variable name (letters, digits and `_`)") });
        } else if defs.vars.insert(name.clone(), value).is_some() && !include::is_included(x.pos) {
            // A variable from an included file (a stylesheet) replaces an earlier one without complaint.
            diags.push(Diagnostic { line: x.pos.line, column: x.pos.column, message: format!("variable `{name}` is defined twice") });
        }
    }

    // Variables the host passed that the layout doesn't declare exist too.
    for (name, value) in defs.overrides.clone() {
        defs.vars.entry(name).or_insert(value);
    }

    // Animations, which themes can then use by name.
    let animation_sources: Vec<&XmlElement> = definition_children(canvas)
        .flat_map(|c| {
            let inside_theme = (value::word(&c.name) == "theme").then(|| c.elements().collect::<Vec<_>>()).unwrap_or_default();
            std::iter::once(c).chain(inside_theme)
        })
        .filter(|x| value::word(&x.name) == "animation")
        .collect();
    for x in animation_sources {
        if let Some(keyframes) = parse_animation(x, &defs.vars, diags) {
            let name = keyframes.name.clone();
            if defs.animations.insert(name.clone(), Arc::new(keyframes)).is_some() && !include::is_included(x.pos) {
                diags.push(Diagnostic { line: x.pos.line, column: x.pos.column, message: format!("animation `{name}` is defined twice") });
            }
        }
    }

    for theme in definition_children(canvas).filter(|x| value::word(&x.name) == "theme") {
        reject_other_attrs(theme, &[], diags);
        collect_theme(theme, defs, diags);
    }
    for rule in definition_children(canvas).filter(|x| value::word(&x.name) == "defaults") {
        collect_defaults(rule, defs, diags);
    }
}

/// `<Defaults transition="0.15s" cornerRadius="6"/>`: attributes for every element that has them (the rest skip them), under
/// the theme's tag rules, classes and the element's own. Nothing can be written inside it.
fn collect_defaults(rule: &XmlElement, defs: &mut Defs, diags: &mut Vec<Diagnostic>) {
    if !rule.children.iter().all(|n| matches!(n, Node::Text(t, _) if t.trim().is_empty())) {
        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: "<Defaults> is a style, so it can't contain anything (write it self-closing)".to_string() });
    }
    let settings = settings_of(rule, &[], &defs.vars, diags);
    validate_rule(&settings, None, defs, diags);
    defs.tag_rules.entry("*".to_string()).or_default().extend(settings);
}

fn reject_other_attrs(x: &XmlElement, allowed: &[&str], diags: &mut Vec<Diagnostic>) {
    for attr in &x.attrs {
        if !allowed.contains(&attr.name.as_str()) {
            let list = if allowed.is_empty() { "it takes no attributes".to_string() } else { format!("it takes {}", allowed.join(", ")) };
            diags.push(Diagnostic { line: attr.pos.line, column: attr.pos.column, message: format!("`{}` isn't an attribute of <{}> ({list})", attr.name, x.name) });
        }
    }
}

fn settings_of(x: &XmlElement, skip: &[&str], vars: &HashMap<String, String>, diags: &mut Vec<Diagnostic>) -> Vec<Setting> {
    x.attrs
        .iter()
        .filter(|a| !skip.contains(&a.name.as_str()))
        .map(|a| Setting { name: a.name.clone(), value: substitute(&a.value, a.pos, vars, diags), pos: a.pos })
        .collect()
}

/// `<Element name="List" extends="Stack" classes="list" ...>`: a new element name for the element it extends, which takes the
/// attributes written here by default. The element's own attributes, written where it is used, override them.
fn collect_element_type(rule: &XmlElement, defs: &mut Defs, diags: &mut Vec<Diagnostic>) {
    let one_word = |a: Option<&Attr>| a.map(|a| value::word(a.value.trim())).filter(|w| !w.is_empty() && !a.unwrap().value.contains(char::is_whitespace));
    let Some(name) = one_word(rule.attr("name")) else {
        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: "<Element> needs a `name` (one word, such as List)".to_string() });
        return;
    };
    let Some(base) = one_word(rule.attr("extends")) else {
        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: format!("<Element name=\"{name}\"> needs an `extends` (the element it is, such as Stack)") });
        return;
    };
    if element_for(&name).is_some() || is_definition(&name) || name == "canvas" || name == "span" || name == "option" || name == "element" {
        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: format!("`{}` is already an element", rule.attr("name").unwrap().value) });
        return;
    }
    if defs.element_types.contains_key(&name) {
        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: format!("element `{name}` is defined twice") });
        return;
    }
    let attrs: Vec<Attr> = rule.attrs.iter().filter(|a| a.name != "name" && a.name != "extends").cloned().collect();
    let display = rule.attr("name").unwrap().value.trim().to_string();
    defs.element_types.insert(name, TypeDef { name: display, base, attrs });
}

/// The built-in element a tag builds, and the attributes its type sets along the way (the base's first). `None` when the tag is not
/// a type; an error when the chain of `extends` ends at something that is not an element, or loops.
fn resolve_element_type(defs: &Defs, tag: &str, depth: usize) -> Result<Option<(String, Vec<Attr>)>, String> {
    let Some(ty) = defs.element_types.get(tag) else {
        return Ok(None);
    };
    if depth >= MAX_EXTENDS {
        return Err(format!("<{tag}> extends itself: the element types loop"));
    }
    let (base, mut attrs) = if element_for(&ty.base).is_some() {
        (ty.base.clone(), Vec::new())
    } else {
        resolve_element_type(defs, &ty.base, depth + 1)?
            .ok_or_else(|| format!("<{tag}> extends <{}>, which isn't an element ({KNOWN_TAGS}, or another <Element>)", ty.base))?
    };
    attrs.extend(ty.attrs.iter().cloned());
    Ok(Some((base, attrs)))
}

fn collect_theme(theme: &XmlElement, defs: &mut Defs, diags: &mut Vec<Diagnostic>) {
    for node in &theme.children {
        match node {
            Node::Text(text, pos) if !text.trim().is_empty() => {
                diags.push(Diagnostic { line: pos.line, column: pos.column, message: "text isn't allowed in a <Theme>".to_string() });
            }
            Node::Text(..) => {}
            Node::Element(rule) => {
                let tag = value::word(&rule.name);
                if matches!(tag.as_str(), "var" | "animation") {
                    continue; // Handled with the rest of the definitions.
                }
                if tag == "element" {
                    collect_element_type(rule, defs, diags);
                    continue;
                }
                if !rule.children.iter().all(|n| matches!(n, Node::Text(t, _) if t.trim().is_empty())) {
                    diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: format!("<{}> in a <Theme> is a style, so it can't contain anything (write it self-closing)", rule.name) });
                }
                if tag == "defaults" {
                    collect_defaults(rule, defs, diags);
                    continue;
                }
                if tag == "class" {
                    let Some(name) = rule.attr("name").map(|a| a.value.trim().to_string()).filter(|n| !n.is_empty() && !n.contains(char::is_whitespace)) else {
                        diags.push(Diagnostic { line: rule.pos.line, column: rule.pos.column, message: "<Class> needs a `name` (one word)".to_string() });
                        continue;
                    };
                    let for_tag = rule.attr("for").map(|a| value::word(&a.value));
                    if let Some(for_tag) = &for_tag {
                        if element_for(for_tag).is_none() && for_tag != "canvas" {
                            let pos = rule.attr("for").unwrap().pos;
                            diags.push(Diagnostic { line: pos.line, column: pos.column, message: format!("`for=\"{for_tag}\"` isn't an element ({KNOWN_TAGS})") });
                        }
                    }
                    let settings = settings_of(rule, &["name", "for"], &defs.vars, diags);
                    validate_rule(&settings, for_tag.as_deref(), defs, diags);
                    defs.class_rules.entry(name).or_default().push(ClassRule { tag: for_tag, settings });
                } else if element_for(&tag).is_some() || tag == "canvas" {
                    let settings = settings_of(rule, &[], &defs.vars, diags);
                    validate_rule(&settings, Some(&tag), defs, diags);
                    defs.tag_rules.entry(tag).or_default().extend(settings);
                } else {
                    diags.push(Diagnostic {
                        line: rule.pos.line,
                        column: rule.pos.column,
                        message: format!("<{}> in a <Theme> isn't an element or a <Class> ({KNOWN_TAGS}, Canvas)", rule.name),
                    });
                }
            }
        }
    }
}

/// Tries a rule's settings on a scratch element, so a typo in a theme is reported where it is written, once, rather
/// than at every element that uses it.
fn validate_rule(settings: &[Setting], tag: Option<&str>, defs: &Defs, diags: &mut Vec<Diagnostic>) {
    let (mut scratch, kinds) = match tag {
        Some("canvas") | None => (Element::stack(Orientation::Vertical), if tag.is_some() { STACK | CANVAS } else { STACK }),
        Some(tag) => element_for(tag).unwrap_or_else(|| (Element::stack(Orientation::Vertical), STACK)),
    };
    let mut build = Build::new(&mut scratch, kinds, Path::new("."), &defs.animations);
    for s in settings.iter().filter(|s| s.name != "src") {
        if let Err(message) = attrs::apply(&mut build, &s.name, &s.value, tag.is_some()) {
            diags.push(Diagnostic { line: s.pos.line, column: s.pos.column, message });
        }
    }
}

fn push(diags: &mut Vec<Diagnostic>, pos: Pos, message: impl Into<String>) {
    diags.push(Diagnostic { line: pos.line, column: pos.column, message: message.into() });
}

/// Rejects an attribute a definition doesn't take, naming the ones it does.
fn known_attr(diags: &mut Vec<Diagnostic>, tag: &str, attr: &Attr, known: &[&str]) -> bool {
    if known.contains(&attr.name.as_str()) {
        return true;
    }
    push(diags, attr.pos, format!("`{}` isn't an attribute of <{tag}> (it takes {})", attr.name, known.join(", ")));
    false
}

fn parse_animation(x: &XmlElement, vars: &HashMap<String, String>, diags: &mut Vec<Diagnostic>) -> Option<Keyframes> {
    let mut ok = true;
    let mut timing = Timing::default();
    let mut name = None;
    for attr in &x.attrs {
        if !known_attr(diags, "Animation", attr, &["name", "duration", "delay", "easing", "iterations", "direction", "fill"]) {
            ok = false;
            continue;
        }
        let text = substitute(&attr.value, attr.pos, vars, diags);
        let parsed: Parsed<()> = (|| {
            match attr.name.as_str() {
                "name" => {
                    let n = text.trim();
                    if n.is_empty() || n.contains(char::is_whitespace) {
                        return Err("an animation name can't be empty or contain spaces".to_string());
                    }
                    name = Some(n.to_string());
                }
                "duration" => timing.duration = value::seconds(&text)?,
                "delay" => timing.delay = value::seconds(&text)?,
                "easing" => timing.easing = value::easing(&text)?,
                "iterations" => {
                    timing.iterations = if value::word(&text) == "infinite" { f32::INFINITY } else { value::number(&text).and_then(|n| if n >= 0.0 { Ok(n) } else { Err("can't be negative".to_string()) })? };
                }
                "direction" => timing.direction = value::choice(&text, &[("normal", Direction::Normal), ("reverse", Direction::Reverse), ("alternate", Direction::Alternate), ("alternate-reverse", Direction::AlternateReverse)])?,
                _ => timing.fill = value::choice(&text, &[("none", FillMode::None), ("forwards", FillMode::Forwards), ("backwards", FillMode::Backwards), ("both", FillMode::Both)])?,
            }
            Ok(())
        })();
        if let Err(message) = parsed {
            push(diags, attr.pos, format!("`{}`: {message}", attr.name));
            ok = false;
        }
    }
    let Some(name) = name else {
        push(diags, x.pos, "<Animation> needs a `name`");
        return None;
    };

    let mut frames = Vec::new();
    for node in &x.children {
        match node {
            Node::Text(t, pos) if !t.trim().is_empty() => {
                push(diags, *pos, "text isn't allowed in an <Animation>");
                ok = false;
            }
            Node::Text(..) => {}
            Node::Element(k) if value::word(&k.name) == "keyframe" => {
                if let Some(frame) = parse_keyframe(k, vars, diags) {
                    frames.push(frame);
                } else {
                    ok = false;
                }
            }
            Node::Element(other) => {
                push(diags, other.pos, format!("<{}> doesn't belong in an <Animation> (only <Keyframe>)", other.name));
                ok = false;
            }
        }
    }
    if frames.is_empty() && ok {
        push(diags, x.pos, format!("animation `{name}` has no <Keyframe>"));
        ok = false;
    }
    ok.then(|| Keyframes::new(name, frames, timing))
}

fn non_negative(text: &str) -> Parsed<f32> {
    let v = value::number(text)?;
    if v < 0.0 { Err("can't be negative".to_string()) } else { Ok(v) }
}

fn parse_keyframe(k: &XmlElement, vars: &HashMap<String, String>, diags: &mut Vec<Diagnostic>) -> Option<Keyframe> {
    let mut ok = true;
    let mut at = None;
    let mut props = AnimProps::default();
    for attr in &k.attrs {
        if !known_attr(diags, "Keyframe", attr, &["at", "opacity", "translateX", "translateY", "scale", "width", "height", "cornerRadius", "easing", "background", "borderColor", "foreground"]) {
            ok = false;
            continue;
        }
        let text = substitute(&attr.value, attr.pos, vars, diags);
        let result: Parsed<()> = (|| {
            match attr.name.as_str() {
                "at" => {
                    at = Some(match value::word(&text).as_str() {
                        "from" => 0.0,
                        "to" => 1.0,
                        _ => {
                            let t = text.trim();
                            if let Some(percent) = t.strip_suffix('%') {
                                value::number(percent)? / 100.0
                            } else {
                                value::number(t)?
                            }
                        }
                    });
                    if !(0.0..=1.0).contains(&at.unwrap()) {
                        return Err("has to be between 0% and 100%".to_string());
                    }
                }
                "opacity" => {
                    let v = value::fraction(&text)?;
                    if !(0.0..=1.0).contains(&v) {
                        return Err("has to be between 0 and 1".to_string());
                    }
                    props.opacity = Some(v);
                }
                "translateX" => props.translate_x = Some(value::number(&text)?),
                "translateY" => props.translate_y = Some(value::number(&text)?),
                "scale" => {
                    let k = value::fraction(&text)?;
                    if k <= 0.0 {
                        return Err("has to be more than 0".to_string());
                    }
                    props.scale = Some(k);
                }
                "width" => props.width = Some(non_negative(&text)?),
                "height" => props.height = Some(non_negative(&text)?),
                "cornerRadius" => props.corner_radius = Some(non_negative(&text)?),
                "easing" => props.easing = Some(value::easing(&text)?),
                "background" => props.background = Some(value::color(&text)?),
                "borderColor" => props.border_color = Some(value::color(&text)?),
                _ => props.foreground = Some(value::color(&text)?),
            }
            Ok(())
        })();
        if let Err(message) = result {
            diags.push(Diagnostic { line: attr.pos.line, column: attr.pos.column, message: format!("`{}`: {message}", attr.name) });
            ok = false;
        }
    }
    if !k.children.iter().all(|n| matches!(n, Node::Text(t, _) if t.trim().is_empty())) {
        diags.push(Diagnostic { line: k.pos.line, column: k.pos.column, message: "<Keyframe> can't contain anything (write it self-closing)".to_string() });
        ok = false;
    }
    let Some(at) = at else {
        diags.push(Diagnostic { line: k.pos.line, column: k.pos.column, message: "<Keyframe> needs an `at` (like `0%`, `50%`, `from` or `to`)".to_string() });
        return None;
    };
    ok.then_some(Keyframe { at, props })
}

// ---- Elements ----------------------------------------------------------------------------------

/// Applies the theme's rules for a tag and the element's classes, then the element's own attributes.
fn apply_attributes(cx: &mut Ctx, build: &mut Build, x: &XmlElement, tag: &str) {
    let defs = cx.defs;
    // `<Defaults>` first: every element takes the ones that apply to it, and anything below overrides them.
    if let Some(rules) = defs.tag_rules.get("*") {
        for s in rules {
            if let Err(message) = attrs::apply(build, &s.name, &s.value, false) {
                cx.error(s.pos, message);
            }
        }
    }
    if let Some(rules) = defs.tag_rules.get(tag) {
        for s in rules {
            if let Err(message) = attrs::apply(build, &s.name, &s.value, true) {
                cx.error(s.pos, message);
            }
        }
    }

    // Classes come from the element's own `classes` attribute.
    if let Some(attr) = x.attr("classes") {
        let value = substitute(&attr.value, attr.pos, &defs.vars, cx.diags);
        for class in value.split_whitespace() {
            match defs.class_rules.get(class) {
                None => cx.error(attr.pos, format!("there is no <Class name=\"{class}\"> in a <Theme>")),
                Some(rules) => {
                    for rule in rules.iter().filter(|r| r.tag.as_deref().is_none_or(|t| t == tag)) {
                        for s in &rule.settings {
                            if let Err(message) = attrs::apply(build, &s.name, &s.value, false) {
                                cx.error(s.pos, message);
                            }
                        }
                    }
                }
            }
        }
    }

    // Then its own, with the ones that depend on the rest (an input's value) last.
    let table = attrs::table();
    for late in [false, true] {
        for attr in &x.attrs {
            if table.get(&attr.name).is_some_and(|d| d.late) != late {
                continue;
            }
            let value = substitute(&attr.value, attr.pos, &defs.vars, cx.diags);
            if let Err(message) = attrs::apply(build, &attr.name, &value, true) {
                cx.error(attr.pos, message);
            }
        }
    }
    if let Err(message) = build.finish() {
        cx.error(x.pos, message);
    }
}

/// Builds `<Canvas>`: its attributes go on the root, and its children inside. The flag says whether it set a
/// `background`, which belongs to the canvas as a whole rather than the root.
fn build_root(cx: &mut Ctx, x: &XmlElement, mut root: Element) -> (Element, bool) {
    let defs = cx.defs;
    let touched = {
        let mut build = Build::new(&mut root, STACK | CANVAS, cx.base_dir, &defs.animations);
        apply_attributes(cx, &mut build, x, "canvas");
        build.applied("background")
    };

    let children = build_children(cx, x, true, false);
    let children = finish_children(cx, children);
    for child in children {
        root.add_child(child);
    }
    (root, touched)
}

/// Builds the elements inside `x`, in order, with where each was written. Definitions are skipped when `top` (they
/// were already read), and rejected anywhere else. Text between the elements becomes a label in a Button.
fn build_children(cx: &mut Ctx, x: &XmlElement, top: bool, button: bool) -> Vec<(Element, Pos)> {
    let mut out = Vec::new();
    for node in &x.children {
        match node {
            Node::Text(text, pos) => {
                if text.trim().is_empty() {
                    continue;
                }
                if button {
                    let mut label = Element::text(collapse(text));
                    label.style.visible = true;
                    out.push((label, *pos));
                } else {
                    cx.error(*pos, format!("text can't go directly in <{}> (wrap it in <Text>)", x.name));
                }
            }
            Node::Element(child) => {
                let tag = value::word(&child.name);
                if is_definition(&tag) {
                    if !top {
                        cx.error(child.pos, format!("<{}> belongs directly inside <Canvas>, not inside <{}>", child.name, x.name));
                    } else if matches!(tag.as_str(), "class" | "keyframe") {
                        cx.error(child.pos, format!("<{}> belongs inside {}", child.name, if tag == "class" { "a <Theme>" } else { "an <Animation>" }));
                    }
                    continue;
                }
                if let Some(el) = build_element(cx, child) {
                    out.push((el, child.pos));
                }
            }
        }
    }
    out
}

/// Checks the siblings' anchors against each other, then hands the elements over.
fn finish_children(cx: &mut Ctx, children: Vec<(Element, Pos)>) -> Vec<Element> {
    validate_siblings(cx, &children);
    children.into_iter().map(|(el, _)| el).collect()
}

fn validate_siblings(cx: &mut Ctx, children: &[(Element, Pos)]) {
    if children.iter().all(|(el, _)| el.anchors.is_empty()) {
        return;
    }
    let ids: HashSet<&str> = children.iter().map(|(el, _)| el.id.as_str()).filter(|id| !id.is_empty()).collect();
    for (el, pos) in children {
        for target in el.anchors.siblings() {
            if !el.id.is_empty() && target == el.id {
                cx.error(*pos, format!("`{target}` is anchored to itself"));
            } else if !ids.contains(target) {
                cx.error(*pos, format!("anchored to `@{target}`, but no element next to it has that id (anchors can only point at siblings, `parent` or `screen`)"));
            }
        }
    }

    // A loop (a waits for b, which waits for a) has no place to start. Find one by walking each chain.
    let index: HashMap<&str, usize> = children.iter().enumerate().filter(|(_, (el, _))| !el.id.is_empty()).map(|(i, (el, _))| (el.id.as_str(), i)).collect();
    let mut state = vec![0u8; children.len()];
    let mut reported = false;
    for start in 0..children.len() {
        let mut path: Vec<usize> = Vec::new();
        visit_for_loop(children, &index, start, &mut state, &mut path, cx, &mut reported);
    }
}

fn visit_for_loop(children: &[(Element, Pos)], index: &HashMap<&str, usize>, i: usize, state: &mut [u8], path: &mut Vec<usize>, cx: &mut Ctx, reported: &mut bool) {
    if state[i] == 2 || *reported {
        return;
    }
    if state[i] == 1 {
        if let Some(from) = path.iter().position(|&p| p == i) {
            let names: Vec<String> = path[from..].iter().chain(std::iter::once(&i)).map(|&p| format!("@{}", children[p].0.id)).collect();
            cx.error(children[i].1, format!("anchors form a loop: {}", names.join(" → ")));
            *reported = true;
        }
        return;
    }
    state[i] = 1;
    path.push(i);
    for target in children[i].0.anchors.siblings() {
        if let Some(&j) = index.get(target) {
            if j != i {
                visit_for_loop(children, index, j, state, path, cx, reported);
            }
        }
    }
    path.pop();
    state[i] = 2;
}

fn build_element(cx: &mut Ctx, x: &XmlElement) -> Option<Element> {
    let written = value::word(&x.name);
    let defs = cx.defs;
    // An element type builds its base element. Its attributes come first, so the element's own override them.
    let (tag, typed) = match resolve_element_type(defs, &written, 0) {
        Ok(Some((base, mut attrs))) => {
            attrs.extend(x.attrs.iter().cloned());
            (base, Some(XmlElement { name: x.name.clone(), attrs, children: Vec::new(), pos: x.pos }))
        }
        Ok(None) => (written.clone(), None),
        Err(message) => {
            cx.error(x.pos, message);
            return None;
        }
    };
    let attributes_of = typed.as_ref().unwrap_or(x);
    if tag == "option" && !cx.in_select {
        cx.error(x.pos, "<Option> only goes inside <Select>");
        return None;
    }
    let type_name = defs.element_types.get(&written).map(|t| t.name.clone());
    let Some((mut el, kinds)) = element_for(&tag) else {
        let message = if is_definition(&tag) {
            format!("<{}> belongs directly inside <Canvas>", x.name)
        } else if tag == "span" {
            "<Span> only goes inside <RichText>".to_string()
        } else if tag == "canvas" {
            "<Canvas> can only be the root of the file".to_string()
        } else if tag == "element" {
            "<Element> belongs inside a <Theme>".to_string()
        } else {
            format!("unknown element <{}> (the elements are {KNOWN_TAGS})", x.name)
        };
        cx.error(x.pos, message);
        return None;
    };
    el.type_name = type_name;

    let preserve = {
        let mut build = Build::new(&mut el, kinds, cx.base_dir, &defs.animations);
        apply_attributes(cx, &mut build, attributes_of, &tag);
        build.preserve_whitespace
    };

    match tag.as_str() {
        "stack" | "column" | "row" | "button" | "modal" => {
            let children = build_children(cx, x, false, tag == "button");
            for child in finish_children(cx, children) {
                el.add_child(child);
            }
        }
        "select" => {
            for node in &x.children {
                match node {
                    Node::Text(t, pos) if !t.trim().is_empty() => cx.error(*pos, "text can't go directly in <Select> (each choice is an <Option>)"),
                    Node::Element(c) if value::word(&c.name) == "option" => {
                        cx.in_select = true;
                        let built = build_element(cx, c);
                        cx.in_select = false;
                        if let Some(option) = built {
                            el.add_child(option);
                        }
                    }
                    Node::Element(c) => cx.error(c.pos, format!("<{}> can't go in <Select> (only <Option>)", c.name)),
                    _ => {}
                }
            }
            el.sync_options();
        }
        "text" | "option" => {
            let (text, pos) = gather_text(cx, x);
            let text = if preserve { text } else { collapse(&text) };
            if !text.is_empty() {
                if el.text_value().is_some_and(|t| !t.is_empty()) {
                    cx.error(pos, "<Text> has its text both in the `text` attribute and between the tags");
                }
                el.kind = ElementKind::Text(text);
            }
        }
        "richtext" | "rich" => {
            let spans = build_spans(cx, x, preserve);
            el.kind = ElementKind::Rich(spans);
        }
        _ => {
            // Image and Input hold nothing.
            for node in &x.children {
                match node {
                    Node::Text(t, pos) if !t.trim().is_empty() => cx.error(*pos, format!("<{}> can't contain text", x.name)),
                    Node::Element(c) => cx.error(c.pos, format!("<{}> can't contain <{}>", x.name, c.name)),
                    _ => {}
                }
            }
        }
    }
    Some(el)
}

/// The text between an element's tags, joined, with where it starts. Elements inside are an error.
fn gather_text(cx: &mut Ctx, x: &XmlElement) -> (String, Pos) {
    let mut text = String::new();
    let mut first = x.pos;
    for node in &x.children {
        match node {
            Node::Text(t, pos) => {
                if text.is_empty() {
                    first = *pos;
                }
                text.push_str(t);
            }
            Node::Element(c) => cx.error(c.pos, format!("<{}> can't contain <{}> (use <RichText> with <Span> for text in several styles)", x.name, c.name)),
        }
    }
    (text, first)
}

fn build_spans(cx: &mut Ctx, x: &XmlElement, preserve: bool) -> Vec<TextSpan> {
    let mut spans: Vec<TextSpan> = Vec::new();
    let count = x.children.len();
    for (i, node) in x.children.iter().enumerate() {
        match node {
            Node::Text(text, _) => {
                let between = i > 0 && i + 1 < count;
                let text = if preserve {
                    text.clone()
                } else if text.trim().is_empty() {
                    // A gap between two spans is a space, and at either end it is nothing.
                    if between { " ".to_string() } else { String::new() }
                } else {
                    let kept = collapse_keeping_edges(text);
                    // Only the inside edges keep their space, so the text doesn't start or end with one.
                    let kept = if i == 0 { kept.trim_start().to_string() } else { kept };
                    if i + 1 == count { kept.trim_end().to_string() } else { kept }
                };
                if !text.is_empty() {
                    spans.push(TextSpan { text, ..TextSpan::default() });
                }
            }
            Node::Element(span) if value::word(&span.name) == "span" => {
                if let Some(s) = build_span(cx, span, preserve) {
                    spans.push(s);
                }
            }
            Node::Element(other) => cx.error(other.pos, format!("<{}> can't go in <RichText> (only <Span> and text)", other.name)),
        }
    }
    spans
}

fn build_span(cx: &mut Ctx, span: &XmlElement, preserve: bool) -> Option<TextSpan> {
    let mut out = TextSpan::default();
    for attr in &span.attrs {
        if !known_attr(cx.diags, "Span", attr, &["foreground", "color", "fontWeight", "fontStyle", "underline", "strikethrough"]) {
            continue;
        }
        let text = substitute(&attr.value, attr.pos, &cx.defs.vars, cx.diags);
        let result: Parsed<()> = (|| {
            match attr.name.as_str() {
                "foreground" | "color" => out.foreground = Some(value::color(&text)?),
                "fontWeight" => {
                    out.font_weight = Some(match value::choice(&text, &[("thin", 100u16), ("light", 300), ("normal", 400), ("medium", 500), ("semibold", 600), ("bold", 700), ("black", 900)]) {
                        Ok(w) => w,
                        Err(_) => value::int(&text, 1, 1000)? as u16,
                    });
                }
                "fontStyle" => out.font_style = Some(value::choice(&text, &[("normal", FontStyle::Normal), ("italic", FontStyle::Italic)])?),
                "underline" => out.underline = value::boolean(&text)?,
                _ => out.strikethrough = value::boolean(&text)?,
            }
            Ok(())
        })();
        if let Err(message) = result {
            cx.error(attr.pos, format!("`{}`: {message}", attr.name));
        }
    }
    let (text, _) = gather_text(cx, span);
    out.text = if preserve { text } else { collapse_keeping_edges(&text) };
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(xml: &str) -> Page {
        load(xml, Path::new("."), None).unwrap_or_else(|e| panic!("{e}"))
    }

    fn errors(xml: &str) -> Vec<String> {
        load(xml, Path::new("."), Some("t.xml")).err().expect("it should have failed").diagnostics.into_iter().map(|d| format!("{}:{} {}", d.line, d.column, d.message)).collect()
    }

    #[test]
    fn a_canvas_holds_elements_in_order() {
        let p = page(r#"<Canvas><Stack id="a" gap="4"><Text>Hello</Text><Text>World</Text></Stack><Button id="b"/></Canvas>"#);
        assert_eq!(p.root.children.len(), 2);
        assert_eq!(p.root.children[0].id, "a");
        assert_eq!(p.root.children[0].style.gap, 4);
        assert_eq!(p.root.children[0].children.len(), 2);
        assert_eq!(p.root.children[0].children[1].text_value().unwrap(), "World");
        assert!(matches!(p.root.children[1].kind, ElementKind::Button(Orientation::Horizontal)));
        assert_eq!(p.root.style.pointer_events, crate::style::PointerEvents::None, "an empty canvas is still the host's");
    }

    #[test]
    fn a_canvas_background_belongs_to_the_canvas_and_foreground_to_everything() {
        let p = page(r##"<Canvas background="#262626" foreground="#f7f7f7" fontSize="18"/>"##);
        assert_eq!(p.background, Some(Color { r: 0x26, g: 0x26, b: 0x26, a: 1.0 }));
        assert_eq!(p.root.style.background, Color::TRANSPARENT);
        assert_eq!(p.root.style.foreground.unwrap().r, 0xf7);
        assert_eq!(p.root.style.font_size, Some(18));
        assert_eq!(page("<Canvas/>").background, None, "left as the host had it");
    }

    #[test]
    fn a_file_that_is_not_a_canvas_is_one_element() {
        let p = page(r#"<Stack><Text>Hi</Text></Stack>"#);
        assert_eq!(p.root.children.len(), 1);
        assert_eq!(p.root.children[0].children[0].text_value().unwrap(), "Hi");
    }

    #[test]
    fn themes_give_tags_and_classes_a_style_that_attributes_override() {
        let p = page(
            r##"<Canvas>
                <Theme>
                    <Button background="#0060cb" cornerRadius="8" padding="8"/>
                    <Class name="danger" background="#cc0000"/>
                    <Class name="big" fontSize="30" for="Button"/>
                    <Class name="big" fontSize="1" for="Text"/>
                </Theme>
                <Button id="plain"/>
                <Button id="danger" classes="danger big" cornerRadius="2"/>
                <Text classes="big">x</Text>
            </Canvas>"##,
        );
        let [plain, danger, text] = [&p.root.children[0], &p.root.children[1], &p.root.children[2]];
        assert_eq!((plain.style.background.b, plain.style.corner_radius, plain.style.padding.base), (0xcb, 8, 8));
        assert_eq!(danger.style.background.r, 0xcc, "a class over the tag");
        assert_eq!(danger.style.corner_radius, 2, "the element's own attribute over both");
        assert_eq!(danger.style.font_size, Some(30), "a class made for Button");
        assert_eq!(text.style.font_size, Some(1), "and the one made for Text goes to the Text");
        assert_eq!(danger.classes, "danger big");
    }

    #[test]
    fn variables_are_replaced_anywhere_in_a_value() {
        let p = page(
            r##"<Canvas>
                <Var name="accent" value="#0060cb"/>
                <Var name="shadowColor" value="rgba(0,0,0,0.5)"/>
                <Var name="deep" value="$accent"/>
                <Theme><Var name="pad" value="6"/><Button background="$accent"/></Theme>
                <Stack background="$deep" shadow="0 4 8 $shadowColor" padding="$pad"/>
                <Button/>
                <Text>costs $$5</Text>
            </Canvas>"##,
        );
        assert_eq!(p.root.children[0].style.background.b, 0xcb);
        assert_eq!(p.root.children[0].style.box_shadow.unwrap().color.a, 0.5);
        assert_eq!(p.root.children[0].style.padding.base, 6, "a variable from inside a theme");
        assert_eq!(p.root.children[1].style.background.b, 0xcb);
        assert_eq!(p.root.children[2].text_value().unwrap(), "costs $$5", "only attribute values are substituted");
        assert!(errors(r#"<Canvas><Stack background="$nope"/></Canvas>"#)[0].contains("no <Var name=\"nope\">"));
    }

    #[test]
    fn text_comes_from_the_tags_or_an_attribute_and_whitespace_collapses() {
        let p = page(
            "<Canvas>
                <Text>
                    Hello,
                    World!
                </Text>
                <Text text=\"from attr\"/>
                <Text whitespace=\"preserve\">a  b&#10;c</Text>
                <Button>  Click   me </Button>
            </Canvas>",
        );
        assert_eq!(p.root.children[0].text_value().unwrap(), "Hello, World!");
        assert_eq!(p.root.children[1].text_value().unwrap(), "from attr");
        assert_eq!(p.root.children[2].text_value().unwrap(), "a  b\nc");
        assert_eq!(p.root.children[3].children[0].text_value().unwrap(), "Click me", "text in a Button becomes its label");
    }

    #[test]
    fn rich_text_has_spans_with_their_own_look() {
        let p = page(r##"<Canvas><RichText>Hello <Span foreground="#f00" fontWeight="bold" underline="true">big</Span> <Span fontStyle="italic">world</Span>!</RichText></Canvas>"##);
        let ElementKind::Rich(spans) = &p.root.children[0].kind else { panic!() };
        let texts: Vec<&str> = spans.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["Hello ", "big", " ", "world", "!"]);
        assert_eq!((spans[1].foreground.unwrap().r, spans[1].font_weight, spans[1].underline), (255, Some(700), true));
        assert_eq!(spans[3].font_style, Some(FontStyle::Italic));
    }

    #[test]
    fn inputs_get_their_options_and_a_value_that_follows_the_kind() {
        let p = page(r#"<Canvas><Input value="12abc" kind="number" placeholder="Age" maxLength="3" wrap="true"/></Canvas>"#);
        let ElementKind::Input(state) = &p.root.children[0].kind else { panic!() };
        assert_eq!((state.value.as_str(), state.kind, state.placeholder.as_str(), state.max_chars, state.wrap), ("12", InputKind::Number, "Age", Some(3), true));
    }

    #[test]
    fn animations_are_defined_once_and_used_by_name() {
        let p = page(
            r##"<Canvas>
                <Animation name="pop" duration="0.3s" easing="ease-out" fill="both">
                    <Keyframe at="0%" opacity="0" translateY="12"/>
                    <Keyframe at="to" opacity="1" translateY="0" background="#fff"/>
                </Animation>
                <Stack animation="pop"/>
                <Stack animation="pop 1s infinite"/>
            </Canvas>"##,
        );
        assert_eq!(p.animations.len(), 1);
        let first = p.root.children[0].animation.as_ref().unwrap();
        assert_eq!((first.timing.duration, first.timing.fill), (0.3, FillMode::Both));
        assert_eq!(first.keyframes.frames.len(), 2);
        assert_eq!(first.keyframes.frames[1].props.background.unwrap().r, 255);
        let second = p.root.children[1].animation.as_ref().unwrap();
        assert_eq!((second.timing.duration, second.timing.iterations), (1.0, f32::INFINITY));
        assert!(Arc::ptr_eq(&first.keyframes, &second.keyframes));
    }

    #[test]
    fn anchors_can_point_at_siblings() {
        let p = page(r#"<Canvas><Stack id="a"/><Stack id="b" below="@a" anchor:left="@a"/></Canvas>"#);
        assert!(!p.root.children[1].anchors.is_empty());
    }

    #[test]
    fn every_problem_in_a_file_is_reported_with_its_place() {
        let found = errors(
            "<Canvas>\n  <Stack padding=\"x\" nope=\"1\"/>\n  <Bogus/>\n  <Text>ok</Text>\n  <Stack opacity=\"3\"/>\n</Canvas>",
        );
        assert_eq!(found.len(), 4, "{found:#?}");
        assert!(found[0].starts_with("2:10 ") && found[0].contains("`padding`"), "{}", found[0]);
        assert!(found[1].starts_with("2:22 ") && found[1].contains("unknown attribute `nope`"));
        assert!(found[2].starts_with("3:3 ") && found[2].contains("unknown element <Bogus>"));
        assert!(found[3].starts_with("5:10 ") && found[3].contains("between 0 and 1"));
    }

    #[test]
    fn an_element_type_extends_a_built_in_element() {
        // A List is a Stack, so it takes the Stack's children and the attributes its definition sets.
        assert!(load(r#"<Canvas><Theme><Element name="List" extends="Stack" gap="4"/></Theme><List padding="8"><Text>a</Text><Text>b</Text></List></Canvas>"#, Path::new("."), None).is_ok());
    }

    #[test]
    fn element_types_chain_and_their_defaults_are_checked() {
        let xml = r#"<Canvas><Theme><Element name="List" extends="Stack"/><Element name="Panel" extends="List" padding="x"/></Theme><Panel/></Canvas>"#;
        let found = errors(xml);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("`padding`"), "{}", found[0]);
        assert!(load(r#"<Canvas><Theme><Element name="List" extends="Stack"/><Element name="Panel" extends="List"/></Theme><Panel><Text>a</Text></Panel></Canvas>"#, Path::new("."), None).is_ok());
    }

    #[test]
    fn an_unknown_tag_is_still_an_error() {
        let found = errors(r#"<Canvas><Theme><Element name="List" extends="Stack"/></Theme><Foo/></Canvas>"#);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("unknown element <Foo>"), "{}", found[0]);
    }

    #[test]
    fn an_element_type_must_extend_an_element_and_not_loop() {
        let found = errors(r#"<Canvas><Theme><Element name="X" extends="Nope"/></Theme><X/></Canvas>"#);
        assert!(found.iter().any(|m| m.contains("extends <nope>, which isn't an element")), "{found:#?}");
        let found = errors(r#"<Canvas><Theme><Element name="A" extends="B"/><Element name="B" extends="A"/></Theme><A/></Canvas>"#);
        assert!(found.iter().any(|m| m.contains("loop")), "{found:#?}");
    }

    #[test]
    fn an_element_type_cannot_shadow_an_element_or_sit_outside_a_theme() {
        let found = errors(r#"<Canvas><Theme><Element name="Stack" extends="Row"/></Theme></Canvas>"#);
        assert!(found.iter().any(|m| m.contains("already an element")), "{found:#?}");
        let found = errors(r#"<Canvas><Element name="List" extends="Stack"/></Canvas>"#);
        assert!(found.iter().any(|m| m.contains("<Element> belongs inside a <Theme>")), "{found:#?}");
    }

    /// A host type as a Rust program would write it: a wrapper that has its base's methods through `Deref`.
    #[repr(transparent)]
    struct TestList(crate::element::Element);

    impl std::ops::Deref for TestList {
        type Target = crate::element::Element;
        fn deref(&self) -> &crate::element::Element {
            &self.0
        }
    }

    unsafe impl crate::element::ElementType for TestList {
        const NAME: &'static str = "TestList";
        const BASE: &'static str = "Stack";
    }

    #[test]
    fn a_host_type_is_a_tag_and_names_its_element() {
        let opts = LoadOptions::default().with_type::<TestList>();
        let page = load_with(r#"<Canvas><TestList gap="4"><Text>a</Text></TestList><Text>plain</Text></Canvas>"#, Path::new("."), None, &opts)
            .unwrap_or_else(|e| panic!("{e}"));
        let list = &page.root.children[0];
        assert_eq!(list.type_name(), Some("TestList"));
        assert!(matches!(list.kind, crate::element::ElementKind::Stack(_)), "a TestList is a Stack");
        assert_eq!(list.children.len(), 1);
        let typed: &TestList = list.as_type::<TestList>().expect("it is a TestList");
        assert_eq!(typed.children.len(), 1, "the base's methods, through Deref");
        let plain = &page.root.children[1];
        assert_eq!(plain.type_name(), None);
        assert!(plain.as_type::<TestList>().is_none());
    }

    #[test]
    fn a_host_type_still_leaves_unknown_tags_as_errors() {
        let opts = LoadOptions::default().with_type::<TestList>();
        let found: Vec<String> = load_with(r#"<Canvas><Bogus/></Canvas>"#, Path::new("."), Some("t.xml"), &opts)
            .err()
            .expect("it should have failed")
            .diagnostics
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(found.iter().any(|m| m.contains("unknown element <Bogus>")), "{found:#?}");
    }

    #[test]
    fn a_host_type_cannot_take_the_name_of_an_element() {
        #[repr(transparent)]
        struct Shadow(crate::element::Element);
        unsafe impl crate::element::ElementType for Shadow {
            const NAME: &'static str = "Stack";
            const BASE: &'static str = "Row";
        }
        let opts = LoadOptions::default().with_type::<Shadow>();
        let found: Vec<String> = load_with(r#"<Canvas><Text>x</Text></Canvas>"#, Path::new("."), Some("t.xml"), &opts)
            .err()
            .expect("it should have failed")
            .diagnostics
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert!(found.iter().any(|m| m.contains("already an element")), "{found:#?}");
    }

    #[test]
    fn broken_xml_is_one_clear_error() {
        let found = errors("<Canvas>\n  <Stack>\n</Canvas>");
        assert_eq!(found.len(), 1);
        assert!(found[0].starts_with("3:1 ") && found[0].contains("doesn't match"));
        let error = load("<A", Path::new("."), Some("page.xml")).err().unwrap();
        assert!(error.to_string().starts_with("page.xml:1:"), "{error}");
    }

    #[test]
    fn definitions_and_elements_are_kept_in_their_places() {
        assert!(errors("<Canvas><Stack><Var name=\"x\" value=\"1\"/></Stack></Canvas>")[0].contains("belongs directly inside <Canvas>"));
        assert!(errors("<Canvas><Class name=\"x\"/></Canvas>")[0].contains("inside a <Theme>"));
        assert!(errors("<Canvas><Stack/><Canvas/></Canvas>")[0].contains("only be the root"));
        assert!(errors("<Canvas><Span/></Canvas>")[0].contains("only goes inside <RichText>"));
        assert!(errors("<Canvas>stray</Canvas>")[0].contains("wrap it in <Text>"));
        assert!(errors("<Canvas><Image src=\"x.png\">no</Image></Canvas>").iter().any(|e| e.contains("can't contain text")));
        assert!(errors("<Canvas><Text><Stack/></Text></Canvas>")[0].contains("<RichText>"));
        assert!(errors("<Canvas><Text text=\"a\">b</Text></Canvas>")[0].contains("both"));
    }

    #[test]
    fn theme_mistakes_are_reported_in_the_theme() {
        let found = errors("<Canvas>\n<Theme>\n<Button bogus=\"1\"/>\n<Class name=\"c\" padding=\"x\"/>\n<Class/>\n<Nonsense/>\n</Theme>\n</Canvas>");
        assert_eq!(found.len(), 4, "{found:#?}");
        assert!(found[0].starts_with("3:9 ") && found[0].contains("bogus"));
        assert!(found[1].starts_with("4:17 ") && found[1].contains("`padding`"));
        assert!(found[2].contains("<Class> needs a `name`"));
        assert!(found[3].contains("<Nonsense>"));
    }

    #[test]
    fn unknown_classes_animations_and_kinds_of_attribute_are_errors() {
        assert!(errors("<Canvas><Stack classes=\"ghost\"/></Canvas>")[0].contains("no <Class name=\"ghost\">"));
        assert!(errors("<Canvas><Stack animation=\"ghost\"/></Canvas>")[0].contains("no animation named `ghost`"));
        assert!(errors("<Canvas><Text src=\"a.png\"/></Canvas>")[0].contains("doesn't apply"));
        assert!(errors("<Canvas><Animation name=\"a\"/></Canvas>")[0].contains("no <Keyframe>"));
        assert!(errors("<Canvas><Animation name=\"a\"><Keyframe/></Animation></Canvas>")[0].contains("needs an `at`"));
        assert!(errors("<Canvas><Animation name=\"a\"><Keyframe at=\"2\"/></Animation></Canvas>")[0].contains("between 0% and 100%"));
        assert!(errors("<Canvas><Animation name=\"a\"><Keyframe at=\"0\" rotate=\"4\"/></Animation></Canvas>")[0].contains("isn't an attribute of <Keyframe>"));
    }

    #[test]
    fn anchors_to_nobody_to_themselves_or_in_a_loop_are_caught() {
        let found = errors(r#"<Canvas><Stack id="a" below="@ghost"/></Canvas>"#);
        assert!(found[0].contains("no element next to it has that id"), "{found:?}");
        assert!(errors(r#"<Canvas><Stack id="a" below="@a"/></Canvas>"#)[0].contains("anchored to itself"));
        let found = errors(r#"<Canvas><Stack id="a" below="@b"/><Stack id="b" below="@c"/><Stack id="c" below="@a"/></Canvas>"#);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("anchors form a loop: @a → @b → @c → @a"), "{found:?}");
        // Only siblings count: the same ids in another place don't satisfy it.
        assert!(!errors(r#"<Canvas><Stack id="a"/><Stack><Stack id="b" below="@a"/></Stack></Canvas>"#).is_empty());
    }

    #[test]
    fn element_names_ignore_case_and_so_do_the_style_systems_property_names() {
        let p = page("<canvas><STACK gap=\"1\"/></canvas>");
        assert_eq!(p.root.children.len(), 1);
        // The attribute table is exact, but a property the style system knows is found however it is spelled
        // (`GAP`, `border-width`, `corner_radius`), which is how `SetStyle` has always worked.
        let p = page("<Canvas><Stack GAP=\"2\" border-width=\"1\"/></Canvas>");
        assert_eq!((p.root.children[0].style.gap, p.root.children[0].style.border_size.resolve()), (2, [1; 4]));
        // Anything neither knows is still an error with a suggestion.
        assert!(errors("<Canvas><Stack PADDIN=\"1\"/></Canvas>")[0].contains("unknown attribute"));
    }

    #[test]
    fn row_and_column_are_stacks() {
        let p = page("<Canvas><Row/><Column/></Canvas>");
        assert!(matches!(p.root.children[0].kind, ElementKind::Stack(Orientation::Horizontal)));
        assert!(matches!(p.root.children[1].kind, ElementKind::Stack(Orientation::Vertical)));
    }
}
