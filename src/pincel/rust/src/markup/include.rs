//! `<Include src="...">`: putting another XML file into this one before anything is read.
//!
//! The included file can hold anything a layout can: elements, `<Var>`s, `<Animation>`s, a `<Theme>`, `<Defaults>`. Its
//! content replaces the `<Include>` where it stands, so order still means what it always does (later definitions beat
//! earlier ones). A file whose root is `<Canvas>` contributes what is inside it (its own attributes are ignored); a file
//! whose root is `<Stylesheet>` contributes its definitions plus those of the chosen `<Variant>`; any other root is one
//! element, taken as it is. `<Stylesheet src="theme.xml" variant="dark"/>` is another spelling of `<Include>`, for files
//! that are themes.
//!
//! Paths are relative to the file that includes them, and an `src` inside included content (an image) is rewritten to be
//! relative to the main layout, so it means the same wherever the file is included from. Mistakes inside an included file
//! are reported as `theme.xml:3:9: message` at the place of the `<Include>`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use super::load::Diagnostic;
use super::value;
use super::xml::{self, Node, Pos, XmlElement};

/// What a host can say about a load besides the XML: values for variables, and which variant of a stylesheet to use.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadOptions {
    /// Variables that win over a `<Var>` of the same name (and exist even if the layout doesn't declare them).
    pub vars: BTreeMap<String, String>,
    /// The `<Variant>` of every stylesheet that doesn't pick one itself.
    pub variant: Option<String>,
    /// Element types the host registered: each name (such as `"List"`, see [`crate::element::ElementType`]) and the built-in it
    /// extends (`"Stack"`). A layout can use them without defining them.
    pub types: BTreeMap<String, String>,
}

impl LoadOptions {
    /// Adds the element type `T`, so `<T::NAME>` is a valid tag that builds a `T::BASE`.
    pub fn with_type<T: crate::element::ElementType>(mut self) -> Self {
        self.types.insert(T::NAME.to_string(), T::BASE.to_string());
        self
    }
}

thread_local! {
    static FILES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// Makes a file's text available to `<Include>` by its path relative to the layout (`parts/header.xml`), for hosts without
/// a file system (a browser). A registered file wins over one on disk.
pub fn register_file(path: &str, text: &str) {
    FILES.with(|f| f.borrow_mut().insert(normalize(path), text.to_string()));
}

pub fn clear_registered_files() {
    FILES.with(|f| f.borrow_mut().clear());
}

/// A path with `.` and `..` worked out and `/` between the parts, relative to wherever it started.
pub fn normalize(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn directory_of(path: &str) -> String {
    path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_string())
}

fn join(dir: &str, path: &str) -> String {
    if dir.is_empty() { normalize(path) } else { normalize(&format!("{dir}/{path}")) }
}

fn is_plain_path(value: &str) -> bool {
    !(value.is_empty() || value.contains('$') || value.starts_with('/') || value.starts_with('\\') || value.contains("://") || value.starts_with("data:") || value.as_bytes().get(1) == Some(&b':'))
}

/// The line number of a position in an included file carries the file's number above this many bits.
pub const FILE_SHIFT: u32 = 20;
const LINE_MASK: u32 = (1 << FILE_SHIFT) - 1;

pub fn file_of(pos_line: u32) -> usize {
    (pos_line >> FILE_SHIFT) as usize
}

/// Whether a position came from an included file rather than the main one.
pub fn is_included(pos: Pos) -> bool {
    pos.line > LINE_MASK
}

/// Everything expanding includes found out, for reporting.
pub struct Expansion {
    /// Included files by number (1 is the first), as `(path, where the <Include> that brought it is)`.
    pub files: Vec<(String, Pos)>,
}

struct Walker<'a> {
    base_dir: &'a Path,
    options: &'a LoadOptions,
    diags: &'a mut Vec<Diagnostic>,
    files: Vec<(String, Pos)>,
    stack: Vec<String>,
}

/// Replaces every `<Include>` and `<Stylesheet>` under `root` with the content of its file, and returns what was read.
pub fn expand(root: &mut XmlElement, base_dir: &Path, options: &LoadOptions, diags: &mut Vec<Diagnostic>) -> Expansion {
    let mut walker = Walker { base_dir, options, diags, files: Vec::new(), stack: Vec::new() };
    let children = std::mem::take(&mut root.children);
    root.children = walker.nodes(children, "", false);
    Expansion { files: walker.files }
}

fn shift(e: &mut XmlElement, file: u32) {
    let add = file << FILE_SHIFT;
    e.pos.line |= add;
    for a in &mut e.attrs {
        a.pos.line |= add;
    }
    for c in &mut e.children {
        match c {
            Node::Element(child) => shift(child, file),
            Node::Text(_, pos) => pos.line |= add,
        }
    }
}

impl Walker<'_> {
    fn error(&mut self, pos: Pos, message: String) {
        self.diags.push(Diagnostic { line: pos.line, column: pos.column, message });
    }

    /// `dir` is where the file these nodes came from is, relative to the main layout; `included` is whether it is not the main one.
    fn nodes(&mut self, nodes: Vec<Node>, dir: &str, included: bool) -> Vec<Node> {
        let mut out = Vec::new();
        for node in nodes {
            let Node::Element(mut e) = node else {
                out.push(node);
                continue;
            };
            match value::word(&e.name).as_str() {
                "include" | "stylesheet" => out.extend(self.include(&e, dir)),
                _ => {
                    if included {
                        // An image in an included file is relative to that file; make it relative to the main layout.
                        for a in &mut e.attrs {
                            if a.name == "src" && is_plain_path(a.value.trim()) {
                                a.value = join(dir, a.value.trim());
                            }
                        }
                    }
                    let children = std::mem::take(&mut e.children);
                    e.children = self.nodes(children, dir, included);
                    out.push(Node::Element(e));
                }
            }
        }
        out
    }

    fn include(&mut self, e: &XmlElement, dir: &str) -> Vec<Node> {
        let tag = e.name.clone();
        for a in &e.attrs {
            if a.name != "src" && a.name != "variant" {
                self.error(a.pos, format!("`{}` isn't an attribute of <{tag}> (it takes src and variant)", a.name));
            }
        }
        if !e.children.iter().all(|n| matches!(n, Node::Text(t, _) if t.trim().is_empty())) {
            self.error(e.pos, format!("<{tag}> can't contain anything (write it self-closing)"));
        }
        let Some(src) = e.attr("src").map(|a| a.value.trim().to_string()).filter(|s| !s.is_empty()) else {
            self.error(e.pos, format!("<{tag}> needs a `src`, the path of the file to include"));
            return Vec::new();
        };
        if src.contains('$') {
            self.error(e.pos, "an include's `src` can't use a variable (the file has to be known before variables are read)".to_string());
            return Vec::new();
        }
        let path = join(dir, &src);
        if self.stack.len() >= 16 {
            self.error(e.pos, format!("includes go more than 16 files deep at `{path}` (is something including itself?)"));
            return Vec::new();
        }
        if self.stack.contains(&path) {
            self.error(e.pos, format!("`{path}` includes itself: {} -> {path}", self.stack.join(" -> ")));
            return Vec::new();
        }
        let text = match FILES.with(|f| f.borrow().get(&path).cloned()) {
            Some(text) => text,
            None => match std::fs::read_to_string(self.base_dir.join(&path)) {
                Ok(text) => text,
                Err(err) => {
                    self.error(e.pos, format!("can't read the included file `{path}`: {err}"));
                    return Vec::new();
                }
            },
        };
        let mut root = match xml::parse(&text) {
            Ok(root) => root,
            Err(err) => {
                self.error(e.pos, format!("{path}:{}:{}: {}", err.pos.line, err.pos.column, err.message));
                return Vec::new();
            }
        };
        self.files.push((path.clone(), e.pos));
        let number = self.files.len() as u32;
        shift(&mut root, number);

        let variant = e.attr("variant").map(|a| a.value.trim().to_string()).filter(|v| !v.is_empty());
        let content: Vec<Node> = match value::word(&root.name).as_str() {
            "canvas" => root.children,
            "stylesheet" => {
                let wanted = variant.or_else(|| self.options.variant.clone()).or_else(|| root.attr("default").map(|a| a.value.trim().to_string()));
                let mut out = Vec::new();
                let mut found = wanted.is_none();
                for child in root.children {
                    match child {
                        Node::Element(v) if value::word(&v.name) == "variant" => {
                            let name = v.attr("name").map(|a| a.value.trim().to_string());
                            if name.is_some() && name == wanted {
                                found = true;
                                out.extend(v.children);
                            }
                        }
                        other => out.push(other),
                    }
                }
                if !found {
                    self.error(e.pos, format!("`{path}` has no <Variant name=\"{}\">", wanted.unwrap_or_default()));
                }
                out
            }
            _ => vec![Node::Element(root)],
        };

        self.stack.push(path.clone());
        let expanded = self.nodes(content, &directory_of(&path), true);
        self.stack.pop();
        expanded
    }
}

/// Puts the real line back in a diagnostic from an included file, and names the file in its message; the diagnostic points
/// at the `<Include>` that brought the file in, which is a place in the main layout.
pub fn attribute(diags: &mut [Diagnostic], expansion: &Expansion) {
    for d in diags.iter_mut() {
        if d.line > LINE_MASK {
            let n = file_of(d.line);
            let (path, at) = expansion.files.get(n - 1).cloned().unwrap_or_else(|| ("an included file".to_string(), Pos { line: 0, column: 0 }));
            d.message = format!("{path}:{}:{}: {}", d.line & LINE_MASK, d.column, d.message);
            d.line = at.line;
            d.column = at.column;
        }
    }
}

/// Loads a layout with the host's options: [`super::load::load_with`] under a name that reads well beside the rest of this module.
pub fn load_page(source: &str, base_dir: &Path, file: Option<&str>, options: &LoadOptions) -> Result<super::Page, super::LoadError> {
    super::load::load_with(source, base_dir, file, options)
}
