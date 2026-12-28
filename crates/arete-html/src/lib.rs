//! Arete HTML: tokenizer and simplified tree construction.
//!
//! This is an independent implementation written against the WHATWG HTML
//! parsing model. It deliberately implements a practical subset for the first
//! milestone: implied `html`/`head`/`body`, void elements, common auto-closing
//! rules, raw-text elements and character references. It is not yet a
//! conforming full tree builder; gaps are tracked in docs/WEB_COMPATIBILITY.md.

use arete_dom::{Document, NodeId};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Doctype,
    StartTag {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    EndTag {
        name: String,
    },
    Text(String),
    Comment(String),
}

const VOID_ELEMENTS: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

const RAW_TEXT_ELEMENTS: &[&str] = &["script", "style"];
const RCDATA_ELEMENTS: &[&str] = &["title", "textarea"];

fn is_void(name: &str) -> bool {
    VOID_ELEMENTS.contains(&name)
}

fn is_raw_text(name: &str) -> bool {
    RAW_TEXT_ELEMENTS.contains(&name)
}

fn is_rcdata(name: &str) -> bool {
    RCDATA_ELEMENTS.contains(&name)
}

/// Parse an HTML document into an Arete DOM tree.
pub fn parse(input: &str) -> Document {
    let mut tb = TreeBuilder::new();
    scan(input, |token| match token {
        Token::Doctype => {}
        Token::StartTag {
            name,
            attrs,
            self_closing,
        } => tb.insert_start_tag(&name, attrs, self_closing),
        Token::EndTag { name } => tb.insert_end_tag(&name),
        Token::Text(text) => tb.insert_text(text),
        Token::Comment(text) => tb.insert_comment(text),
    });
    tb.ensure_body();
    tb.doc
}

pub fn tokenize(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    scan(input, |token| tokens.push(token));
    tokens
}

// Emit tokens directly into the tree builder. No second token arena or
// duplicate copies of text and attribute buffers are required for parsing.
fn scan(input: &str, mut emit: impl FnMut(Token)) {
    let chars: Vec<char> = input.chars().collect();

    let mut pos = 0usize;
    let len = chars.len();

    while pos < len {
        let c = chars[pos];
        if c != '<' {
            let start = pos;
            while pos < len && chars[pos] != '<' {
                pos += 1;
            }
            let raw: String = chars[start..pos].iter().collect();
            emit(Token::Text(if raw.contains('&') {
                decode_entities(&raw)
            } else {
                raw
            }));
            continue;
        }

        // Comment
        if starts_with_at(&chars, pos, "<!--") {
            let start = pos + 4;
            let mut end = len;
            let mut i = start;
            while i + 2 < len {
                if chars[i] == '-' && chars[i + 1] == '-' && chars[i + 2] == '>' {
                    end = i;
                    i += 3;
                    break;
                }
                i += 1;
            }
            if end == len {
                pos = len;
            } else {
                pos = i;
            }
            let text: String = chars[start..end.min(len)].iter().collect();
            emit(Token::Comment(text));
            continue;
        }

        // Doctype or bogus declaration
        if starts_with_at(&chars, pos, "<!") {
            let mut i = pos + 2;
            while i < len && chars[i] != '>' {
                i += 1;
            }
            let decl: String = chars[pos + 2..i.min(len)]
                .iter()
                .collect::<String>()
                .trim()
                .to_ascii_lowercase();
            if decl.starts_with("doctype") {
                emit(Token::Doctype);
            }
            pos = (i + 1).min(len);
            continue;
        }

        // End tag
        if starts_with_at(&chars, pos, "</") {
            let mut i = pos + 2;
            let name_start = i;
            while i < len && is_tag_name_char(chars[i]) {
                i += 1;
            }
            if i == name_start {
                // "</>" or "</ ...": bogus comment; skip to '>'
                while i < len && chars[i] != '>' {
                    i += 1;
                }
                pos = (i + 1).min(len);
                continue;
            }
            let name: String = chars[name_start..i]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();
            while i < len && chars[i] != '>' {
                i += 1;
            }
            emit(Token::EndTag { name });
            pos = (i + 1).min(len);
            continue;
        }

        // Start tag
        if pos + 1 < len && chars[pos + 1].is_ascii_alphabetic() {
            let mut i = pos + 1;
            let name_start = i;
            while i < len && is_tag_name_char(chars[i]) {
                i += 1;
            }
            let name: String = chars[name_start..i]
                .iter()
                .collect::<String>()
                .to_ascii_lowercase();

            let mut attrs: Vec<(String, String)> = Vec::new();
            let mut self_closing = false;

            loop {
                while i < len && chars[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i >= len {
                    break;
                }
                if chars[i] == '>' {
                    i += 1;
                    break;
                }
                if chars[i] == '/' {
                    i += 1;
                    if i < len && chars[i] == '>' {
                        self_closing = true;
                        i += 1;
                        break;
                    }
                    continue;
                }
                // Attribute name
                let attr_start = i;
                while i < len
                    && !chars[i].is_ascii_whitespace()
                    && chars[i] != '='
                    && chars[i] != '>'
                    && chars[i] != '/'
                {
                    i += 1;
                }
                let attr_name: String = chars[attr_start..i]
                    .iter()
                    .collect::<String>()
                    .to_ascii_lowercase();
                if attr_name.is_empty() {
                    i += 1;
                    continue;
                }
                while i < len && chars[i].is_ascii_whitespace() {
                    i += 1;
                }
                let mut value = String::new();
                if i < len && chars[i] == '=' {
                    i += 1;
                    while i < len && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if i < len && (chars[i] == '"' || chars[i] == '\'') {
                        let quote = chars[i];
                        i += 1;
                        let vstart = i;
                        while i < len && chars[i] != quote {
                            i += 1;
                        }
                        value = chars[vstart..i].iter().collect();
                        if i < len {
                            i += 1;
                        }
                    } else {
                        let vstart = i;
                        while i < len && !chars[i].is_ascii_whitespace() && chars[i] != '>' {
                            i += 1;
                        }
                        value = chars[vstart..i].iter().collect();
                    }
                }
                if !attrs.iter().any(|(k, _)| *k == attr_name) {
                    attrs.push((
                        attr_name,
                        if value.contains('&') {
                            decode_entities(&value)
                        } else {
                            value
                        },
                    ));
                }
            }

            let is_raw = !self_closing && (is_raw_text(&name) || is_rcdata(&name));
            emit(Token::StartTag {
                name: name.clone(),
                attrs,
                self_closing,
            });
            pos = i;

            if is_raw {
                // Consume raw text until the matching end tag.
                let lower: Vec<char> = name.chars().collect();
                let mut j = pos;
                let mut end_content = len;
                let mut end_after = len;
                while j < len {
                    if chars[j] == '<'
                        && j + 1 < len
                        && chars[j + 1] == '/'
                        && matches_ci(&chars, j + 2, &lower)
                    {
                        let after = j + 2 + lower.len();
                        if after >= len || chars[after] == '>' || chars[after].is_ascii_whitespace()
                        {
                            end_content = j;
                            let mut k = after;
                            while k < len && chars[k] != '>' {
                                k += 1;
                            }
                            end_after = (k + 1).min(len);
                            break;
                        }
                    }
                    j += 1;
                }
                let content: String = chars[pos..end_content].iter().collect();
                let content = if is_raw_text(&name) {
                    content
                } else {
                    decode_entities(&content)
                };
                if !content.is_empty() {
                    emit(Token::Text(content));
                }
                emit(Token::EndTag { name });
                pos = end_after;
            }
            continue;
        }

        // Lone '<'
        emit(Token::Text("<".to_string()));
        pos += 1;
    }
}

fn is_tag_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == ':' || c == '_'
}

fn starts_with_at(chars: &[char], pos: usize, needle: &str) -> bool {
    let n: Vec<char> = needle.chars().collect();
    if pos + n.len() > chars.len() {
        return false;
    }
    chars[pos..pos + n.len()] == n[..]
}

fn matches_ci(chars: &[char], pos: usize, needle_lower: &[char]) -> bool {
    if pos + needle_lower.len() > chars.len() {
        return false;
    }
    for (i, want) in needle_lower.iter().enumerate() {
        if !chars[pos + i].to_ascii_lowercase().eq(want) {
            return false;
        }
    }
    true
}

/// Decode HTML character references. Unknown references are preserved.
pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_owned();
    }
    let mut out = String::with_capacity(input.len());
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '&' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        // Try numeric reference
        let mut j = i + 1;
        if j < chars.len() && chars[j] == '#' {
            let hex = j + 1 < chars.len() && (chars[j + 1] == 'x' || chars[j + 1] == 'X');
            if hex {
                j += 1;
            }
            let start = j + 1;
            j = start;
            while j < chars.len()
                && chars[j].is_ascii_hexdigit()
                && (hex || chars[j].is_ascii_digit())
            {
                j += 1;
            }
            if j > start && j < chars.len() && chars[j] == ';' {
                let digits: String = chars[start..j].iter().collect();
                if let Ok(code) = u32::from_str_radix(&digits, if hex { 16 } else { 10 })
                    && let Some(ch) = char::from_u32(code)
                {
                    out.push(ch);
                    i = j + 1;
                    continue;
                }
            }
        } else {
            // Named reference
            let mut k = i + 1;
            while k < chars.len() && chars[k].is_ascii_alphanumeric() {
                k += 1;
            }
            if k > i + 1 && k < chars.len() && chars[k] == ';' {
                let name: String = chars[i + 1..k].iter().collect();
                if let Some(ch) = named_entity(&name) {
                    out.push(ch);
                    i = k + 1;
                    continue;
                }
            }
        }
        out.push('&');
        i += 1;
    }
    out
}

fn named_entity(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{00A0}',
        "copy" => '\u{00A9}',
        "reg" => '\u{00AE}',
        "trade" => '\u{2122}',
        "hellip" => '\u{2026}',
        "mdash" => '\u{2014}',
        "ndash" => '\u{2013}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "laquo" => '\u{00AB}',
        "raquo" => '\u{00BB}',
        "times" => '\u{00D7}',
        "divide" => '\u{00F7}',
        "deg" => '\u{00B0}',
        "middot" => '\u{00B7}',
        "bull" => '\u{2022}',
        "euro" => '\u{20AC}',
        "pound" => '\u{00A3}',
        "yen" => '\u{00A5}',
        "cent" => '\u{00A2}',
        "sect" => '\u{00A7}',
        "para" => '\u{00B6}',
        "plusmn" => '\u{00B1}',
        "micro" => '\u{00B5}',
        "larr" => '\u{2190}',
        "rarr" => '\u{2192}',
        "uarr" => '\u{2191}',
        "darr" => '\u{2193}',
        "harr" => '\u{2194}',
        "hearts" => '\u{2665}',
        "spades" => '\u{2660}',
        "clubs" => '\u{2663}',
        "diams" => '\u{2666}',
        "minus" => '\u{2212}',
        "le" => '\u{2264}',
        "ge" => '\u{2265}',
        "ne" => '\u{2260}',
        _ => return None,
    })
}

struct TreeBuilder {
    doc: Document,
    stack: Vec<NodeId>,
    html: Option<NodeId>,
    head: Option<NodeId>,
    body: Option<NodeId>,
    body_started: bool,
}

impl TreeBuilder {
    fn new() -> Self {
        Self {
            doc: Document::new(),
            stack: Vec::new(),
            html: None,
            head: None,
            body: None,
            body_started: false,
        }
    }

    fn ensure_html(&mut self) -> NodeId {
        if let Some(h) = self.html {
            return h;
        }
        let h = self.doc.create_element("html");
        self.doc.append_child(self.doc.root(), h);
        self.html = Some(h);
        if !self.stack.contains(&h) {
            self.stack.push(h);
        }
        h
    }

    fn ensure_head(&mut self) -> NodeId {
        if let Some(h) = self.head {
            if !self.stack.contains(&h) {
                self.stack.push(h);
            }
            return h;
        }
        let html = self.ensure_html();
        let h = self.doc.create_element("head");
        self.doc.append_child(html, h);
        self.head = Some(h);
        if !self.stack.contains(&h) {
            self.stack.push(h);
        }
        h
    }

    fn ensure_body(&mut self) -> NodeId {
        if let Some(b) = self.body {
            self.body_started = true;
            if !self.stack.contains(&b) {
                let head = self.head;
                let html = self.html;
                self.stack.retain(|n| Some(*n) != head && Some(*n) != html);
                self.stack.push(b);
            }
            return b;
        }
        let html = self.ensure_html();
        // Close head if open.
        let head = self.head;
        self.stack.retain(|n| Some(*n) != head);
        let b = self.doc.create_element("body");
        self.doc.append_child(html, b);
        self.body = Some(b);
        self.body_started = true;
        let html_id = self.html;
        self.stack.retain(|n| Some(*n) != html_id);
        self.stack.push(b);
        b
    }

    fn current(&self) -> NodeId {
        self.stack
            .last()
            .copied()
            .unwrap_or_else(|| self.doc.root())
    }

    fn pop_until(&mut self, name: &str) {
        if let Some(idx) = self
            .stack
            .iter()
            .rposition(|&n| self.doc.element_name(n) == Some(name))
        {
            self.stack.truncate(idx);
        }
    }

    // Implied end tags can close through formatting elements, but must
    // never escape the nested list, table or select that owns them.
    fn close_in_scope(&mut self, names: &[&str], boundaries: &[&str]) {
        for i in (0..self.stack.len()).rev() {
            if let Some(tag) = self.doc.element_name(self.stack[i]) {
                if boundaries.contains(&tag) {
                    break;
                }
                if names.contains(&tag) {
                    self.stack.truncate(i);
                    break;
                }
            }
        }
    }

    fn insert_start_tag(&mut self, name: &str, attrs: Vec<(String, String)>, self_closing: bool) {
        match name {
            "html" => {
                let node = self.ensure_html();
                self.doc.merge_attrs(node, &attrs);
                return;
            }
            "head" => {
                if !self.body_started {
                    let node = self.ensure_head();
                    self.doc.merge_attrs(node, &attrs);
                }
                return;
            }
            "body" => {
                let node = self.ensure_body();
                self.doc.merge_attrs(node, &attrs);
                return;
            }
            _ => {}
        }

        // Head-only metadata before the body starts.
        let head_tag = matches!(
            name,
            "title" | "meta" | "link" | "style" | "base" | "script" | "noscript"
        );
        if head_tag && !self.body_started {
            self.ensure_head();
            let parent = self.current();
            let node = self.doc.create_element_with_attrs(name, attrs);
            self.doc.append_child(parent, node);
            if !is_void(name) && !self_closing && self.stack.len() < 96 {
                self.stack.push(node);
            }
            return;
        }

        self.ensure_body();

        if matches!(
            name,
            "p" | "div"
                | "article"
                | "aside"
                | "address"
                | "section"
                | "form"
                | "nav"
                | "main"
                | "header"
                | "footer"
                | "blockquote"
                | "table"
                | "ul"
                | "ol"
                | "dl"
                | "li"
                | "dt"
                | "dd"
                | "h1"
                | "h2"
                | "h3"
                | "h4"
                | "h5"
                | "h6"
                | "pre"
                | "hr"
                | "figure"
                | "figcaption"
                | "fieldset"
                | "details"
        ) {
            self.close_in_scope(&["p"], &["button", "td", "th", "table", "template"]);
        }
        match name {
            "li" => self.close_in_scope(&["li"], &["ul", "ol", "menu", "table"]),
            "dt" | "dd" => self.close_in_scope(&["dt", "dd"], &["dl", "table"]),
            "option" => self.close_in_scope(&["option"], &["select", "datalist"]),
            "td" | "th" => self.close_in_scope(&["td", "th"], &["tr", "table"]),
            "tr" => self.close_in_scope(&["tr"], &["table"]),
            "thead" | "tbody" | "tfoot" => {
                self.close_in_scope(&["tr"], &["table"]);
                self.close_in_scope(&["thead", "tbody", "tfoot"], &["table"]);
            }
            "a" => self.pop_until("a"),
            _ => {}
        }

        // Omitted row groups and rows still participate in CSS child selectors.
        if matches!(name, "td" | "th" | "tr") && self.stack.len() < 94 {
            if self.doc.element_name(self.current()) == Some("table") {
                self.insert_start_tag("tbody", Vec::new(), false);
            }
            if name != "tr"
                && matches!(
                    self.doc.element_name(self.current()),
                    Some("tbody" | "thead" | "tfoot")
                )
            {
                self.insert_start_tag("tr", Vec::new(), false);
            }
        }
        let parent = self.current();
        let node = self.doc.create_element_with_attrs(name, attrs);
        self.doc.append_child(parent, node);
        if !is_void(name) && !self_closing && self.stack.len() < 96 {
            self.stack.push(node);
        }
    }

    fn insert_end_tag(&mut self, name: &str) {
        match name {
            "html" | "body" => return, // Content continues inside the body.
            "head" => {
                if let Some(head) = self.head {
                    self.stack.retain(|n| *n != head);
                }
                return;
            }
            _ => {}
        }
        if self
            .stack
            .iter()
            .any(|&n| self.doc.element_name(n) == Some(name))
        {
            self.pop_until(name);
        }
    }

    fn insert_text(&mut self, text: String) {
        if text.is_empty() {
            return;
        }
        // Text inside an open non-structural element (title, style, script,
        // textarea, or any body element) belongs to that element.
        if let Some(&top) = self.stack.last() {
            let inside_element = match self.doc.element_name(top) {
                Some("html") | Some("head") | None => false,
                Some(_) => true,
            };
            if inside_element {
                let node = self.doc.create_text(text);
                self.doc.append_child(top, node);
                return;
            }
        }
        let whitespace_only = text.chars().all(|c| c.is_ascii_whitespace());
        if !self.body_started {
            if whitespace_only {
                return;
            }
            self.ensure_body();
        }
        let parent = self.current();
        let node = self.doc.create_text(text);
        self.doc.append_child(parent, node);
    }

    fn insert_comment(&mut self, text: String) {
        if self.html.is_none() {
            let c = self.doc.create_comment(text);
            self.doc.append_child(self.doc.root(), c);
            return;
        }
        let parent = self.current();
        let c = self.doc.create_comment(text);
        self.doc.append_child(parent, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(doc: &Document, name: &str) -> Option<NodeId> {
        doc.find_first_element(name)
    }

    #[test]
    fn basic_document() {
        let doc = parse(
            "<!DOCTYPE html><html><head><title>T</title></head><body><p>Hello</p></body></html>",
        );
        let p = find(&doc, "p").expect("p element");
        assert_eq!(doc.text_content(p), "Hello");
        assert_eq!(doc.title().as_deref(), Some("T"));
        let html = find(&doc, "html").unwrap();
        let head = find(&doc, "head").unwrap();
        let body = find(&doc, "body").unwrap();
        assert_eq!(doc.parent(head), Some(html));
        assert_eq!(doc.parent(body), Some(html));
    }

    #[test]
    fn implied_elements() {
        let doc = parse("just text");
        assert!(find(&doc, "html").is_some());
        assert!(find(&doc, "body").is_some());
        let body = find(&doc, "body").unwrap();
        assert_eq!(doc.text_content(body).trim(), "just text");
    }

    #[test]
    fn html_body_and_head_keep_their_attributes() {
        let doc = parse(
            "<!doctype html><html lang='en' class='root'><head data-k='v'><title>T</title></head>\
             <body class='page' style='background-color: #0b0e14'><p>x</p></body></html>",
        );
        let html = find(&doc, "html").unwrap();
        let head = find(&doc, "head").unwrap();
        let body = find(&doc, "body").unwrap();
        assert_eq!(doc.attr(html, "lang"), Some("en"));
        assert_eq!(doc.attr(html, "class"), Some("root"));
        assert_eq!(doc.attr(head, "data-k"), Some("v"));
        assert_eq!(doc.attr(body, "style"), Some("background-color: #0b0e14"));
        assert_eq!(doc.attr(body, "class"), Some("page"));
    }

    #[test]
    fn repeated_body_attributes_do_not_duplicate() {
        let doc = parse("<body class='a'><p>x</p></body><body class='b' id='two'>y</body>");
        let body = find(&doc, "body").unwrap();
        assert_eq!(doc.attr(body, "class"), Some("a"));
        assert_eq!(doc.attr(body, "id"), Some("two"));
    }

    #[test]
    fn attributes_and_entities() {
        let doc = parse(
            r#"<a href="/x?a=1&amp;b=2" title='q"q' data-x=bare>link &lt;here&gt; &#169; &#x41;</a>"#,
        );
        let a = find(&doc, "a").unwrap();
        assert_eq!(doc.attr(a, "href"), Some("/x?a=1&b=2"));
        assert_eq!(doc.attr(a, "title"), Some("q\"q"));
        assert_eq!(doc.attr(a, "data-x"), Some("bare"));
        assert_eq!(doc.text_content(a), "link <here> \u{00A9} A");
    }

    #[test]
    fn void_elements_do_not_nest() {
        let doc = parse("<div><img src=x><br><span>after</span></div>");
        let div = find(&doc, "div").unwrap();
        let span = find(&doc, "span").unwrap();
        assert_eq!(doc.parent(span), Some(div));
    }

    #[test]
    fn optional_end_tags_do_not_swallow_results() {
        let doc = parse(
            "<p><em>Intro<div id='results'><ol><li><b>one<li id='two'>two<ul><li>inner</ul></ol><table><tr><td><i>left<td id='cell'>right</table></div>",
        );
        for (id, parent) in [("results", "body"), ("two", "ol"), ("cell", "tr")] {
            let node = doc.get_element_by_id(id).unwrap();
            assert_eq!(doc.element_name(doc.parent(node).unwrap()), Some(parent));
        }
        assert_eq!(
            doc.text_content(doc.get_element_by_id("two").unwrap()),
            "twoinner"
        );
    }

    #[test]
    fn omitted_table_structure() {
        let doc = parse("<table><td>one<td>two<tr><td>three</table>");
        let group = find(&doc, "tbody").unwrap();
        assert_eq!(doc.children(group).len(), 2);
        assert_eq!(doc.text_content(group), "onetwothree");
    }

    #[test]
    fn auto_close_li() {
        let doc = parse("<ul><li>one<li>two</ul>");
        let ul = find(&doc, "ul").unwrap();
        let items: Vec<_> = doc
            .children(ul)
            .iter()
            .filter(|id| doc.element_name(**id) == Some("li"))
            .copied()
            .collect();
        assert_eq!(items.len(), 2);
        assert_eq!(doc.text_content(items[0]).trim(), "one");
        assert_eq!(doc.text_content(items[1]).trim(), "two");
    }

    #[test]
    fn raw_style_and_script() {
        let doc = parse(
            "<head><style>body { color: red }</style></head><body><script>if (a < b) { x(); }</script></body>",
        );
        let style = find(&doc, "style").unwrap();
        assert_eq!(doc.text_content(style), "body { color: red }");
        let script = find(&doc, "script").unwrap();
        assert!(doc.text_content(script).contains("a < b"));
    }

    #[test]
    fn malformed_recovery() {
        let doc = parse("<div><p>one<b>bold<div>two</p></div></div><span>tail");
        let body = find(&doc, "body").unwrap();
        let text = doc.text_content(body);
        assert!(text.contains("one"));
        assert!(text.contains("bold"));
        assert!(text.contains("two"));
        assert!(text.contains("tail"));
    }

    #[test]
    fn comments_are_preserved() {
        let doc = parse("<body><!-- note --><p>x</p></body>");
        let found = doc.find(|n| matches!(n.data, arete_dom::NodeData::Comment(_)));
        assert!(found.is_some());
    }

    #[test]
    fn self_closing_syntax() {
        let doc = parse("<div><br/><input type=\"text\"/><p>ok</p></div>");
        let div = find(&doc, "div").unwrap();
        assert_eq!(doc.element_name(div), Some("div"));
        let p = find(&doc, "p").unwrap();
        assert_eq!(doc.parent(p), Some(div));
    }

    #[test]
    fn entity_edge_cases() {
        assert_eq!(decode_entities("&amp;"), "&");
        assert_eq!(decode_entities("&unknown;"), "&unknown;");
        assert_eq!(decode_entities("a & b"), "a & b");
        assert_eq!(decode_entities("&#65;&#x42;"), "AB");
        assert_eq!(decode_entities("&#xZZ;"), "&#xZZ;");
    }
}

#[cfg(test)]
#[test]
fn preserves_short_text_after_trailing_comment() {
    let doc = parse("<body>before<!-- hello -->ok");
    assert!(
        doc.text_content(doc.find_first_element("body").unwrap())
            .ends_with("ok")
    );
}
