//! CSS value parsing helpers: lengths, colors, numbers, keywords.

use arete_types::Color;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Px(f32),
    Em(f32),
    Rem(f32),
    Percent(f32),
}

impl Length {
    pub fn parse(input: &str) -> Option<Length> {
        let s = input.trim().to_ascii_lowercase();
        if s.is_empty() {
            return None;
        }
        let (num_part, unit) = split_number_unit(&s);
        let value: f32 = num_part.parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        match unit {
            "" => {
                if value == 0.0 {
                    Some(Length::Px(0.0))
                } else {
                    None
                }
            }
            "px" => Some(Length::Px(value)),
            "em" => Some(Length::Em(value)),
            "rem" => Some(Length::Rem(value)),
            "%" => Some(Length::Percent(value)),
            "pt" => Some(Length::Px(value * 4.0 / 3.0)),
            _ => None,
        }
    }

    /// Resolve to pixels. `em` resolves against `font_size`, `rem` against
    /// `root_font_size`, and `%` against `basis` when provided.
    pub fn resolve(self, font_size: f32, root_font_size: f32, basis: Option<f32>) -> Option<f32> {
        match self {
            Length::Px(v) => Some(v),
            Length::Em(v) => Some(v * font_size),
            Length::Rem(v) => Some(v * root_font_size),
            Length::Percent(v) => basis.map(|b| b * v / 100.0),
        }
    }
}

fn split_number_unit(s: &str) -> (&str, &str) {
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut seen_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_digit() {
            i += 1;
        } else if b == b'.' && !seen_dot {
            seen_dot = true;
            i += 1;
        } else {
            break;
        }
    }
    (&s[..i], s[i..].trim())
}

pub fn parse_number(input: &str) -> Option<f32> {
    let v: f32 = input.trim().parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

/// Parse a CSS color value. Supports hex, `rgb()`/`rgba()`, and a practical
/// set of named colors. Returns `None` for unsupported values.
pub fn parse_color(input: &str) -> Option<Color> {
    let s = input.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    if s.starts_with('#') {
        return Color::from_hex(&s);
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|r| r.strip_suffix(')')) {
        return parse_rgb_args(inner, 1.0);
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
        return parse_rgb_args(inner, 1.0);
    }
    named_color(&s)
}

fn parse_rgb_args(inner: &str, default_alpha: f32) -> Option<Color> {
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        if let Some(pct) = p.strip_suffix('%') {
            let v: f32 = pct.parse().ok()?;
            Some((v.clamp(0.0, 100.0) * 2.55).round() as u8)
        } else {
            let v: f32 = p.parse().ok()?;
            Some(v.clamp(0.0, 255.0).round() as u8)
        }
    };
    let r = channel(parts[0])?;
    let g = channel(parts[1])?;
    let b = channel(parts[2])?;
    let a = if parts.len() == 4 {
        let p = parts[3];
        if let Some(pct) = p.strip_suffix('%') {
            let v: f32 = pct.parse().ok()?;
            (v.clamp(0.0, 100.0) * 2.55).round() as u8
        } else {
            let v: f32 = p.parse().ok()?;
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
    } else {
        (default_alpha * 255.0).round() as u8
    };
    Some(Color::rgba(r, g, b, a))
}

fn named_color(name: &str) -> Option<Color> {
    Some(match name {
        "transparent" => Color::TRANSPARENT,
        "black" => Color::rgb(0, 0, 0),
        "white" => Color::rgb(255, 255, 255),
        "red" => Color::rgb(255, 0, 0),
        "green" => Color::rgb(0, 128, 0),
        "blue" => Color::rgb(0, 0, 255),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "silver" => Color::rgb(192, 192, 192),
        "maroon" => Color::rgb(128, 0, 0),
        "olive" => Color::rgb(128, 128, 0),
        "lime" => Color::rgb(0, 255, 0),
        "aqua" | "cyan" => Color::rgb(0, 255, 255),
        "teal" => Color::rgb(0, 128, 128),
        "navy" => Color::rgb(0, 0, 128),
        "fuchsia" | "magenta" => Color::rgb(255, 0, 255),
        "purple" => Color::rgb(128, 0, 128),
        "yellow" => Color::rgb(255, 255, 0),
        "orange" => Color::rgb(255, 165, 0),
        "pink" => Color::rgb(255, 192, 203),
        "brown" => Color::rgb(165, 42, 42),
        "darkgray" | "darkgrey" => Color::rgb(169, 169, 169),
        "lightgray" | "lightgrey" => Color::rgb(211, 211, 211),
        "whitesmoke" => Color::rgb(245, 245, 245),
        "gold" => Color::rgb(255, 215, 0),
        "crimson" => Color::rgb(220, 20, 60),
        "tomato" => Color::rgb(255, 99, 71),
        "rebeccapurple" => Color::rgb(102, 51, 153),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        assert_eq!(Length::parse("16px"), Some(Length::Px(16.0)));
        assert_eq!(Length::parse("1.5em"), Some(Length::Em(1.5)));
        assert_eq!(Length::parse("50%"), Some(Length::Percent(50.0)));
        assert_eq!(Length::parse("0"), Some(Length::Px(0.0)));
        assert_eq!(Length::parse("12"), None);
        assert_eq!(Length::parse("-4px"), Some(Length::Px(-4.0)));
        assert_eq!(Length::parse("2rem"), Some(Length::Rem(2.0)));
        assert_eq!(Length::parse("12pt"), Some(Length::Px(16.0)));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#7DA7FF"), Some(Color::rgb(125, 167, 255)));
        assert_eq!(parse_color("rgb(5, 5, 5)"), Some(Color::rgb(5, 5, 5)));
        assert_eq!(
            parse_color("rgba(0,0,0,0.5)"),
            Some(Color::rgba(0, 0, 0, 128))
        );
        assert_eq!(parse_color("rgb(100% 0% 0%)"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(parse_color("white"), Some(Color::WHITE));
        assert_eq!(parse_color("transparent"), Some(Color::TRANSPARENT));
        assert_eq!(parse_color("notacolor"), None);
    }
}
