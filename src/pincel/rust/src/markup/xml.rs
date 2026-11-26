//! A small XML parser for Pincel's layout files.
//!
//! It reads elements, attributes, text, CDATA and comments, decodes the five standard entities and numeric character
//! references, and skips the `<?xml ?>` declaration and a `<!DOCTYPE>`. It does not do namespaces, custom entities or
//! validation. Every node remembers its line and column, so the loader can say where a problem is.

use std::fmt;

/// A place in the source, counting from 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pos {
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attr {
    pub name: String,
    pub value: String,
    /// Where the attribute's name starts.
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Element(XmlElement),
    /// Character data, with entities decoded. Whitespace is kept as it was written.
    Text(String, Pos),
}

#[derive(Clone, Debug, PartialEq)]
pub struct XmlElement {
    pub name: String,
    pub attrs: Vec<Attr>,
    pub children: Vec<Node>,
    /// Where the `<` of the start tag is.
    pub pos: Pos,
}

impl XmlElement {
    pub fn attr(&self, name: &str) -> Option<&Attr> {
        self.attrs.iter().find(|a| a.name == name)
    }

    /// The child elements, without the text between them.
    pub fn elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|n| match n {
            Node::Element(e) => Some(e),
            Node::Text(..) => None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlError {
    pub pos: Pos,
    pub message: String,
}

impl fmt::Display for XmlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.pos.line, self.pos.column, self.message)
    }
}

/// How deep elements may nest, so a hostile file can't overflow the stack.
const MAX_DEPTH: usize = 200;

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    at: usize,
    /// Byte offsets at which each line starts, to turn an offset into a line and column.
    line_starts: Vec<usize>,
}

pub fn parse(src: &str) -> Result<XmlElement, XmlError> {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut line_starts = vec![0];
    line_starts.extend(src.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
    let mut parser = Parser { src, bytes: src.as_bytes(), at: 0, line_starts };

    parser.skip_misc()?;
    if parser.at >= parser.bytes.len() {
        return Err(parser.error_here("the file has no root element"));
    }
    let root = parser.element(0)?;
    parser.skip_misc()?;
    if parser.at < parser.bytes.len() {
        return Err(parser.error_here("there is more than one root element, or text after the root"));
    }
    Ok(root)
}

fn is_name_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':'
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | ':' | '-' | '.')
}

impl Parser<'_> {
    fn pos_of(&self, offset: usize) -> Pos {
        let line = self.line_starts.partition_point(|&start| start <= offset);
        let start = self.line_starts[line - 1];
        let column = self.src[start..offset.min(self.src.len())].chars().count() + 1;
        Pos { line: line as u32, column: column as u32 }
    }

    fn here(&self) -> Pos {
        self.pos_of(self.at)
    }

    fn error_at(&self, offset: usize, message: impl Into<String>) -> XmlError {
        XmlError { pos: self.pos_of(offset), message: message.into() }
    }

    fn error_here(&self, message: impl Into<String>) -> XmlError {
        self.error_at(self.at, message)
    }

    fn rest(&self) -> &str {
        &self.src[self.at..]
    }

    fn starts_with(&self, text: &str) -> bool {
        self.rest().starts_with(text)
    }

    fn skip_whitespace(&mut self) {
        while self.at < self.bytes.len() && self.bytes[self.at].is_ascii_whitespace() {
            self.at += 1;
        }
    }

    /// Skips up to the end of `terminator`, which must be there.
    fn skip_past(&mut self, terminator: &str, what: &str) -> Result<(), XmlError> {
        let start = self.at;
        match self.rest().find(terminator) {
            Some(i) => {
                self.at += i + terminator.len();
                Ok(())
            }
            None => Err(self.error_at(start, format!("{what} is never closed (expected `{terminator}`)"))),
        }
    }

    /// Whitespace, comments, the declaration and a doctype: what may come before and after the root element.
    fn skip_misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.skip_whitespace();
            if self.starts_with("<?") {
                self.skip_past("?>", "a processing instruction")?;
            } else if self.starts_with("<!--") {
                self.skip_past("-->", "a comment")?;
            } else if self.starts_with("<!DOCTYPE") {
                self.skip_past(">", "the doctype")?;
            } else {
                return Ok(());
            }
        }
    }

    fn name(&mut self) -> Result<String, XmlError> {
        let start = self.at;
        let mut chars = self.rest().char_indices();
        match chars.next() {
            Some((_, c)) if is_name_start(c) => {}
            _ => return Err(self.error_here("expected a name")),
        }
        let end = chars.find(|&(_, c)| !is_name_char(c)).map_or(self.src.len() - start, |(i, _)| i);
        self.at = start + end;
        Ok(self.src[start..self.at].to_string())
    }

    /// `&...;` starting at `self.at`, decoded.
    fn entity(&mut self) -> Result<char, XmlError> {
        let start = self.at;
        let Some(end) = self.rest().find(';').filter(|&i| i <= 12) else {
            return Err(self.error_here("an `&` has to start an entity like `&amp;` (write `&amp;` for a literal one)"));
        };
        let body = &self.src[start + 1..start + end];
        let decoded = match body {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => body
                .strip_prefix("#x")
                .or_else(|| body.strip_prefix("#X"))
                .map(|hex| u32::from_str_radix(hex, 16))
                .or_else(|| body.strip_prefix('#').map(|dec| dec.parse::<u32>()))
                .and_then(Result::ok)
                .and_then(char::from_u32),
        };
        match decoded {
            Some(c) => {
                self.at = start + end + 1;
                Ok(c)
            }
            None => Err(self.error_here(format!("unknown entity `&{body};`"))),
        }
    }

    fn attr_value(&mut self) -> Result<String, XmlError> {
        let quote = match self.bytes.get(self.at) {
            Some(&q @ (b'"' | b'\'')) => q,
            _ => return Err(self.error_here("an attribute value has to be in quotes")),
        };
        let open = self.at;
        self.at += 1;
        let mut value = String::new();
        loop {
            let Some(&b) = self.bytes.get(self.at) else {
                return Err(self.error_at(open, "an attribute value is never closed"));
            };
            if b == quote {
                self.at += 1;
                return Ok(value);
            }
            match b {
                b'<' => return Err(self.error_here("`<` isn't allowed inside an attribute value (write `&lt;`)")),
                b'&' => value.push(self.entity()?),
                _ => {
                    let c = self.rest().chars().next().unwrap();
                    // As XML does, line breaks and tabs in a value are spaces.
                    value.push(if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c });
                    self.at += c.len_utf8();
                }
            }
        }
    }

    fn element(&mut self, depth: usize) -> Result<XmlElement, XmlError> {
        if depth >= MAX_DEPTH {
            return Err(self.error_here(format!("elements are nested more than {MAX_DEPTH} deep")));
        }
        let pos = self.here();
        debug_assert!(self.starts_with("<"));
        self.at += 1;
        let name = self.name()?;
        let mut attrs: Vec<Attr> = Vec::new();

        loop {
            let had_space = self.bytes.get(self.at).is_some_and(u8::is_ascii_whitespace);
            self.skip_whitespace();
            match self.bytes.get(self.at) {
                None => return Err(self.error_at(self.src.len(), format!("`<{name}>` is never closed"))),
                Some(b'/') => {
                    if !self.starts_with("/>") {
                        return Err(self.error_here("expected `>` after `/`"));
                    }
                    self.at += 2;
                    return Ok(XmlElement { name, attrs, children: Vec::new(), pos });
                }
                Some(b'>') => {
                    self.at += 1;
                    break;
                }
                Some(_) => {
                    if !had_space {
                        return Err(self.error_here("expected a space, `>` or `/>`"));
                    }
                    let attr_pos = self.here();
                    let attr_name = self.name()?;
                    self.skip_whitespace();
                    if self.bytes.get(self.at) != Some(&b'=') {
                        return Err(self.error_here(format!("attribute `{attr_name}` needs a value, like `{attr_name}=\"...\"`")));
                    }
                    self.at += 1;
                    self.skip_whitespace();
                    let value = self.attr_value()?;
                    if attrs.iter().any(|a| a.name == attr_name) {
                        return Err(XmlError { pos: attr_pos, message: format!("attribute `{attr_name}` is given twice") });
                    }
                    attrs.push(Attr { name: attr_name, value, pos: attr_pos });
                }
            }
        }

        let mut children = Vec::new();
        let mut text = String::new();
        let mut text_pos = self.here();
        let flush = |text: &mut String, text_pos: Pos, children: &mut Vec<Node>| {
            if !text.is_empty() {
                children.push(Node::Text(std::mem::take(text), text_pos));
            }
        };
        loop {
            if self.at >= self.bytes.len() {
                return Err(self.error_at(self.at, format!("`<{name}>` (line {}) is never closed", pos.line)));
            }
            if self.starts_with("</") {
                flush(&mut text, text_pos, &mut children);
                let close_at = self.at;
                self.at += 2;
                let close = self.name().map_err(|_| self.error_at(close_at, "expected a name in the closing tag"))?;
                self.skip_whitespace();
                if self.bytes.get(self.at) != Some(&b'>') {
                    return Err(self.error_here("expected `>` to end the closing tag"));
                }
                self.at += 1;
                if close != name {
                    return Err(self.error_at(close_at, format!("`</{close}>` doesn't match `<{name}>` from line {}", pos.line)));
                }
                return Ok(XmlElement { name, attrs, children, pos });
            } else if self.starts_with("<!--") {
                self.skip_past("-->", "a comment")?;
            } else if self.starts_with("<![CDATA[") {
                if text.is_empty() {
                    text_pos = self.here();
                }
                self.at += "<![CDATA[".len();
                let start = self.at;
                self.skip_past("]]>", "a CDATA section")?;
                text.push_str(&self.src[start..self.at - 3]);
            } else if self.starts_with("<?") {
                self.skip_past("?>", "a processing instruction")?;
            } else if self.starts_with("<") {
                flush(&mut text, text_pos, &mut children);
                children.push(Node::Element(self.element(depth + 1)?));
                text_pos = self.here();
            } else if self.bytes[self.at] == b'&' {
                if text.is_empty() {
                    text_pos = self.here();
                }
                text.push(self.entity()?);
            } else {
                if text.is_empty() {
                    text_pos = self.here();
                }
                let c = self.rest().chars().next().unwrap();
                text.push(c);
                self.at += c.len_utf8();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(src: &str) -> XmlElement {
        parse(src).unwrap_or_else(|e| panic!("{e}"))
    }

    fn err(src: &str) -> String {
        parse(src).unwrap_err().to_string()
    }

    #[test]
    fn elements_attributes_and_text_are_read() {
        let root = ok(r#"<Stack gap="8" padding:x='12'><Text>Hello</Text><Image src="a.png"/></Stack>"#);
        assert_eq!(root.name, "Stack");
        assert_eq!(root.attr("gap").unwrap().value, "8");
        assert_eq!(root.attr("padding:x").unwrap().value, "12", "names can have a colon, and values single quotes");
        let kids: Vec<_> = root.elements().collect();
        assert_eq!((kids[0].name.as_str(), kids[1].name.as_str()), ("Text", "Image"));
        assert_eq!(kids[0].children, vec![Node::Text("Hello".into(), Pos { line: 1, column: 37 })]);
        assert!(kids[1].children.is_empty());
    }

    #[test]
    fn the_prolog_comments_and_a_byte_order_mark_are_skipped() {
        let root = ok("\u{feff}<?xml version=\"1.0\"?>\n<!DOCTYPE x>\n<!-- hi -->\n<A><!-- inside --><B/></A>\n<!-- after -->\n");
        assert_eq!(root.elements().count(), 1);
        assert_eq!(root.pos, Pos { line: 4, column: 1 });
    }

    #[test]
    fn entities_and_cdata_are_decoded() {
        let root = ok(r#"<T a="&lt;&amp;&#65;&#x42;">x &gt; y &quot;&apos; <![CDATA[<raw & text>]]></T>"#);
        assert_eq!(root.attr("a").unwrap().value, "<&AB");
        assert_eq!(root.children, vec![Node::Text("x > y \"' <raw & text>".into(), Pos { line: 1, column: 29 })]);
    }

    #[test]
    fn line_breaks_in_an_attribute_become_spaces() {
        assert_eq!(ok("<A v=\"a\n\tb\"/>").attr("v").unwrap().value, "a  b");
    }

    #[test]
    fn positions_count_lines_and_columns_in_characters() {
        let root = ok("<A>\n  <B x=\"1\"\n     y=\"é\"/>\n</A>");
        let b = root.elements().next().unwrap();
        assert_eq!(b.pos, Pos { line: 2, column: 3 });
        assert_eq!(b.attr("y").unwrap().pos, Pos { line: 3, column: 6 });
    }

    #[test]
    fn mistakes_are_reported_where_they_are() {
        assert!(err("").contains("no root"));
        assert!(err("<A>").contains("never closed"));
        assert!(err("<A></B>").contains("`</B>` doesn't match `<A>`"));
        assert!(err("<A x=1/>").contains("in quotes"));
        assert!(err("<A x/>").contains("needs a value"));
        assert!(err("<A x=\"1\" x=\"2\"/>").contains("given twice"));
        assert!(err("<A/><B/>").contains("more than one root"));
        assert!(err("<A>&nope;</A>").contains("unknown entity"));
        assert!(err("<A>a & b</A>").contains("entity"));
        assert!(err("<A x=\"<\"/>").contains("&lt;"));
        assert!(err("<A x=\"1\"y=\"2\"/>").contains("expected a space"));
        assert!(err("<A><!-- oops</A>").contains("comment"));
        assert_eq!(parse("<A>\n  <B>\n</A>").unwrap_err().pos.line, 3);
    }

    #[test]
    fn nesting_is_limited() {
        let deep = "<A>".repeat(MAX_DEPTH + 5) + &"</A>".repeat(MAX_DEPTH + 5);
        assert!(err(&deep).contains("nested"));
        let fine = "<A>".repeat(50) + &"</A>".repeat(50);
        assert!(parse(&fine).is_ok());
    }
}
