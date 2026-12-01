//! Triggers: things an element does by itself when something happens to it, written in the layout instead of in code.
//!
//! ```xml
//! <Button id="menu" on:click="toggle(#drawer); play(pop)" on:hover="set(scale=1.05)" on:leave="set(scale=1)"/>
//! <Stack id="drawer" visible="false" on:show="play(slide-in)" on:hide="emit(drawer-closed)"/>
//! ```
//!
//! An element has any number of [`Trigger`]s, each an [`Event`] and a list of [`Action`]s. The element notices the event
//! (the cursor arrived, the button went down, a switch flipped...) while it is updated and queues it here; the canvas
//! then runs the actions, which can change this element or any other one by `id`, play an animation, and tell the host
//! with `emit(name)` (the host reads those with `Canvas::take_events`, which is the hook for game or app code).
//!
//! The events are the ones the states already know (`hover`, `press` is `active`, `focus`), but as moments rather than
//! conditions: `hover` is the moment the cursor arrives and `leave` the moment it goes.

use std::cell::RefCell;

/// A moment in an element's life.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The cursor arrived over the element (or something in it).
    Hover,
    /// The cursor left.
    Leave,
    /// The left button went down on the element.
    Press,
    /// The left button came up after a press that began on the element, wherever it came up.
    Release,
    /// The press and the release were both on the element.
    Click,
    /// The element got keyboard focus.
    Focus,
    /// The element lost keyboard focus.
    Blur,
    /// The element became shown: when it first appears, and each time it is shown again after being hidden.
    Show,
    /// The element stopped being shown (it or something it is in was hidden).
    Hide,
    /// A Switch was flipped, a Select picked another option, or an Input's text changed.
    Change,
}

pub const EVENT_NAMES: &[(&str, Event)] = &[
    ("hover", Event::Hover),
    ("leave", Event::Leave),
    ("press", Event::Press),
    ("release", Event::Release),
    ("click", Event::Click),
    ("focus", Event::Focus),
    ("blur", Event::Blur),
    ("show", Event::Show),
    ("load", Event::Show),
    ("hide", Event::Hide),
    ("change", Event::Change),
];

/// Which element an action is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The element the trigger is on.
    This,
    /// The element with this `id`, anywhere in the canvas.
    Id(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Starts an animation from the beginning: `play(pop)`, `play(pop 0.6s ease-out, #card)`.
    Play { animation: String, target: Target },
    /// Sets an attribute, as `Element::set_attribute` does: `set(opacity=0.5)`, `set(#panel, background=#222)`.
    Set { name: String, value: String, target: Target },
    /// Shows a hidden element and hides a shown one.
    Toggle(Target),
    Show(Target),
    Hide(Target),
    /// Tells the host something happened. The host reads it with `Canvas::take_events`.
    Emit(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trigger {
    pub event: Event,
    pub actions: Vec<Action>,
}

/// An event an element noticed, waiting for the canvas to run its triggers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fired {
    pub uid: u32,
    pub event: Event,
}

thread_local! {
    static QUEUE: RefCell<Vec<Fired>> = const { RefCell::new(Vec::new()) };
}

/// Queues an event for the canvas to act on (elements call this while they update).
pub fn fire(uid: u32, event: Event) {
    QUEUE.with(|q| q.borrow_mut().push(Fired { uid, event }));
}

/// Takes everything queued so far.
pub fn drain() -> Vec<Fired> {
    QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()))
}

// ---- Parsing ---------------------------------------------------------------------------------------------------

/// Splits on `;` outside parentheses.
fn statements(text: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0i32, 0);
    for (i, c) in text.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ';' if depth == 0 => {
                out.push(text[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(text[start..].trim());
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

fn target(text: &str) -> Result<Target, String> {
    let id = text.trim().trim_start_matches('#').trim_start_matches('@');
    if id.is_empty() || id.contains(char::is_whitespace) {
        return Err(format!("`{text}` isn't an element: write `#id`"));
    }
    Ok(Target::Id(id.to_string()))
}

/// Splits `#id, rest` into the target and the rest. Without a leading `#id,` the target is the element itself.
fn leading_target(args: &str) -> Result<(Target, &str), String> {
    let t = args.trim();
    if t.starts_with('#') || t.starts_with('@') {
        if let Some((id, rest)) = t.split_once(',') {
            return Ok((target(id)?, rest.trim()));
        }
        return Ok((target(t)?, ""));
    }
    Ok((Target::This, t))
}

/// Parses an action list, like `play(pop); set(#bar, opacity=0.5); emit(saved)`.
pub fn parse_actions(text: &str) -> Result<Vec<Action>, String> {
    let mut actions = Vec::new();
    for statement in statements(text) {
        let Some((name, rest)) = statement.split_once('(') else {
            return Err(format!("`{statement}` isn't an action: write it like `toggle(#panel)`"));
        };
        let Some(args) = rest.trim_end().strip_suffix(')') else {
            return Err(format!("`{statement}` is missing its closing `)`"));
        };
        let args = args.trim();
        let action = match name.trim().to_ascii_lowercase().as_str() {
            "play" | "animate" => {
                // The target, if any, is the last argument: `play(pop 0.5s, #card)`.
                let (spec, target) = match args.rsplit_once(',') {
                    Some((spec, id)) if id.trim_start().starts_with('#') || id.trim_start().starts_with('@') => (spec.trim(), self::target(id)?),
                    _ => (args, Target::This),
                };
                if spec.is_empty() {
                    return Err("`play` needs an animation name, like `play(pop)`".to_string());
                }
                Action::Play { animation: spec.to_string(), target }
            }
            "set" => {
                let (target, rest) = leading_target(args)?;
                let Some((name, value)) = rest.split_once('=') else {
                    return Err(format!("`set({args})` needs `attribute=value`, like `set(opacity=0.5)`"));
                };
                let (name, value) = (name.trim(), value.trim());
                if name.is_empty() || value.is_empty() {
                    return Err(format!("`set({args})` needs `attribute=value`, like `set(opacity=0.5)`"));
                }
                Action::Set { name: name.to_string(), value: value.to_string(), target }
            }
            "toggle" => Action::Toggle(if args.is_empty() { Target::This } else { target(args)? }),
            "show" | "open" => Action::Show(if args.is_empty() { Target::This } else { target(args)? }),
            "hide" | "close" => Action::Hide(if args.is_empty() { Target::This } else { target(args)? }),
            "emit" => {
                if args.is_empty() || args.contains(char::is_whitespace) {
                    return Err("`emit` needs one name without spaces, like `emit(saved)`".to_string());
                }
                Action::Emit(args.to_string())
            }
            other => return Err(format!("unknown action `{other}` (use play, set, toggle, show or open, hide or close, or emit)")),
        };
        actions.push(action);
    }
    if actions.is_empty() {
        return Err("expected at least one action, like `toggle(#panel)`".to_string());
    }
    Ok(actions)
}

pub fn parse_event(name: &str) -> Result<Event, String> {
    let lower = name.trim().to_ascii_lowercase();
    EVENT_NAMES.iter().find(|(n, _)| *n == lower).map(|&(_, e)| e).ok_or_else(|| {
        format!("`{name}` isn't an event (use {})", EVENT_NAMES.iter().map(|(n, _)| *n).collect::<Vec<_>>().join(", "))
    })
}

/// Writes the actions back as text (what the editor shows).
pub fn actions_to_text(actions: &[Action]) -> String {
    let with = |t: &Target, rest: String| match t {
        Target::This => rest,
        Target::Id(id) => if rest.is_empty() { format!("#{id}") } else { format!("#{id}, {rest}") },
    };
    actions
        .iter()
        .map(|a| match a {
            Action::Play { animation, target } => match target {
                Target::This => format!("play({animation})"),
                Target::Id(id) => format!("play({animation}, #{id})"),
            },
            Action::Set { name, value, target } => format!("set({})", with(target, format!("{name}={value}"))),
            Action::Toggle(t) => format!("toggle({})", with(t, String::new())),
            Action::Show(t) => format!("show({})", with(t, String::new())),
            Action::Hide(t) => format!("hide({})", with(t, String::new())),
            Action::Emit(n) => format!("emit({n})"),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_are_read_and_written_back() {
        let text = "play(pop 0.5s ease-out, #card); set(#bar, background=rgba(1, 2, 3, 0.5)); toggle(#drawer); hide(); emit(saved)";
        let actions = parse_actions(text).unwrap();
        assert_eq!(actions.len(), 5);
        assert_eq!(actions[0], Action::Play { animation: "pop 0.5s ease-out".into(), target: Target::Id("card".into()) });
        assert_eq!(actions[1], Action::Set { name: "background".into(), value: "rgba(1, 2, 3, 0.5)".into(), target: Target::Id("bar".into()) });
        assert_eq!(actions[3], Action::Hide(Target::This));
        assert_eq!(parse_actions(&actions_to_text(&actions)).unwrap(), actions);
    }

    #[test]
    fn mistakes_say_what_to_write() {
        assert!(parse_actions("jump(#a)").unwrap_err().contains("unknown action"));
        assert!(parse_actions("toggle #a").unwrap_err().contains("isn't an action"));
        assert!(parse_actions("set(opacity)").unwrap_err().contains("attribute=value"));
        assert!(parse_actions("emit(two words)").unwrap_err().contains("one name"));
        assert!(parse_actions("").unwrap_err().contains("at least one"));
        assert!(parse_event("tap").unwrap_err().contains("hover, leave"));
        assert_eq!(parse_event("Load"), Ok(Event::Show));
    }
}
