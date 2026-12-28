//! CSS selector parsing, matching and specificity.
//!
//! Supported subset: type, universal, class, id and attribute selectors,
//! compound selectors, descendant/child/next-sibling/subsequent-sibling
//! combinators, structural and link pseudo-classes, selector lists.
//! Pseudo-elements, functional pseudo-classes and dynamic states
//! (`:hover`, `:focus`, ...) are not matched; unsupported syntax drops the
//! selector rather than misapplying it.

use arete_dom::{Document, NodeId};

#[derive(Debug, Clone, PartialEq)]
pub enum AttrOp {
    Exists,
    Equals,
    Includes,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SimpleSelector {
    Type(String),
    Universal,
    Class(String),
    Id(String),
    Attr {
        name: String,
        op: AttrOp,
        value: String,
    },
    /// Pseudo-class name (lowercase), e.g. `root`, `first-child`, `hover`.
    Pseudo(String),
    Alternatives {
        negate: bool,
        zero_specificity: bool,
        selectors: Vec<Selector>,
    },
    NthChild(i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator {
    Descendant,
    Child,
    NextSibling,
    SubsequentSibling,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CompoundSelector {
    pub simples: Vec<SimpleSelector>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Selector {
    pub compounds: Vec<CompoundSelector>,
    pub combinators: Vec<Combinator>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Specificity {
    pub ids: u32,
    pub classes: u32,
    pub types: u32,
}

impl std::ops::Add for Specificity {
    type Output = Specificity;

    fn add(self, other: Specificity) -> Specificity {
        Specificity {
            ids: self.ids + other.ids,
            classes: self.classes + other.classes,
            types: self.types + other.types,
        }
    }
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

impl Selector {
    /// Parse a single complex selector. Returns `None` for unsupported syntax.
    pub fn parse(input: &str) -> Option<Selector> {
        Self::parse_nested(input, 0)
    }

    fn parse_nested(input: &str, nesting: u8) -> Option<Selector> {
        if nesting > 5 || input.len() > 8192 {
            return None;
        }
        let chars: Vec<char> = input.trim().chars().collect();
        let mut i = 0usize;
        let mut compounds: Vec<CompoundSelector> = Vec::new();
        let mut combinators: Vec<Combinator> = Vec::new();
        let mut current = CompoundSelector {
            simples: Vec::new(),
        };
        let mut pending_combinator: Option<Combinator> = None;

        while i < chars.len() {
            let c = chars[i];
            match c {
                c if c.is_ascii_whitespace() => {
                    while i < chars.len() && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if i < chars.len() && matches!(chars[i], '>' | '+' | '~') {
                        continue; // handled by the combinator branches
                    }
                    if !current.simples.is_empty() && pending_combinator.is_none() {
                        pending_combinator = Some(Combinator::Descendant);
                    }
                    if let Some(comb) = pending_combinator.take()
                        && !current.simples.is_empty()
                    {
                        compounds.push(std::mem::replace(
                            &mut current,
                            CompoundSelector {
                                simples: Vec::new(),
                            },
                        ));
                        combinators.push(comb);
                    }
                }
                '>' => {
                    i += 1;
                    if current.simples.is_empty() {
                        // Leading or duplicate combinator: invalid.
                        return None;
                    }
                    compounds.push(std::mem::replace(
                        &mut current,
                        CompoundSelector {
                            simples: Vec::new(),
                        },
                    ));
                    combinators.push(Combinator::Child);
                    pending_combinator = None;
                    while i < chars.len() && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                }
                '+' | '~' => {
                    let comb = if c == '+' {
                        Combinator::NextSibling
                    } else {
                        Combinator::SubsequentSibling
                    };
                    i += 1;
                    if current.simples.is_empty() {
                        return None;
                    }
                    compounds.push(std::mem::replace(
                        &mut current,
                        CompoundSelector {
                            simples: Vec::new(),
                        },
                    ));
                    combinators.push(comb);
                    pending_combinator = None;
                    while i < chars.len() && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                }
                '*' => {
                    current.simples.push(SimpleSelector::Universal);
                    i += 1;
                }
                '.' => {
                    i += 1;
                    let start = i;
                    while i < chars.len() && is_ident_char(chars[i]) {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    let name: String = chars[start..i].iter().collect();
                    current.simples.push(SimpleSelector::Class(name));
                }
                '#' => {
                    i += 1;
                    let start = i;
                    while i < chars.len() && is_ident_char(chars[i]) {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    let name: String = chars[start..i].iter().collect();
                    current.simples.push(SimpleSelector::Id(name));
                }
                '[' => {
                    i += 1;
                    while i < chars.len() && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let start = i;
                    while i < chars.len() && (is_ident_char(chars[i]) || chars[i] == ':') {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    let name: String = chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    while i < chars.len() && chars[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    let mut op = AttrOp::Exists;
                    let mut value = String::new();
                    if i < chars.len() && chars[i] != ']' {
                        if chars[i] == '=' {
                            op = AttrOp::Equals;
                            i += 1;
                        } else if i + 1 < chars.len() && chars[i + 1] == '=' {
                            op = match chars[i] {
                                '~' => AttrOp::Includes,
                                '^' => AttrOp::Prefix,
                                '$' => AttrOp::Suffix,
                                '*' => AttrOp::Substring,
                                _ => return None,
                            };
                            i += 2;
                        } else {
                            return None;
                        }
                        while i < chars.len() && chars[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        let quote = if i < chars.len() && (chars[i] == '"' || chars[i] == '\'') {
                            let q = chars[i];
                            i += 1;
                            Some(q)
                        } else {
                            None
                        };
                        let vstart = i;
                        while i < chars.len()
                            && match quote {
                                Some(q) => chars[i] != q,
                                None => !chars[i].is_ascii_whitespace() && chars[i] != ']',
                            }
                        {
                            i += 1;
                        }
                        value = chars[vstart..i].iter().collect();
                        if quote.is_some() && i < chars.len() {
                            i += 1;
                        }
                        while i < chars.len() && chars[i].is_ascii_whitespace() {
                            i += 1;
                        }
                    }
                    if i >= chars.len() || chars[i] != ']' {
                        return None;
                    }
                    i += 1;
                    current
                        .simples
                        .push(SimpleSelector::Attr { name, op, value });
                }
                ':' => {
                    i += 1;
                    if i < chars.len() && chars[i] == ':' {
                        // Pseudo-elements are not rendered by this engine yet;
                        // rejecting keeps the selector from being misapplied.
                        return None;
                    }
                    let start = i;
                    while i < chars.len() && is_ident_char(chars[i]) {
                        i += 1;
                    }
                    if i == start {
                        return None;
                    }
                    let name: String = chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    if chars.get(i) == Some(&'(') {
                        let start = i + 1;
                        let mut depth = 1;
                        let mut quote = None;
                        i = start;
                        while i < chars.len() && depth > 0 {
                            let ch = chars[i];
                            if let Some(q) = quote {
                                if ch == q {
                                    quote = None;
                                }
                            } else {
                                match ch {
                                    '"' | '\'' => quote = Some(ch),
                                    '(' => depth += 1,
                                    ')' => depth -= 1,
                                    _ => {}
                                }
                            }
                            i += 1;
                        }
                        if depth != 0 {
                            return None;
                        }
                        let args = chars[start..i - 1].iter().collect::<String>();
                        let simple = match name.as_str() {
                            "is" | "not" | "where" => {
                                let selectors = split_top_level(&args, ',')
                                    .into_iter()
                                    .map(|s| Self::parse_nested(s, nesting + 1))
                                    .collect::<Option<Vec<_>>>()?;
                                if selectors.len() > 64 {
                                    return None;
                                }
                                SimpleSelector::Alternatives {
                                    negate: name == "not",
                                    zero_specificity: name == "where",
                                    selectors,
                                }
                            }
                            "nth-child" => {
                                let (a, b) = nth_formula(&args)?;
                                SimpleSelector::NthChild(a, b)
                            }
                            _ => return None,
                        };
                        current.simples.push(simple);
                        continue;
                    }
                    if !matches!(
                        name.as_str(),
                        "root"
                            | "empty"
                            | "checked"
                            | "disabled"
                            | "enabled"
                            | "first-child"
                            | "last-child"
                            | "only-child"
                            | "link"
                            | "any-link"
                            | "visited"
                            | "hover"
                            | "active"
                            | "focus"
                            | "focus-visible"
                            | "focus-within"
                    ) {
                        return None;
                    }
                    current.simples.push(SimpleSelector::Pseudo(name));
                }
                c if is_ident_char(c) => {
                    let start = i;
                    while i < chars.len() && is_ident_char(chars[i]) {
                        i += 1;
                    }
                    let name: String = chars[start..i]
                        .iter()
                        .collect::<String>()
                        .to_ascii_lowercase();
                    current.simples.push(SimpleSelector::Type(name));
                }
                _ => return None,
            }
        }

        if !current.simples.is_empty() {
            compounds.push(current);
        }
        if compounds.is_empty() || compounds.len() > 64 || combinators.len() + 1 != compounds.len()
        {
            return None;
        }
        Some(Selector {
            compounds,
            combinators,
        })
    }

    pub fn specificity(&self) -> Specificity {
        let mut spec = Specificity::default();
        for compound in &self.compounds {
            for simple in &compound.simples {
                match simple {
                    SimpleSelector::Id(_) => spec.ids += 1,
                    SimpleSelector::Class(_)
                    | SimpleSelector::NthChild(..)
                    | SimpleSelector::Attr { .. }
                    | SimpleSelector::Pseudo(_) => spec.classes += 1,
                    SimpleSelector::Type(_) => spec.types += 1,
                    SimpleSelector::Alternatives {
                        zero_specificity,
                        selectors,
                        ..
                    } => {
                        if !zero_specificity
                            && let Some(highest) = selectors.iter().map(Selector::specificity).max()
                        {
                            spec = spec + highest;
                        }
                    }
                    SimpleSelector::Universal => {}
                }
            }
        }
        spec
    }

    pub fn matches(&self, doc: &Document, node: NodeId) -> bool {
        self.matches_at(doc, node, self.compounds.len() - 1, &mut 1024)
    }

    fn matches_at(&self, doc: &Document, node: NodeId, idx: usize, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        if !compound_matches(doc, node, &self.compounds[idx], budget) {
            return false;
        }
        if idx == 0 {
            return true;
        }
        match self.combinators[idx - 1] {
            Combinator::Child => {
                let parent = doc.parent(node);
                match parent {
                    Some(p) if doc.element(p).is_some() => self.matches_at(doc, p, idx - 1, budget),
                    _ => false,
                }
            }
            Combinator::Descendant => {
                let mut cur = doc.parent(node);
                while let Some(p) = cur
                    && *budget > 0
                {
                    if doc.element(p).is_some() && self.matches_at(doc, p, idx - 1, budget) {
                        return true;
                    }
                    cur = doc.parent(p);
                }
                false
            }
            Combinator::NextSibling => match previous_element_sibling(doc, node) {
                Some(sib) => self.matches_at(doc, sib, idx - 1, budget),
                None => false,
            },
            Combinator::SubsequentSibling => {
                let mut cur = previous_element_sibling(doc, node);
                while let Some(sib) = cur
                    && *budget > 0
                {
                    if self.matches_at(doc, sib, idx - 1, budget) {
                        return true;
                    }
                    cur = previous_element_sibling(doc, sib);
                }
                false
            }
        }
    }
}

fn previous_element_sibling(doc: &Document, node: NodeId) -> Option<NodeId> {
    let parent = doc.parent(node)?;
    let children = doc.children(parent);
    let pos = children.iter().position(|&c| c == node)?;
    children[..pos]
        .iter()
        .rev()
        .copied()
        .find(|&c| doc.element(c).is_some())
}

fn next_element_sibling(doc: &Document, node: NodeId) -> Option<NodeId> {
    let parent = doc.parent(node)?;
    let children = doc.children(parent);
    let pos = children.iter().position(|&c| c == node)?;
    children[pos + 1..]
        .iter()
        .copied()
        .find(|&c| doc.element(c).is_some())
}

fn nth_formula(s: &str) -> Option<(i32, i32)> {
    let s = s
        .split_ascii_whitespace()
        .collect::<String>()
        .to_ascii_lowercase();
    match s.as_str() {
        "even" => Some((2, 0)),
        "odd" => Some((2, 1)),
        _ => {
            if let Some((a, b)) = s.split_once('n') {
                let step = match a {
                    "" | "+" => 1,
                    "-" => -1,
                    _ => a.parse().ok()?,
                };
                let offset = if b.is_empty() {
                    0
                } else if b.starts_with(['+', '-']) {
                    b.parse().ok()?
                } else {
                    return None;
                };
                Some((step, offset))
            } else {
                Some((0, s.parse().ok()?))
            }
        }
    }
}

fn compound_matches(
    doc: &Document,
    node: NodeId,
    compound: &CompoundSelector,
    budget: &mut usize,
) -> bool {
    let Some(el) = doc.element(node) else {
        return false;
    };
    for simple in &compound.simples {
        let ok = match simple {
            SimpleSelector::Universal => true,
            SimpleSelector::Type(name) => el.name == *name,
            SimpleSelector::Id(id) => el.attr("id") == Some(id.as_str()),
            SimpleSelector::Class(class) => el.classes().any(|c| c == class),
            SimpleSelector::Alternatives {
                negate, selectors, ..
            } => {
                let found = selectors
                    .iter()
                    .any(|s| s.matches_at(doc, node, s.compounds.len() - 1, budget));
                *budget > 0 && found != *negate
            }
            SimpleSelector::NthChild(a, b) => doc.parent(node).is_some_and(|parent| {
                let i = doc
                    .children(parent)
                    .iter()
                    .take_while(|&&id| id != node)
                    .filter(|&&id| doc.element(id).is_some())
                    .count() as i64
                    + 1;
                let delta = i - i64::from(*b);
                let step = i64::from(*a);
                delta == 0 || (step != 0 && delta % step == 0 && delta / step >= 0)
            }),
            SimpleSelector::Attr { name, op, value } => match el.attr(name) {
                None => false,
                Some(actual) => match op {
                    AttrOp::Exists => true,
                    AttrOp::Equals => actual == value,
                    AttrOp::Includes => actual.split_ascii_whitespace().any(|t| t == value),
                    AttrOp::Prefix => actual.starts_with(value.as_str()),
                    AttrOp::Suffix => actual.ends_with(value.as_str()),
                    AttrOp::Substring => actual.contains(value.as_str()),
                },
            },
            SimpleSelector::Pseudo(name) => match name.as_str() {
                "root" => doc.parent(node) == Some(doc.root()),
                "empty" => doc
                    .children(node)
                    .iter()
                    .all(|&id| doc.element(id).is_none() && doc.text(id).is_none_or(str::is_empty)),
                "checked" => {
                    matches!(el.name.as_str(), "input" | "option")
                        && (el.attr("checked").is_some() || el.attr("selected").is_some())
                }
                "disabled" | "enabled" => {
                    matches!(
                        el.name.as_str(),
                        "input" | "textarea" | "select" | "button" | "option" | "fieldset"
                    ) && (el.attr("disabled").is_some() == (name == "disabled"))
                }
                "first-child" => previous_element_sibling(doc, node).is_none(),
                "last-child" => next_element_sibling(doc, node).is_none(),
                "only-child" => {
                    previous_element_sibling(doc, node).is_none()
                        && next_element_sibling(doc, node).is_none()
                }
                "link" | "any-link" => {
                    matches!(el.name.as_str(), "a" | "area") && el.attr("href").is_some()
                }
                // Interactive/visited states have no static equivalent yet.
                _ => false,
            },
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Parse a comma-separated selector list, dropping unsupported selectors.
pub fn parse_selector_list(input: &str) -> Vec<Selector> {
    split_top_level(input, ',')
        .into_iter()
        .filter_map(Selector::parse)
        .collect()
}

/// Split on a separator, respecting parentheses and quotes.
pub fn split_top_level(input: &str, sep: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut start = 0usize;
    let mut escape = false;
    for (i, c) in input.char_indices() {
        if escape {
            escape = false;
            continue;
        }
        if c == '\\' {
            escape = true;
            continue;
        }
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                c if c == sep && depth == 0 => {
                    parts.push(&input[start..i]);
                    start = i + c.len_utf8();
                }
                _ => {}
            },
        }
    }
    parts.push(&input[start..]);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use arete_html::parse;

    #[test]
    fn parse_basic_selectors() {
        let s = Selector::parse("div.foo#bar > span").unwrap();
        assert_eq!(s.compounds.len(), 2);
        assert_eq!(s.combinators, vec![Combinator::Child]);
        assert_eq!(
            s.specificity(),
            Specificity {
                ids: 1,
                classes: 1,
                types: 2
            }
        );

        let s = Selector::parse("main div .note span").unwrap();
        assert_eq!(s.compounds.len(), 4);
        assert_eq!(
            s.combinators,
            vec![
                Combinator::Descendant,
                Combinator::Descendant,
                Combinator::Descendant
            ]
        );
    }

    #[test]
    fn reject_unsupported() {
        assert!(Selector::parse("a::before").is_none());
        assert!(Selector::parse("p:not(.x, :unknown)").is_none());
        assert!(Selector::parse("p:nth-child(2n+oops)").is_none());
        assert!(Selector::parse("").is_none());
    }

    #[test]
    fn logical_selectors_and_nth_child_count_only_element_siblings() {
        let doc =
            parse("<div><b></b>text<i></i><!--comment--><p id='pick' class='notice'></p></div>");
        let id = doc.get_element_by_id("pick").unwrap();
        let selector =
            Selector::parse(":where(#pick):is(.notice, #other):not(.skip):nth-child(2n + 1)")
                .unwrap();
        assert_eq!(
            selector.specificity(),
            Specificity {
                ids: 1,
                classes: 2,
                types: 0
            }
        );
        assert!(selector.matches(&doc, id));
        assert!(
            Selector::parse(":not(:is(b,i)):nth-child(-n+3):empty")
                .unwrap()
                .matches(&doc, id)
        );
        assert!(
            !Selector::parse("p:nth-child(even)")
                .unwrap()
                .matches(&doc, id)
        );
    }

    #[test]
    fn structural_and_sibling_selectors() {
        let doc = parse(
            "<div id='outer'><p class='first'>a</p><span>b</span><p class='last'>c</p><i>d</i></div>",
        );
        let p_nodes: Vec<NodeId> = doc
            .descendants(doc.root())
            .into_iter()
            .filter(|&n| doc.element_name(n) == Some("p"))
            .collect();
        let span = doc
            .descendants(doc.root())
            .into_iter()
            .find(|&n| doc.element_name(n) == Some("span"))
            .unwrap();
        let html = doc.find_first_element("html").unwrap();
        let div = doc.find_first_element("div").unwrap();
        assert!(Selector::parse("html:root").unwrap().matches(&doc, html));
        assert!(
            Selector::parse("p:first-child")
                .unwrap()
                .matches(&doc, p_nodes[0])
        );
        assert!(
            !Selector::parse("p:last-child")
                .unwrap()
                .matches(&doc, p_nodes[0])
        );
        assert!(
            !Selector::parse("p:last-child")
                .unwrap()
                .matches(&doc, p_nodes[1])
        );
        let italic = doc
            .descendants(doc.root())
            .into_iter()
            .find(|&n| doc.element_name(n) == Some("i"))
            .unwrap();
        assert!(
            Selector::parse("i:last-child")
                .unwrap()
                .matches(&doc, italic)
        );
        assert!(Selector::parse("p + span").unwrap().matches(&doc, span));
        assert!(Selector::parse("p ~ p").unwrap().matches(&doc, p_nodes[1]));
        assert!(!Selector::parse("span ~ span").unwrap().matches(&doc, span));
        assert_eq!(
            Selector::parse("a:hover").unwrap().specificity(),
            Specificity {
                ids: 0,
                classes: 1,
                types: 1
            }
        );
        // Dynamic pseudo-classes parse but never match static documents.
        assert!(!Selector::parse("div:hover").unwrap().matches(&doc, div));
    }

    #[test]
    fn matching_descendant_and_child() {
        let doc = parse("<div class='outer'><section><p id='x' class='a b'>t</p></section></div>");
        let p = doc.get_element_by_id("x").unwrap();
        assert!(Selector::parse("div p").unwrap().matches(&doc, p));
        assert!(
            Selector::parse("div > section > p")
                .unwrap()
                .matches(&doc, p)
        );
        assert!(!Selector::parse("div > p").unwrap().matches(&doc, p));
        assert!(Selector::parse("p.a.b").unwrap().matches(&doc, p));
        assert!(Selector::parse("#x").unwrap().matches(&doc, p));
        assert!(!Selector::parse("span").unwrap().matches(&doc, p));
    }

    #[test]
    fn attribute_selectors() {
        let doc = parse("<a href='https://example.com/page' data-kind='external link'>x</a>");
        let a = doc.find_first_element("a").unwrap();
        assert!(Selector::parse("[href]").unwrap().matches(&doc, a));
        assert!(Selector::parse("[href^='https']").unwrap().matches(&doc, a));
        assert!(Selector::parse("[href$='page']").unwrap().matches(&doc, a));
        assert!(
            Selector::parse("[href*='example']")
                .unwrap()
                .matches(&doc, a)
        );
        assert!(
            Selector::parse("[data-kind~='external']")
                .unwrap()
                .matches(&doc, a)
        );
        assert!(
            !Selector::parse("[data-kind~='intern']")
                .unwrap()
                .matches(&doc, a)
        );
    }

    #[test]
    fn selector_list() {
        let list = parse_selector_list("h1, h2.big, a:hover, .x, p::before");
        assert_eq!(list.len(), 4);
    }
}
