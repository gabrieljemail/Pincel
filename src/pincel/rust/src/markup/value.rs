//! Turns the text of an attribute into a value. Every function says what it expected when it can't.

use crate::style::{Align, Color, Easing, TextShadow};

pub type Parsed<T> = Result<T, String>;

/// Lowercases and drops `-` and `_`, so `ease-in-out`, `easeInOut` and `EASE_IN_OUT` are the same word.
pub fn word(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '-' | '_')).flat_map(char::to_lowercase).collect()
}

/// Picks the entry of `choices` that `text` names, or lists them.
pub fn choice<T: Copy>(text: &str, choices: &[(&str, T)]) -> Parsed<T> {
    let wanted = word(text.trim());
    choices
        .iter()
        .find(|(name, _)| word(name) == wanted)
        .map(|&(_, value)| value)
        .ok_or_else(|| format!("`{}` isn't one of: {}", text.trim(), choices.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", ")))
}

pub fn boolean(text: &str) -> Parsed<bool> {
    choice(text, &[("true", true), ("false", false), ("yes", true), ("no", false), ("on", true), ("off", false)])
        .map_err(|_| format!("`{}` isn't true or false", text.trim()))
}

/// A number, with an optional `px` after it.
pub fn number(text: &str) -> Parsed<f32> {
    let t = text.trim();
    let digits = t.strip_suffix("px").unwrap_or(t).trim_end();
    let value: f32 = digits.parse().map_err(|_| format!("`{t}` isn't a number"))?;
    if value.is_finite() { Ok(value) } else { Err(format!("`{t}` isn't a finite number")) }
}

/// A whole number of pixels, from `min` to `max`.
pub fn int(text: &str, min: i64, max: i64) -> Parsed<i64> {
    let value = number(text)?;
    if value.fract() != 0.0 {
        return Err(format!("`{}` has to be a whole number of pixels", text.trim()));
    }
    let value = value as i64;
    if value < min || value > max {
        return Err(format!("`{}` has to be between {min} and {max}", text.trim()));
    }
    Ok(value)
}

pub fn px_u16(text: &str) -> Parsed<u16> {
    int(text, 0, i64::from(u16::MAX)).map(|v| v as u16)
}

/// A fraction: `0.5` or `50%`.
pub fn fraction(text: &str) -> Parsed<f32> {
    let t = text.trim();
    match t.strip_suffix('%') {
        Some(percent) => number(percent).map(|p| p / 100.0),
        None => number(t),
    }
}

/// A length of time in seconds: `0.3s`, `300ms`, or just `0.3`.
pub fn seconds(text: &str) -> Parsed<f32> {
    let t = text.trim();
    let value = if let Some(ms) = t.strip_suffix("ms") {
        number(ms).map(|v| v / 1000.0)
    } else {
        number(t.strip_suffix('s').unwrap_or(t))
    }
    .map_err(|_| format!("`{t}` isn't a time (like `0.3s` or `300ms`)"))?;
    if value < 0.0 { Err(format!("`{t}` can't be negative")) } else { Ok(value) }
}

pub fn easing(text: &str) -> Parsed<Easing> {
    let t = text.trim();
    let lower = t.to_ascii_lowercase();
    if let Some(args) = lower.strip_prefix("cubic-bezier(").and_then(|r| r.strip_suffix(')')) {
        let numbers: Result<Vec<f32>, _> = args.split(',').map(|n| number(n.trim())).collect();
        return match numbers.as_deref() {
            Ok([a, b, c, d]) if (0.0..=1.0).contains(a) && (0.0..=1.0).contains(c) => Ok(Easing::CubicBezier(*a, *b, *c, *d)),
            _ => Err(format!("`{t}` isn't a curve: `cubic-bezier(x1, y1, x2, y2)` takes four numbers, and x1 and x2 are between 0 and 1")),
        };
    }
    if let Some(args) = lower.strip_prefix("steps(").and_then(|r| r.strip_suffix(')')) {
        return match args.trim().parse::<u8>() {
            Ok(n) if n >= 1 => Ok(Easing::Steps(n)),
            _ => Err(format!("`{t}` isn't a step count: `steps(n)` takes a whole number from 1 to 255")),
        };
    }
    choice(
        text,
        &[
            ("linear", Easing::Linear),
            ("ease", Easing::Ease),
            ("ease-in", Easing::EaseIn),
            ("ease-out", Easing::EaseOut),
            ("ease-in-out", Easing::EaseInOut),
            ("ease-in-back", Easing::EaseInBack),
            ("ease-out-back", Easing::EaseOutBack),
            ("ease-in-out-back", Easing::EaseInOutBack),
            ("bounce", Easing::EaseOutBounce),
            ("elastic", Easing::EaseOutElastic),
            ("spring", Easing::Spring),
            ("step-end", Easing::Steps(1)),
        ],
    )
}

/// Where something goes on one axis. `x` and `y` accept the words for that axis as well as start, center and end.
pub fn align(text: &str, horizontal: Option<bool>) -> Parsed<Align> {
    let (low, high) = match horizontal {
        Some(true) => ("left", "right"),
        Some(false) => ("top", "bottom"),
        None => ("start", "end"),
    };
    choice(text, &[("start", Align::Start), (low, Align::Start), ("center", Align::Center), ("end", Align::End), (high, Align::End)])
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

const NAMED_COLORS: &[(&str, [u8; 3])] = &[
    ("black", [0, 0, 0]),
    ("white", [255, 255, 255]),
    ("red", [255, 0, 0]),
    ("green", [0, 128, 0]),
    ("lime", [0, 255, 0]),
    ("blue", [0, 0, 255]),
    ("yellow", [255, 255, 0]),
    ("cyan", [0, 255, 255]),
    ("magenta", [255, 0, 255]),
    ("orange", [255, 165, 0]),
    ("purple", [128, 0, 128]),
    ("pink", [255, 192, 203]),
    ("gray", [128, 128, 128]),
    ("grey", [128, 128, 128]),
    ("silver", [192, 192, 192]),
    ("brown", [165, 42, 42]),
    ("navy", [0, 0, 128]),
    ("teal", [0, 128, 128]),
];

/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`, `rgba(r, g, b, a)`, `transparent`, or a common color name.
/// The alpha in `rgba()` is 0 to 1 (or a percentage).
pub fn color(text: &str) -> Parsed<Color> {
    let t = text.trim();
    let expected = || format!("`{t}` isn't a color (use #rrggbb, #rrggbbaa, rgb(), rgba(), or a name like red)");
    if let Some(hex) = t.strip_prefix('#') {
        let digits: Option<Vec<u8>> = hex.bytes().map(hex_digit).collect();
        let digits = digits.ok_or_else(expected)?;
        // `#rgb` doubles each digit.
        let pair = |i: usize| digits[i] * 16 + digits[i + 1];
        let (r, g, b, a) = match digits.len() {
            3 | 4 => {
                let d = |i: usize| digits[i] * 17;
                (d(0), d(1), d(2), digits.get(3).map_or(255, |_| d(3)))
            }
            6 => (pair(0), pair(2), pair(4), 255),
            8 => (pair(0), pair(2), pair(4), pair(6)),
            _ => return Err(expected()),
        };
        return Ok(Color { r, g, b, a: f32::from(a) / 255.0 });
    }

    let lower = t.to_ascii_lowercase();
    if lower == "transparent" {
        return Ok(Color::TRANSPARENT);
    }
    if let Some(args) = lower.strip_prefix("rgba(").or_else(|| lower.strip_prefix("rgb(")).and_then(|r| r.strip_suffix(')')) {
        let parts: Vec<&str> = args.split(',').map(str::trim).collect();
        let with_alpha = lower.starts_with("rgba(");
        if parts.len() != if with_alpha { 4 } else { 3 } {
            return Err(expected());
        }
        let channel = |s: &str| number(s).map(|v| v.round().clamp(0.0, 255.0) as u8).map_err(|_| expected());
        let a = if with_alpha { fraction(parts[3]).map_err(|_| expected())?.clamp(0.0, 1.0) } else { 1.0 };
        return Ok(Color { r: channel(parts[0])?, g: channel(parts[1])?, b: channel(parts[2])?, a });
    }
    NAMED_COLORS
        .iter()
        .find(|(name, _)| *name == lower)
        .map(|&(_, [r, g, b])| Color { r, g, b, a: 1.0 })
        .ok_or_else(expected)
}

/// Splits on spaces, but not inside parentheses, so `rgba(0, 0, 0, 0.5)` stays whole.
pub fn tokens(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, None);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth <= 0 {
            if let Some(s) = start.take() {
                out.push(&text[s..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push(&text[s..]);
    }
    out
}

/// What `width` and `height` say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Extent {
    Auto,
    Px(u16),
    Percent(f32),
    Fill,
}

pub fn extent(text: &str) -> Parsed<Extent> {
    let t = text.trim();
    match word(t).as_str() {
        "auto" | "wrap" | "wrapcontent" => return Ok(Extent::Auto),
        "fill" | "matchparent" => return Ok(Extent::Fill),
        _ => {}
    }
    if let Some(percent) = t.strip_suffix('%') {
        let value = number(percent).map_err(|_| format!("`{t}` isn't a size (use a number of pixels, a percentage, auto or fill)"))?;
        if value < 0.0 {
            return Err(format!("`{t}` can't be negative"));
        }
        return Ok(Extent::Percent(value / 100.0));
    }
    px_u16(t).map(Extent::Px).map_err(|e| format!("{e} (a size is a number of pixels, a percentage, auto or fill)"))
}

/// One to four numbers for the four sides, in CSS's order (top, right, bottom, left), expanded to four.
pub fn sides<T: Copy>(values: &[T]) -> Parsed<[T; 4]> {
    match *values {
        [a] => Ok([a, a, a, a]),
        [v, h] => Ok([v, h, v, h]),
        [t, h, b] => Ok([t, h, b, h]),
        [t, r, b, l] => Ok([t, r, b, l]),
        _ => Err("expected one to four values (top right bottom left, as in CSS)".to_string()),
    }
}

/// A text shadow: `dx dy color`, or `dx dy` for black at half strength.
pub fn text_shadow(text: &str) -> Parsed<TextShadow> {
    let parts = tokens(text);
    if parts.len() < 2 || parts.len() > 3 {
        return Err(format!("`{}` isn't a text shadow (use `dx dy color`, like `1 1 #000000`)", text.trim()));
    }
    let color = match parts.get(2) {
        Some(c) => color(c)?,
        None => Color { r: 0, g: 0, b: 0, a: 0.5 },
    };
    Ok(TextShadow { color, offset_x: int(parts[0], -1000, 1000)? as i32, offset_y: int(parts[1], -1000, 1000)? as i32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color { r, g, b, a }
    }

    #[test]
    fn colors_come_in_every_common_spelling() {
        assert_eq!(color("#f7f7f7"), Ok(rgba(247, 247, 247, 1.0)));
        assert_eq!(color("#fff"), Ok(rgba(255, 255, 255, 1.0)));
        assert_eq!(color("#0f08"), Ok(rgba(0, 255, 0, 136.0 / 255.0)));
        assert_eq!(color("#00000080"), Ok(rgba(0, 0, 0, 128.0 / 255.0)));
        assert_eq!(color(" rgb(10, 20, 30) "), Ok(rgba(10, 20, 30, 1.0)));
        assert_eq!(color("rgba(255,0,0,0.5)"), Ok(rgba(255, 0, 0, 0.5)));
        assert_eq!(color("rgba(255,0,0,50%)"), Ok(rgba(255, 0, 0, 0.5)));
        assert_eq!(color("Transparent"), Ok(Color::TRANSPARENT));
        assert_eq!(color("RED"), Ok(rgba(255, 0, 0, 1.0)));
    }

    #[test]
    fn bad_colors_say_what_a_color_is() {
        for bad in ["", "#12", "#12345", "#ggg", "rgb(1,2)", "rgba(1,2,3)", "rgb(a,b,c)", "bluish"] {
            let message = color(bad).unwrap_err();
            assert!(message.contains("isn't a color"), "{bad}: {message}");
        }
    }

    #[test]
    fn numbers_times_and_fractions() {
        assert_eq!(number("12"), Ok(12.0));
        assert_eq!(number("-1.5px"), Ok(-1.5));
        assert!(number("abc").is_err() && number("NaN").is_err() && number("inf").is_err());
        assert_eq!(px_u16("8"), Ok(8));
        assert!(px_u16("-1").is_err() && px_u16("1.5").is_err() && px_u16("70000").is_err());
        assert_eq!(seconds("0.25s"), Ok(0.25));
        assert_eq!(seconds("250ms"), Ok(0.25));
        assert_eq!(seconds("2"), Ok(2.0));
        assert!(seconds("-1s").is_err() && seconds("soon").is_err());
        assert_eq!(fraction("50%"), Ok(0.5));
        assert_eq!(fraction("0.25"), Ok(0.25));
    }

    #[test]
    fn words_match_however_they_are_spelled() {
        assert_eq!(easing("ease-in-out"), Ok(Easing::EaseInOut));
        assert_eq!(easing("easeInOut"), Ok(Easing::EaseInOut));
        assert_eq!(easing("EASE_OUT"), Ok(Easing::EaseOut));
        assert!(easing("wobble").unwrap_err().contains("linear, ease, ease-in"));
        assert_eq!(boolean("TRUE"), Ok(true));
        assert_eq!(boolean("no"), Ok(false));
        assert!(boolean("maybe").is_err());
        assert_eq!(align("left", Some(true)), Ok(Align::Start));
        assert!(align("top", Some(true)).is_err(), "top isn't a place on the x axis");
        assert_eq!(align("bottom", Some(false)), Ok(Align::End));
    }

    #[test]
    fn sizes_are_pixels_percentages_auto_or_fill() {
        assert_eq!(extent("120"), Ok(Extent::Px(120)));
        assert_eq!(extent("120px"), Ok(Extent::Px(120)));
        assert_eq!(extent("50%"), Ok(Extent::Percent(0.5)));
        assert_eq!(extent("fill"), Ok(Extent::Fill));
        assert_eq!(extent("match_parent"), Ok(Extent::Fill));
        assert_eq!(extent("wrap-content"), Ok(Extent::Auto));
        assert_eq!(extent("auto"), Ok(Extent::Auto));
        assert!(extent("-5").is_err() && extent("-5%").is_err() && extent("big").is_err());
    }

    #[test]
    fn four_sides_expand_like_css() {
        assert_eq!(sides(&[1]), Ok([1, 1, 1, 1]));
        assert_eq!(sides(&[1, 2]), Ok([1, 2, 1, 2]));
        assert_eq!(sides(&[1, 2, 3]), Ok([1, 2, 3, 2]));
        assert_eq!(sides(&[1, 2, 3, 4]), Ok([1, 2, 3, 4]));
        assert!(sides::<i32>(&[]).is_err() && sides(&[1, 2, 3, 4, 5]).is_err());
    }

    #[test]
    fn tokens_keep_parentheses_together() {
        assert_eq!(tokens("0 4 12  rgba(0, 0, 0, 0.5)"), vec!["0", "4", "12", "rgba(0, 0, 0, 0.5)"]);
        assert_eq!(tokens("  a  "), vec!["a"]);
        assert!(tokens("").is_empty());
    }

    #[test]
    fn a_text_shadow_has_an_offset_and_a_color() {
        let shadow = text_shadow("2 3 #ff0000").unwrap();
        assert_eq!((shadow.offset_x, shadow.offset_y, shadow.color), (2, 3, rgba(255, 0, 0, 1.0)));
        assert_eq!(text_shadow("1 1").unwrap().color.a, 0.5);
        assert!(text_shadow("1").is_err() && text_shadow("1 1 nope").is_err());
    }
}
