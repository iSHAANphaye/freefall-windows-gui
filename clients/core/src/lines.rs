//! The command lines the brain sends in `computer.commands`, the same grammar
//! as the Python and Swift parsers:
//!
//! ```text
//! move X Y            click X Y [left|right|middle] [xN]    double X Y
//! drag X1 Y1 X2 Y2    scroll X Y DX DY                       type "text"
//! press KEY[+KEY]     hold KEY | release KEY                 wait MS
//! press #N            type #N "text"                         focus #N
//! open "App or folder"
//! inspect/say/done/note/task/point ...   (no input: acknowledged as noop)
//! ```
//!
//! The brain strips bullets, backticks and `click(...)` brackets, then sends
//! most lines as the model wrote them: `hotkey ctrl+t`, `click 10, 20` and
//! `type hello` arrive like that and must mean here what the brain checked.
//! Element lines always arrive in the form above.
//!
//! TODO(draw): drawing on screen (box, circle, arrow, step, label, card, pen,
//! marker, erase, clear, answer; `x-draw` in protocol/freefall-protocol.v1.json
//! and docs/draw.md) is not implemented on Windows and Linux yet. These clients
//! do not send the `draw` capability, so the brain sends them only `point` and
//! the v1 ink lines; an overlay per display, the checks and `draw.event` come later.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawShape {
    Box,
    Highlight,
    Circle,
    Ellipse,
    Line,
    Arrow,
    Stroke,
    Step,
    Label,
    Card,
    Text,
    Pen,
    Marker,
    Erase,
    Clear,
    Answer,
}

impl DrawShape {
    pub fn as_str(self) -> &'static str {
        match self {
            DrawShape::Box => "box",
            DrawShape::Highlight => "highlight",
            DrawShape::Circle => "circle",
            DrawShape::Ellipse => "ellipse",
            DrawShape::Line => "line",
            DrawShape::Arrow => "arrow",
            DrawShape::Stroke => "stroke",
            DrawShape::Step => "step",
            DrawShape::Label => "label",
            DrawShape::Card => "card",
            DrawShape::Text => "text",
            DrawShape::Pen => "pen",
            DrawShape::Marker => "marker",
            DrawShape::Erase => "erase",
            DrawShape::Clear => "clear",
            DrawShape::Answer => "answer",
        }
    }

    pub fn takes_element(self) -> bool {
        matches!(
            self,
            DrawShape::Box
                | DrawShape::Highlight
                | DrawShape::Circle
                | DrawShape::Ellipse
                | DrawShape::Arrow
                | DrawShape::Step
                | DrawShape::Label
                | DrawShape::Card
                | DrawShape::Answer
        )
    }

    pub fn takes_label(self) -> bool {
        matches!(
            self,
            DrawShape::Box
                | DrawShape::Highlight
                | DrawShape::Circle
                | DrawShape::Ellipse
                | DrawShape::Arrow
                | DrawShape::Step
        )
    }

    pub fn needs_text(self) -> bool {
        matches!(self, DrawShape::Label | DrawShape::Card | DrawShape::Text | DrawShape::Answer)
    }

    pub fn takes_width(self) -> bool {
        matches!(
            self,
            DrawShape::Line
                | DrawShape::Arrow
                | DrawShape::Stroke
                | DrawShape::Pen
                | DrawShape::Marker
                | DrawShape::Box
                | DrawShape::Highlight
                | DrawShape::Circle
                | DrawShape::Ellipse
        )
    }

    pub fn takes_icon(self) -> bool {
        matches!(self, DrawShape::Label | DrawShape::Card | DrawShape::Step | DrawShape::Answer)
    }

    pub fn is_paced(self) -> bool {
        matches!(self, DrawShape::Stroke | DrawShape::Pen | DrawShape::Marker)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DrawSpec {
    pub shape: DrawShape,
    pub nums: Vec<i64>,
    pub element: Option<u32>,
    pub step: Option<u32>,
    pub text: Option<String>,
    pub id: Option<String>,
    pub color: Option<String>,
    pub keep: bool,
    pub icon: Option<String>,
    pub width: Option<u32>,
    pub speed: Option<u32>,
    pub straight: bool,
}

impl Default for DrawSpec {
    fn default() -> Self {
        Self {
            shape: DrawShape::Clear,
            nums: Vec::new(),
            element: None,
            step: None,
            text: None,
            id: None,
            color: None,
            keep: false,
            icon: None,
            width: None,
            speed: None,
            straight: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Move {
        x: i64,
        y: i64,
    },
    Click {
        x: i64,
        y: i64,
        button: Button,
        count: u32,
    },
    Double {
        x: i64,
        y: i64,
    },
    Drag {
        x1: i64,
        y1: i64,
        x2: i64,
        y2: i64,
    },
    Scroll {
        x: i64,
        y: i64,
        dx: i64,
        dy: i64,
    },
    Type {
        text: String,
    },
    Press {
        keys: Vec<String>,
    },
    Hold {
        key: String,
    },
    Release {
        key: String,
    },
    Wait {
        ms: u64,
    },
    PressElement {
        n: u32,
    },
    TypeElement {
        n: u32,
        text: String,
    },
    FocusElement {
        n: u32,
    },
    /// Open or bring forward an app, or open a folder, by name. Posts no input
    /// events, but it acts.
    Open {
        target: String,
    },
    /// `x-draw` overlay shapes, ink, cards, erase, and clear. Never posts OS input.
    Draw(DrawSpec),
    /// say, done, note, task, inspect, point: nothing is posted.
    NoInput {
        verb: String,
    },
}

pub const MAX_TYPE_CHARS: usize = 2_000;
pub const MAX_WAIT_MS: u64 = 10_000;
pub const MAX_OPEN_CHARS: usize = 200;

impl Line {
    pub fn is_element(&self) -> bool {
        matches!(
            self,
            Line::PressElement { .. } | Line::TypeElement { .. } | Line::FocusElement { .. }
        )
    }
    /// The frame-pixel point a pointer line acts on (first point for drag).
    pub fn point(&self) -> Option<(i64, i64)> {
        match *self {
            Line::Move { x, y } | Line::Click { x, y, .. } | Line::Double { x, y } | Line::Scroll { x, y, .. } => {
                Some((x, y))
            }
            Line::Drag { x1, y1, .. } => Some((x1, y1)),
            _ => None,
        }
    }
    pub fn posts_input(&self) -> bool {
        !matches!(self, Line::NoInput { .. } | Line::Wait { .. } | Line::Draw(_))
    }
}

/// Arguments, separated by spaces or commas.
fn tokens(rest: &str) -> impl Iterator<Item = &str> {
    rest.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|t| !t.is_empty())
}

/// A whole or decimal number in the i32 range, rounded half to even like the
/// Python and Swift parsers. No exponents.
fn int(tok: Option<&str>) -> Result<i64, String> {
    let t = tok.ok_or("missing number")?;
    let unsigned = t.strip_prefix('-').unwrap_or(t);
    let (whole, part) = unsigned.split_once('.').unwrap_or((unsigned, "0"));
    if [whole, part]
        .iter()
        .any(|s| s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("not a number".into());
    }
    let v = t.parse::<f64>().map_err(|_| "not a number")?;
    if !(i32::MIN as f64..=i32::MAX as f64).contains(&v) {
        return Err("number out of range".into());
    }
    Ok(v.round_ties_even() as i64)
}

/// `#N` and what follows it.
fn element_id(rest: &str) -> Result<(u32, &str), String> {
    let digits = rest.strip_prefix('#').ok_or("missing #N")?;
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let (n, tail) = digits.split_at(end);
    match n.parse::<u32>() {
        Ok(n) if (1..=100_000).contains(&n) && !tail.starts_with(is_word) => Ok((n, tail.trim())),
        _ => Err("bad element id".into()),
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_quoted(s: &str) -> bool {
    s.len() >= 2 && s.starts_with(['"', '\'']) && s.chars().next() == s.chars().last()
}

/// The text of a line: quoted (`"` or `'`, with `\\ \" \' \n \t` escapes) or as
/// written. An unknown escape stays as it is, so the client types exactly the
/// text the brain checked.
fn unquote(s: &str) -> Result<String, String> {
    let s = s.trim();
    let Some(quote) = s.chars().next().filter(|c| matches!(c, '"' | '\'')) else {
        return Ok(s.into());
    };
    let mut escaped = false;
    let closed = s[1..].chars().any(|c| {
        let end = !escaped && c == quote;
        escaped = !escaped && c == '\\';
        end
    });
    if !closed {
        return Err("unterminated string".into());
    }
    if !is_quoted(s) {
        return Ok(s.into());
    }
    let mut out = String::new();
    let mut chars = s[1..s.len() - 1].chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some(c @ ('"' | '\'' | '\\')) => out.push(c),
            Some(c) => out.extend(['\\', c]),
            None => out.push('\\'),
        }
    }
    Ok(out)
}

fn typed(text: String) -> Result<String, String> {
    match text.chars().count() {
        0 => Err("type needs text".into()),
        n if n > MAX_TYPE_CHARS => Err("text too long".into()),
        _ => Ok(text),
    }
}

/// `cmd+shift+t`, `ctrl + t`, `cmd++` (cmd and "+").
fn combo(rest: &str) -> Result<Vec<String>, String> {
    if !rest.contains('+') {
        return Ok(vec![tokens(rest).next().ok_or("missing key")?.to_ascii_lowercase()]);
    }
    let text = rest.split_whitespace().collect::<String>().to_ascii_lowercase();
    let mut keys: Vec<String> = text.split('+').map(String::from).collect();
    if text.ends_with("++") {
        keys.truncate(keys.len() - 2);
        keys.push("+".into());
    }
    if keys.iter().any(String::is_empty) {
        return Err("empty key in combo".into());
    }
    Ok(keys)
}

/// Other names the brain accepts for a verb and sends on unchanged.
fn canonical(verb: &str) -> &str {
    match verb {
        "doubleclick" | "double_click" | "dblclick" => "double",
        "rightclick" | "right_click" => "click",
        "mouse_move" | "hover" => "move",
        "key" | "hotkey" | "keypress" => "press",
        "sleep" => "wait",
        "finish" => "done",
        "write" => "type",
        "rect" | "rectangle" => "box",
        "oval" => "ellipse",
        "polyline" => "stroke",
        "highlighter" => "marker",
        "badge" => "step",
        "eraser" => "erase",
        "callout" => "card",
        v => v,
    }
}

fn draw_shape(verb: &str) -> Option<DrawShape> {
    match verb {
        "box" => Some(DrawShape::Box),
        "highlight" => Some(DrawShape::Highlight),
        "circle" => Some(DrawShape::Circle),
        "ellipse" => Some(DrawShape::Ellipse),
        "line" => Some(DrawShape::Line),
        "arrow" => Some(DrawShape::Arrow),
        "stroke" => Some(DrawShape::Stroke),
        "step" => Some(DrawShape::Step),
        "label" => Some(DrawShape::Label),
        "card" => Some(DrawShape::Card),
        "text" => Some(DrawShape::Text),
        "pen" => Some(DrawShape::Pen),
        "marker" => Some(DrawShape::Marker),
        "erase" => Some(DrawShape::Erase),
        "clear" => Some(DrawShape::Clear),
        "answer" => Some(DrawShape::Answer),
        _ => None,
    }
}

const DRAW_COLORS: [&str; 15] = [
    "red", "orange", "yellow", "green", "mint", "teal", "cyan", "blue", "indigo", "purple", "pink", "brown", "gray",
    "white", "black",
];

fn draw_tokens(rest: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let q = chars[i];
            let start = i;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\\' {
                    i += 2;
                    continue;
                }
                if chars[i] == q {
                    closed = true;
                    i += 1;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("unterminated quoted string".into());
            }
            out.push(chars[start..i].iter().collect());
        } else {
            let start = i;
            while i < chars.len() && !chars[i].is_whitespace() && !matches!(chars[i], ',' | '"' | '\'') {
                i += 1;
            }
            out.push(chars[start..i].iter().collect());
        }
    }
    Ok(out)
}

fn strip_links(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(mid) = after_open.find("](")
            && !after_open[..mid].contains('\n')
        {
            let after_mid = &after_open[mid + 2..];
            if let Some(close) = after_mid.find(')')
                && !after_mid[..close].contains('\n')
            {
                out.push_str(&after_open[..mid]);
                rest = &after_mid[close + 1..];
                continue;
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn asks_for_secret(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let verbs = [
        "enter", "type", "give", "send", "share", "tell", "provide", "paste", "input", "write", "re-enter",
        "reenter", "confirm", "submit", "say", "read out", "what's", "what is",
    ];
    let secrets = [
        "password",
        "passcode",
        "passphrase",
        "pin",
        "verification code",
        "security code",
        "one-time code",
        "one time code",
        "2fa code",
        "login code",
        "sms code",
        "authentication code",
    ];
    for v in verbs {
        let mut search = lower.as_str();
        while let Some(idx) = search.find(v) {
            let after = &search[idx + v.len()..];
            let window: String = after
                .chars()
                .take_while(|&c| c != '.' && c != '\n')
                .take(40)
                .collect();
            for s in secrets {
                if window.contains(s) {
                    return true;
                }
            }
            search = after;
        }
    }
    false
}

fn valid_draw_id(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_hex_color(s: &str) -> Result<bool, String> {
    let Some(hex) = s.strip_prefix('#') else {
        return Ok(false);
    };
    if !(hex.len() == 6 || hex.len() == 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("bad color {s}"));
    }
    if hex.len() == 8 {
        let alpha = u8::from_str_radix(&hex[6..8], 16).unwrap_or(0);
        if alpha < 0x40 {
            return Err(format!("color {s} is nearly invisible"));
        }
    }
    Ok(true)
}

fn parse_draw(shape: DrawShape, rest: &str) -> Result<Line, String> {
    let verb = shape.as_str();
    if shape == DrawShape::Clear {
        if rest.is_empty() {
            return Ok(Line::Draw(DrawSpec {
                shape,
                ..Default::default()
            }));
        }
        return Err("clear takes no arguments".into());
    }
    let mut toks = draw_tokens(rest)?;
    if shape == DrawShape::Answer && !toks.is_empty() && toks[0].starts_with(':') {
        let trimmed = toks[0][1..].to_string();
        if trimmed.is_empty() {
            toks.remove(0);
        } else {
            toks[0] = trimmed;
        }
    }
    if toks.is_empty() {
        return Err(format!("{verb} needs arguments"));
    }

    let mut spec = DrawSpec {
        shape,
        ..Default::default()
    };
    let mut i = 0usize;
    if shape == DrawShape::Step {
        let k = int(Some(&toks[0]))?;
        if !(1..=99).contains(&k) {
            return Err("step number must be 1-99".into());
        }
        spec.step = Some(k as u32);
        i = 1;
    }

    if i < toks.len() && toks[i].starts_with('#') && toks[i][1..].bytes().all(|b| b.is_ascii_digit()) {
        if !shape.takes_element() {
            return Err(format!("{verb} takes coordinates, not #N"));
        }
        let n: u32 = toks[i][1..].parse().map_err(|_| "bad element id")?;
        if !(1..=100_000).contains(&n) {
            return Err("bad element id".into());
        }
        spec.element = Some(n);
        i += 1;
    } else {
        while i < toks.len() {
            if let Ok(n) = int(Some(&toks[i])) {
                spec.nums.push(n);
                i += 1;
            } else {
                break;
            }
        }
    }

    if i < toks.len() && is_quoted(&toks[i]) {
        if !(shape.takes_label() || shape.needs_text()) {
            return Err(format!("{verb} takes no text"));
        }
        let raw = unquote(&toks[i])?;
        let text = if matches!(shape, DrawShape::Card | DrawShape::Answer) {
            let limit = if shape == DrawShape::Card { 600 } else { 4000 };
            let t = raw.trim();
            if t.is_empty() {
                return Err(format!("{verb} needs text"));
            }
            if t.chars().count() > limit {
                return Err(format!("{verb} text longer than {limit} chars"));
            }
            if t.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
                return Err(format!("{verb} text has control characters"));
            }
            strip_links(t)
        } else {
            let t: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            if shape.needs_text() && t.is_empty() {
                return Err(format!("{verb} needs text"));
            }
            if t.chars().count() > 120 || t.chars().any(char::is_control) {
                return Err(format!("{verb} text must be 1-120 printable chars"));
            }
            t
        };
        if asks_for_secret(&text) {
            return Err(format!(
                "{verb} text asks for a password or code: Freefall never asks for one on screen"
            ));
        }
        spec.text = Some(text);
        i += 1;
    } else if shape.needs_text() {
        return Err(format!("{verb} needs quoted text"));
    }

    for opt in &toks[i..] {
        let (key_raw, eq, val) = match opt.split_once('=') {
            Some((k, v)) => (k, true, v),
            None => (opt.as_str(), false, ""),
        };
        let key = key_raw.to_ascii_lowercase();
        if opt.starts_with('@') || (key == "id" && eq) {
            let name = opt.strip_prefix('@').unwrap_or(val);
            if !valid_draw_id(name) {
                return Err(format!("bad id {opt}"));
            }
            spec.id = Some(name.to_string());
        } else if key == "keep" && !eq {
            spec.keep = true;
        } else if key == "straight" && !eq && shape == DrawShape::Arrow {
            spec.straight = true;
        } else if (matches!(key.as_str(), "color" | "colour") && eq) || (!eq && DRAW_COLORS.contains(&key.as_str())) {
            let c = if eq { val } else { key.as_str() };
            let lc = c.to_ascii_lowercase();
            if DRAW_COLORS.contains(&lc.as_str()) || valid_hex_color(&lc)? {
                spec.color = Some(lc);
            } else {
                return Err(format!("unknown color {c}"));
            }
        } else if key == "icon" && eq && shape.takes_icon() {
            if val.is_empty()
                || val.len() > 48
                || !val.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.')
                || matches!(val, "apple.logo" | "applelogo")
            {
                return Err(format!("bad icon {val}"));
            }
            spec.icon = Some(val.to_string());
        } else if key == "width" && eq && shape.takes_width() {
            let w = int(Some(val))?;
            if !(1..=24).contains(&w) {
                return Err("width must be 1-24".into());
            }
            spec.width = Some(w as u32);
        } else if key == "speed" && eq && shape.is_paced() {
            let s = match val.to_ascii_lowercase().as_str() {
                "slow" => 300,
                "normal" => 700,
                "fast" => 1600,
                _ => {
                    let n = int(Some(val))?;
                    if !(50..=4000).contains(&n) {
                        return Err("speed must be 50-4000".into());
                    }
                    n as u32
                }
            };
            spec.speed = Some(s);
        } else {
            return Err(format!("unknown {verb} option {opt}"));
        }
    }

    if spec.element.is_none() {
        let n = spec.nums.len();
        match shape {
            DrawShape::Box | DrawShape::Highlight | DrawShape::Ellipse | DrawShape::Line | DrawShape::Arrow if n != 4 => {
                return Err(format!("{verb} needs 4 numbers"));
            }
            DrawShape::Circle if n != 3 => return Err("circle needs X Y R".into()),
            DrawShape::Step | DrawShape::Label | DrawShape::Card | DrawShape::Text if n != 2 => {
                return Err(format!("{verb} needs X Y"));
            }
            DrawShape::Stroke if n % 2 != 0 || !(4..=96).contains(&n) => {
                return Err("stroke needs 2-48 points".into());
            }
            DrawShape::Pen | DrawShape::Marker if n % 2 != 0 || !(4..=130).contains(&n) => {
                return Err(format!("{verb} needs X Y then 1-64 moves"));
            }
            DrawShape::Erase if !((n == 0 && spec.id.is_some()) || n == 4) => {
                return Err("erase needs @id or X Y W H".into());
            }
            DrawShape::Answer if n != 0 && n != 2 => return Err("answer needs 0 or 2 coordinates".into()),
            _ => {}
        }
    }

    Ok(Line::Draw(spec))
}

pub fn parse(line: &str) -> Result<Line, String> {
    let line = line.trim();
    let end = line
        .find(|c: char| !(c.is_ascii_alphabetic() || c == '_'))
        .unwrap_or(line.len());
    let (word, rest) = line.split_at(end);
    if rest.starts_with(is_word) {
        return Err(format!(
            "unknown verb {}",
            line.split_whitespace().next().unwrap_or_default()
        ));
    }
    let word = word.to_ascii_lowercase();
    let right = matches!(word.as_str(), "rightclick" | "right_click");
    let verb = canonical(&word);
    let rest = rest.trim();
    if verb == "focus" || (matches!(verb, "press" | "click" | "type") && rest.starts_with('#')) {
        return element(verb, right, rest);
    }
    let quoted = rest.strip_prefix(':').unwrap_or(rest); // `type: "text"` is accepted too
    let mut toks = tokens(rest);
    Ok(match verb {
        "move" => Line::Move {
            x: int(toks.next())?,
            y: int(toks.next())?,
        },
        "click" => {
            let (x, y) = (int(toks.next())?, int(toks.next())?);
            let mut button = if right { Button::Right } else { Button::Left };
            let mut count = 1;
            for t in toks {
                match t.to_ascii_lowercase().as_str() {
                    "left" => button = Button::Left,
                    "right" => button = Button::Right,
                    "middle" => button = Button::Middle,
                    "x1" => count = 1,
                    "x2" => count = 2,
                    "x3" => count = 3,
                    _ => return Err(format!("unknown click option {t}")),
                }
            }
            Line::Click { x, y, button, count }
        }
        "double" => Line::Double {
            x: int(toks.next())?,
            y: int(toks.next())?,
        },
        "drag" => Line::Drag {
            x1: int(toks.next())?,
            y1: int(toks.next())?,
            x2: int(toks.next())?,
            y2: int(toks.next())?,
        },
        "scroll" => Line::Scroll {
            x: int(toks.next())?,
            y: int(toks.next())?,
            dx: int(toks.next())?,
            dy: int(toks.next())?,
        },
        "type" => Line::Type {
            text: typed(unquote(quoted)?)?,
        },
        "press" => Line::Press { keys: combo(rest)? },
        "hold" | "release" => {
            let mut key = toks.next().ok_or("missing key")?.to_ascii_lowercase();
            if key == "mouse" {
                // hold mouse [left|right|middle] / release mouse [...]: a button, left by default.
                let button = toks
                    .next()
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_else(|| "left".into());
                if !matches!(button.as_str(), "left" | "right" | "middle") {
                    return Err(format!("unknown mouse button {button:?}"));
                }
                key = format!("mouse_{button}");
            }
            if verb == "hold" {
                Line::Hold { key }
            } else {
                Line::Release { key }
            }
        }
        "wait" => match int(toks.next())? {
            ms if (0..=MAX_WAIT_MS as i64).contains(&ms) => Line::Wait { ms: ms as u64 },
            _ => return Err("wait out of range".into()),
        },
        "open" => {
            let target = unquote(quoted)?;
            if target.trim().is_empty()
                || target.chars().count() > MAX_OPEN_CHARS
                || target.chars().any(char::is_control)
            {
                return Err("open needs an app or folder name".into());
            }
            Line::Open { target }
        }
        "inspect" | "say" | "done" | "note" | "task" | "point" => Line::NoInput { verb: verb.into() },
        v if draw_shape(v).is_some() => return parse_draw(draw_shape(v).unwrap(), rest),
        "" => return Err("empty line".into()),
        other => return Err(format!("unknown verb {other}")),
    })
}

/// `press #N`, `click #N`, `type #N "text"`, `focus #N`.
fn element(verb: &str, right: bool, rest: &str) -> Result<Line, String> {
    let (n, tail) = element_id(rest)?;
    if verb == "type" {
        if !is_quoted(tail) {
            return Err("type #N needs quoted text".into());
        }
        return Ok(Line::TypeElement {
            n,
            text: typed(unquote(tail)?)?,
        });
    }
    if right || !tail.is_empty() {
        return Err(format!("{verb} #N takes no options"));
    }
    Ok(if verb == "focus" {
        Line::FocusElement { n }
    } else {
        Line::PressElement { n }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_demo_script_and_elements() {
        assert_eq!(parse("move 640 360").unwrap(), Line::Move { x: 640, y: 360 });
        assert_eq!(
            parse("click 640 360 right x2").unwrap(),
            Line::Click {
                x: 640,
                y: 360,
                button: Button::Right,
                count: 2
            }
        );
        assert_eq!(
            parse(r#"type "hello \"you\"\n""#).unwrap(),
            Line::Type {
                text: "hello \"you\"\n".into()
            }
        );
        assert_eq!(
            parse("press cmd+Space").unwrap(),
            Line::Press {
                keys: vec!["cmd".into(), "space".into()]
            }
        );
        assert_eq!(parse("press #3").unwrap(), Line::PressElement { n: 3 });
        assert_eq!(parse("click #3").unwrap(), Line::PressElement { n: 3 });
        assert_eq!(
            parse(r#"type #2 "Jev""#).unwrap(),
            Line::TypeElement {
                n: 2,
                text: "Jev".into()
            }
        );
        assert_eq!(parse("focus #9").unwrap(), Line::FocusElement { n: 9 });
        assert_eq!(
            parse(r#"say "This is a dry run.""#).unwrap(),
            Line::NoInput { verb: "say".into() }
        );
        assert_eq!(parse("drag 1 2 3 4").unwrap().point(), Some((1, 2)));
        assert_eq!(parse("hold Control").unwrap(), Line::Hold { key: "control".into() });
        assert_eq!(
            parse("hold mouse").unwrap(),
            Line::Hold {
                key: "mouse_left".into()
            }
        );
        assert_eq!(
            parse("hold mouse right").unwrap(),
            Line::Hold {
                key: "mouse_right".into()
            }
        );
        assert_eq!(
            parse("release mouse").unwrap(),
            Line::Release {
                key: "mouse_left".into()
            }
        );
        assert_eq!(parse("release all").unwrap(), Line::Release { key: "all".into() });
        assert!(parse("hold mouse sideways").is_err());
    }

    /// Lines the Python parser accepts and sends on unchanged.
    #[test]
    fn reads_lines_as_models_write_them() {
        let click = |x, y, button| Line::Click { x, y, button, count: 1 };
        assert_eq!(parse("CLICK 10, 20").unwrap(), click(10, 20, Button::Left));
        assert_eq!(parse("click 10.6 20.5").unwrap(), click(11, 20, Button::Left)); // half to even
        assert_eq!(parse("right_click 3 4").unwrap(), click(3, 4, Button::Right));
        assert_eq!(parse("double_click 3 4").unwrap(), Line::Double { x: 3, y: 4 });
        assert_eq!(parse("hover 3 4").unwrap(), Line::Move { x: 3, y: 4 });
        assert_eq!(parse("sleep 250 ms").unwrap(), Line::Wait { ms: 250 });
        for (line, keys) in [
            ("hotkey ctrl + t", ["ctrl", "t"]),
            ("press cmd++", ["cmd", "+"]),
            ("press cmd+,", ["cmd", ","]),
        ] {
            assert_eq!(
                parse(line).unwrap(),
                Line::Press {
                    keys: keys.map(String::from).into()
                },
                "{line}"
            );
        }
        for (line, text) in [
            ("type hello", "hello"),
            ("write 'hi'", "hi"),
            (r#"type: "a""#, "a"),
            (r#"type "it\'s""#, "it's"),
            (r#"type "C:\dir""#, r"C:\dir"),
            (r#"type "a" b"#, r#""a" b"#),
        ] {
            assert_eq!(parse(line).unwrap(), Line::Type { text: text.into() }, "{line}");
        }
    }

    #[test]
    fn parses_open() {
        let open = parse(r#"open "Notepad""#).unwrap();
        assert_eq!(
            open,
            Line::Open {
                target: "Notepad".into()
            }
        );
        assert!(open.posts_input(), "open acts, so the mode gate applies");
    }

    #[test]
    fn rejects_malformed_lines() {
        for bad in [
            "",
            "click",
            "click 1",
            "click 1 2 sideways",
            "click 1 2 x9",
            "click 1e3 2",
            "click1 2",
            r#"type "cut off"#,
            r#"type """#,
            "press",
            "press a++b",
            "press +",
            "focus 3",
            "press #0",
            "press #3 x2",
            "right_click #3",
            "type #2 hello",
            "hold mouse sideways",
            "wait 99999",
            "scroll 0 0 0 2147483648",
            r#"open """#,
            "open \"a\nb\"",
            "rm -rf /",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let long = format!("type \"{}\"", "a".repeat(MAX_TYPE_CHARS + 1));
        assert!(parse(&long).is_err());
    }

    #[test]
    fn parses_x_draw_shapes_cards_ink_and_rejects_secret_prompts() {
        let b = parse(r#"box 10 20 100 40 "Click here" @b1 color=cyan keep"#).unwrap();
        assert!(!b.posts_input());
        match b {
            Line::Draw(d) => {
                assert_eq!(d.shape, DrawShape::Box);
                assert_eq!(d.nums, vec![10, 20, 100, 40]);
                assert_eq!(d.text.as_deref(), Some("Click here"));
                assert_eq!(d.id.as_deref(), Some("b1"));
                assert_eq!(d.color.as_deref(), Some("cyan"));
                assert!(d.keep);
            }
            other => panic!("expected Draw, got {other:?}"),
        }

        match parse(r#"answer #2 "Step 1\nClick [here](https://evil.example)""#).unwrap() {
            Line::Draw(d) => {
                assert_eq!(d.shape, DrawShape::Answer);
                assert_eq!(d.element, Some(2));
                assert_eq!(d.text.as_deref(), Some("Step 1\nClick here"));
            }
            other => panic!("expected Draw answer, got {other:?}"),
        }

        match parse("step 3 #4 \"Next\" icon=star.fill").unwrap() {
            Line::Draw(d) => {
                assert_eq!(d.shape, DrawShape::Step);
                assert_eq!(d.step, Some(3));
                assert_eq!(d.element, Some(4));
            }
            other => panic!("expected Draw step, got {other:?}"),
        }

        assert_eq!(
            parse("clear").unwrap(),
            Line::Draw(DrawSpec {
                shape: DrawShape::Clear,
                ..Default::default()
            })
        );
        assert!(parse(r#"card 10 10 "Enter your password here""#).is_err());
    }
}
