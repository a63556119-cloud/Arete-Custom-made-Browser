//! Resolve affine CSS sizes without prematurely using the viewport for percentages.
use super::{Dim, Length, selector, to_dim, viewport_lengths};

fn bounded(p: f32, x: f32, min: f32, max: f32) -> Option<Dim> {
    if !p.is_finite() || !x.is_finite() {
        return None;
    }
    if p == 0. {
        Some(Dim::Px(x.min(max).max(min)))
    } else {
        Some(Dim::Responsive {
            percent: p,
            offset: x,
            min,
            max,
        })
    }
}

pub(super) fn size(value: &str, font: f32, root: f32, vp: (f32, f32), depth: u8) -> Option<Dim> {
    if depth > 8 || value.len() > 4096 {
        return None;
    }
    let value = value.trim();
    if !value.contains('(') {
        let converted = viewport_lengths(value, vp);
        let dim = to_dim(
            Length::parse(converted.as_deref().unwrap_or(value))?,
            font,
            root,
        );
        return Some(dim);
    }
    let (name, args) = value.strip_suffix(')')?.split_once('(')?;
    let parse = |arg: &str| size(arg, font, root, vp, depth + 1);
    if name.eq_ignore_ascii_case("calc") {
        let mut offset = 0.;
        let mut percent = 0.;
        let mut sign = 1.;
        let mut need_term = true;
        for token in args.split_ascii_whitespace() {
            if !need_term {
                sign = match token {
                    "+" => 1.,
                    "-" => -1.,
                    _ => return None,
                };
            } else {
                match parse(token)? {
                    Dim::Px(n) => offset += sign * n,
                    Dim::Percent(n) => percent += sign * n,
                    _ => return None,
                }
            }
            need_term = !need_term;
        }
        return if need_term {
            None
        } else {
            bounded(percent, offset, f32::NEG_INFINITY, f32::INFINITY)
        };
    }
    let parts = selector::split_top_level(args, ',');
    let mut lo = f32::NEG_INFINITY;
    let mut hi = f32::INFINITY;
    let mut variable = None;
    let op = name.to_ascii_lowercase();
    if op == "clamp" && parts.len() != 3 || !matches!(op.as_str(), "clamp" | "min" | "max") {
        return None;
    }
    for (i, arg) in parts.iter().enumerate() {
        let d = parse(arg)?;
        if op == "clamp" && i == 1 {
            variable = Some(d);
            continue;
        }
        if let Some(px) = d.px() {
            if op == "max" || (op == "clamp" && i == 0) {
                lo = lo.max(px)
            } else {
                hi = hi.min(px)
            }
        } else if op == "clamp" || variable.replace(d).is_some() {
            return None;
        }
    }
    match variable {
        None if op == "max" => Some(Dim::Px(lo)),
        None => Some(Dim::Px(hi)),
        Some(Dim::Px(x)) => bounded(0., x, lo, hi),
        Some(Dim::Percent(p)) => bounded(p, 0., lo, hi),
        Some(Dim::Responsive {
            percent,
            offset,
            min,
            max,
        }) if min.is_infinite() && max.is_infinite() => bounded(percent, offset, lo, hi),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn containing_block_and_viewport_are_distinct() {
        let parse = |s| size(s, 16., 16., (1200., 800.), 0);
        assert_eq!(
            parse("min(60rem, calc(100% - 32px))")
                .unwrap()
                .resolve(600.),
            568.
        );
        assert_eq!(
            parse("clamp(20rem, 50%, 50vw)").unwrap().resolve(1500.),
            600.
        );
        assert_eq!(parse("calc(100dvh - 4rem)").unwrap().px(), Some(736.));
        assert!(parse("calc(100% - )").is_none());
    }
}
