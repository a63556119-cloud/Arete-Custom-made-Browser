//! Media range syntax and a conservative subset of feature detection.
use super::{MediaCondition, parse_px};

fn bound(key: &str, op: &str, value: &str, reverse: bool) -> Option<MediaCondition> {
    use MediaCondition::*;
    let n = parse_px(value.trim()).filter(|n| n.is_finite())?;
    let op = if reverse {
        match op {
            "<" => ">",
            "<=" => ">=",
            ">" => "<",
            ">=" => "<=",
            x => x,
        }
    } else {
        op
    };
    let horizontal = match key.trim() {
        "width" => true,
        "height" => false,
        _ => return None,
    };
    let min = |x| {
        if horizontal {
            MinWidth(x)
        } else {
            MinHeight(x)
        }
    };
    let max = |x| {
        if horizontal {
            MaxWidth(x)
        } else {
            MaxHeight(x)
        }
    };
    Some(match op {
        "<" => max(n.next_down()),
        "<=" => max(n),
        ">" => min(n.next_up()),
        ">=" => min(n),
        "=" => Both(Box::new((min(n), max(n)))),
        _ => return None,
    })
}
pub(super) fn range(expr: &str) -> Option<MediaCondition> {
    fn split(s: &str) -> Option<(&str, &str, &str)> {
        let pos = s.find(['<', '>', '='])?;
        let size = if s[pos + 1..].starts_with('=') { 2 } else { 1 };
        Some((&s[..pos], &s[pos..pos + size], &s[pos + size..]))
    }
    let (left, op, tail) = split(expr)?;
    if let Some((axis, second, right)) = split(tail) {
        if op.starts_with('=') || op.as_bytes()[0] != second.as_bytes()[0] {
            return None;
        }
        return Some(MediaCondition::Both(Box::new((
            bound(axis, op, left, true)?,
            bound(axis, second, right, false)?,
        ))));
    }
    bound(left, op, tail, false).or_else(|| bound(tail, op, left, true))
}

// Unknown feature tests remain unknown, including under negation.
pub(super) fn supports(input: &str, level: u8) -> Option<bool> {
    if level > 12 || input.len() > 4096 {
        return None;
    }
    let s = input.trim();
    if let Some(child) = s.strip_prefix("not ") {
        return supports(child, level + 1).map(|v| !v);
    }
    let mut depth = 0usize;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1)?,
            ' ' if depth == 0 => {
                for (word, and) in [(" and ", true), (" or ", false)] {
                    if let Some(rest) = s[i..].strip_prefix(word) {
                        let a = supports(&s[..i], level + 1)?;
                        let b = supports(rest, level + 1)?;
                        return Some(if and { a && b } else { a || b });
                    }
                }
            }
            _ => {}
        }
    }
    let body = s.strip_prefix('(')?.strip_suffix(')')?.trim();
    if body.starts_with('(') || body.starts_with("not ") {
        return supports(body, level + 1);
    }
    let (name, v) = body.split_once(':')?;
    let v = v.trim();
    match name.trim() {
        "display" => Some(matches!(v, "block" | "inline" | "flex" | "grid" | "none")),
        "position" => Some(matches!(v, "relative" | "absolute" | "static")),
        "box-sizing" => Some(matches!(v, "content-box" | "border-box")),
        "gap" | "row-gap" | "column-gap" => Some(parse_px(v).is_some()),
        "width" | "height" => Some(super::responsive::size(v, 16., 16., (800., 600.), 0).is_some()),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::super::*;
    #[test]
    fn ranges_preserve_exclusive_endpoints() {
        for expr in [
            "(30em <= width < 800px)",
            "(800px > width >= 480px)",
            "(width>=480px) and (width<800px)",
        ] {
            let q = parse_media_list(expr);
            for (w, ok) in [(479.5, false), (480., true), (799.75, true), (800., false)] {
                assert_eq!(q.matches_size(w, 600.), ok, "{expr} at {w}");
            }
        }
        assert!(parse_media_list("(height = 600px)").matches_size(360., 600.));
        assert!(!parse_media_list("(500px < width > 600px)").matches(700.));
    }
    #[test]
    fn feature_conditions_retain_nested_media() {
        let s = parse_stylesheet(
            "@supports (display:grid) and (gap: 8px){@media (width > 500px){main{display:grid}}} @supports (display:nope){aside{display:none}} @supports not (mystery: thing){div{display:none}}",
        );
        assert_eq!(s.rules.len(), 1);
        assert!(s.rules[0].media.matches(501.));
        assert!(!s.rules[0].media.matches(500.));
    }
}
