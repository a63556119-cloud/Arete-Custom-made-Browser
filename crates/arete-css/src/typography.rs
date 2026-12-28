//! Font shorthands must be expanded at their exact cascade position, after
//! custom property substitution and before resolving relative lengths.
use super::{Declaration, MatchedDecl, parse_number, responsive};

/// Split a list of CSS components while preserving quoted names and spaces
/// inside math functions. A slash only separates font size and line height.
pub(super) fn components(value: &str, slash: bool) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut quote = None;
    let mut depth = 0usize;
    let mut escaped = false;
    let mut start = 0;
    for (i, c) in value.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if quote.is_some() {
            if quote == Some(c) {
                quote = None;
            }
        } else {
            match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                _ if depth == 0 && (c.is_ascii_whitespace() || (slash && c == '/')) => {
                    if i > start {
                        parts.push(&value[start..i]);
                    }
                    if c == '/' {
                        parts.push("/");
                    }
                    start = i + c.len_utf8();
                }
                _ => {}
            }
        }
    }
    if start < value.len() {
        parts.push(&value[start..]);
    }
    parts
}

pub(super) fn font_size(value: &str, parent: f32, root: f32, vp: (f32, f32)) -> Option<f32> {
    let size = match value.trim().to_ascii_lowercase().as_str() {
        "inherit" | "unset" => parent,
        "xx-small" => 9.,
        "x-small" => 10.,
        "small" => 13.,
        "medium" | "initial" => 16.,
        "large" => 18.,
        "x-large" => 24.,
        "xx-large" => 32.,
        "xxx-large" => 48.,
        "larger" => parent * 1.2,
        "smaller" => parent / 1.2,
        _ => responsive::size(value, parent, root, vp, 0)?.resolve(parent),
    };
    (size.is_finite() && size >= 0.).then_some(size.min(512.))
}

fn parse_font(value: &str) -> Option<[(&'static str, String); 5]> {
    let parts = components(value, true);
    let mut style = "normal";
    let mut weight = "normal";
    let mut i = 0;
    while let Some(&token) = parts.get(i) {
        match token.to_ascii_lowercase().as_str() {
            "normal" | "small-caps" => {}
            "italic" | "oblique" => style = token,
            "bold" | "bolder" | "lighter" => weight = token,
            _ if parse_number(token).is_some_and(|v| (1.0..=1000.).contains(&v)) => weight = token,
            _ => break,
        }
        i += 1;
    }
    let size = *parts.get(i)?;
    font_size(size, 16., 16., (1024., 768.))?;
    i += 1;
    let mut line = "normal";
    if parts.get(i) == Some(&"/") {
        line = *parts.get(i + 1)?;
        if !line.eq_ignore_ascii_case("normal")
            && parse_number(line).is_none()
            && responsive::size(line, 16., 16., (1024., 768.), 0).is_none()
        {
            return None;
        }
        i += 2;
    }
    if i >= parts.len() || parts[i..].contains(&"/") {
        return None;
    }
    Some([
        ("font-style", style.into()),
        ("font-weight", weight.into()),
        ("font-size", size.into()),
        ("line-height", line.into()),
        ("font-family", parts[i..].join(" ")),
    ])
}

pub(super) fn expand(decls: Vec<MatchedDecl>) -> Vec<MatchedDecl> {
    if !decls.iter().any(|d| d.decl.name == "font") {
        return decls;
    }
    let mut result = Vec::with_capacity(decls.len() + 4);
    for d in decls {
        if d.decl.name != "font" {
            result.push(d);
            continue;
        }
        if let Some(parts) = parse_font(&d.decl.value) {
            for (name, value) in parts {
                result.push(MatchedDecl {
                    decl: Declaration {
                        name: name.into(),
                        value,
                        important: d.decl.important,
                    },
                    ..d
                });
            }
        }
    }
    result
}
