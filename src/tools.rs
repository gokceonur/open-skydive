//! The actions the model can take, their JSON schemas, and parsing of tool
//! calls into typed [`Action`]s.

use crate::llm::{ToolCall, ToolSpec};
use crate::reflex::{ReflexAction, ReflexSpec};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AnnotateKind {
    #[default]
    Circle,
    Box,
    Arrow,
    Draw,
    Spotlight,
    Text,
}

/// One thing to put on the overlay.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MarkSpec {
    pub kind: AnnotateKind,
    /// Model-space coordinates: one line with x,y (,x2,y2) or the points of
    /// an arrow or a drawing. A drawing can have several lines.
    pub lines: Vec<Vec<(f64, f64)>>,
    /// Its lines go around a body: a picture for sure.
    pub body: bool,
    /// The lines are as they are meant (a path), not points to be joined
    /// by a smooth line: its straight parts stay straight.
    pub exact: bool,
    pub radius: Option<f64>,
    pub label: Option<String>,
    /// Text height in points. None: the size the user has set.
    pub size: Option<f64>,
    /// Thickness of the line in points.
    pub width: Option<f64>,
    /// `#RRGGBB` or a colour's name.
    pub color: Option<String>,
    pub fill: Option<String>,
    /// What stands behind a text: a colour, or "none".
    pub background: Option<String>,
}

/// How large the overlay writes from now on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TextSize {
    Points(f64),
    /// Times the size it has now.
    Times(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `at` is where the model aimed; without it the click goes by `target`'s name.
    Click { at: Option<(f64, f64)>, button: String, clicks: u32, target: Option<String> },
    /// Hover. Like a click, `target` names what to hover; the point is
    /// moved onto it when off, and it alone is enough.
    Move { at: Option<(f64, f64)>, target: Option<String> },
    Drag { x1: f64, y1: f64, x2: f64, y2: f64 },
    Scroll { x: f64, y: f64, dx: i32, dy: i32 },
    Type { text: String },
    Key { combo: String },
    Wait { seconds: f64 },
    OpenApp { name: String },
    /// `app`: the browser to open it in; None picks one (see the agent).
    OpenUrl { url: String, app: Option<String> },
    QuitApp { name: String },
    /// A new email with these fields filled in; `client` "mail" for Apple
    /// Mail, otherwise Gmail in the browser. Never sends.
    ComposeEmail { to: String, subject: String, body: String, client: Option<String> },
    /// Build a model from a Blender Python script and open it (see `blender`).
    BlenderScript { code: String, title: Option<String> },
    /// Write or draw on the overlay, one mark after the other.
    Annotate {
        marks: Vec<MarkSpec>,
        seconds: Option<f64>,
        /// The items of a drawing that could not be read, and why.
        left_out: Vec<String>,
    },
    /// Change what the overlay shows now: all of it, or the mark `id`.
    ChangeOverlay {
        id: Option<u64>,
        scale: Option<f64>,
        /// Model space: where its top left corner goes.
        to: Option<(f64, f64)>,
        color: Option<String>,
        text: Option<String>,
    },
    /// Take away all of it, or the mark `id`.
    ClearOverlay { id: Option<u64> },
    SetOverlayStyle { background: Option<String>, text: Option<String>, accent: Option<String>, size: Option<TextSize> },
    /// `at` (model space): written there on the screen. Without it the
    /// overlay finds a free place.
    Say { text: String, at: Option<(f64, f64)>, size: Option<f64> },
    Done { summary: String },
    AskUser { question: String },
    /// Save what the user asked to be remembered, for every later session.
    Remember { note: String },
    /// Hand a fast perception→action loop to local code (see `reflex`).
    Reflex(ReflexSpec),
}

/// An action plus the model's own judgement of whether it needs review.
#[derive(Debug, Clone)]
pub struct Planned {
    pub action: Action,
    pub sensitive: bool,
    pub reason: Option<String>,
}

impl Action {
    /// Short present-tense description for the bar and overlay.
    pub fn describe(&self) -> String {
        match self {
            Action::Click { button, clicks, target, .. } => {
                let verb = match (button.as_str(), clicks) {
                    ("right", _) => "Right-clicking",
                    (_, 2) => "Double-clicking",
                    (_, 3) => "Triple-clicking",
                    _ => "Clicking",
                };
                match target {
                    Some(t) => format!("{verb} \u{201c}{}\u{201d}", ellipsize(t, 40)),
                    None => verb.into(),
                }
            }
            Action::Move { .. } => "Moving".into(),
            Action::Drag { .. } => "Dragging".into(),
            Action::Scroll { dy, .. } => if *dy > 0 { "Scrolling up".into() } else { "Scrolling down".into() },
            Action::Type { text } => format!("Typing \u{201c}{}\u{201d}", ellipsize(text, 40)),
            Action::Key { combo } => format!("Pressing {combo}"),
            Action::Wait { seconds } => format!("Waiting {seconds:.1}s"),
            Action::OpenApp { name } => format!("Opening {name}"),
            Action::OpenUrl { url, .. } => format!("Opening {}", ellipsize(url, 48)),
            Action::QuitApp { name } => format!("Quitting {name}"),
            Action::ComposeEmail { to, .. } => format!("Writing an email to {to}"),
            Action::BlenderScript { title, .. } => match title {
                Some(t) => format!("Building \u{201c}{}\u{201d} in Blender", ellipsize(t, 40)),
                None => "Building in Blender".into(),
            },
            Action::Annotate { marks, .. } => match marks.as_slice() {
                [one] => match one.kind {
                    AnnotateKind::Circle => "Circling".into(),
                    AnnotateKind::Box => "Highlighting".into(),
                    AnnotateKind::Arrow => "Pointing".into(),
                    AnnotateKind::Draw => "Drawing".into(),
                    AnnotateKind::Spotlight => "Spotlighting".into(),
                    AnnotateKind::Text => "Writing on the screen".into(),
                },
                _ => "Drawing".into(),
            },
            Action::ChangeOverlay { scale, .. } => match scale {
                Some(s) if *s > 1.0 => "Making it bigger".into(),
                Some(s) if *s < 1.0 => "Making it smaller".into(),
                _ => "Changing the drawing".into(),
            },
            Action::ClearOverlay { .. } => "Clearing annotations".into(),
            Action::SetOverlayStyle { .. } => "Restyling overlay".into(),
            Action::Say { .. } => "Replying".into(),
            Action::Done { .. } => "Done".into(),
            Action::AskUser { .. } => "Asking you".into(),
            Action::Remember { .. } => "Remembering".into(),
            Action::Reflex(spec) => spec.describe(),
        }
    }

    /// Whether this action touches the mouse/keyboard (and so must yield to
    /// the user and wait for the screen to react).
    pub fn is_input(&self) -> bool {
        matches!(
            self,
            Action::Click { .. }
                | Action::Move { .. }
                | Action::Drag { .. }
                | Action::Scroll { .. }
                | Action::Type { .. }
                | Action::Key { .. }
                | Action::OpenApp { .. }
                | Action::OpenUrl { .. }
                | Action::QuitApp { .. }
                | Action::ComposeEmail { .. }
                | Action::BlenderScript { .. }
        ) || matches!(self, Action::Reflex(s) if s.action != ReflexAction::Move)
    }
}

pub fn ellipsize(s: &str, max: usize) -> String {
    let s = s.replace('\n', " ⏎ ");
    if s.chars().count() <= max {
        s
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn sensitive_prop() -> Value {
    json!({"type": "boolean", "description": "true if this action sends a message/email/post, submits a form or payment, makes a purchase, shares something, or permanently deletes data. Open Skydive will pause for the user's review first."})
}

fn xy() -> Value {
    json!({"type": "number"})
}

/// What describes one mark, for `annotate` (which also says how long it
/// stays) and for each item of `draw`.
fn mark_properties(alone: bool) -> Value {
    let mut p = json!({
        "kind": {"type": "string", "enum": ["text", "circle", "box", "arrow", "draw", "spotlight"]},
        "x": xy(), "y": xy(), "x2": xy(), "y2": xy(),
        "radius": {"type": "number"},
        "points": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}, "description": "[[x,y], ...] for draw and for a curved arrow; joined into a smooth line"},
        "path": {"type": "string", "description": "For draw: SVG path data in the same coordinates, e.g. M 100 200 C 120 150, 180 150, 200 200"},
        "label": {"type": "string", "description": "The text, or a short text beside the mark. A line that begins with # and a space is a coloured heading"},
        "size": {"type": "number", "description": "Text height in points: 20 normal, 36 large, 64 a headline, 120 huge. Leave out for the usual size"},
        "color": {"type": "string", "description": "Of the line or the text, e.g. #1F8FEB. Always give it in a picture"},
        "width": {"type": "number", "description": "Thickness of the line in points (default 2.5)"},
        "mirror": {"type": "number", "description": "The x of an upright axis: the app draws the same line a second time on the other side of it. For whatever is alike left and right"},
        "fill": {"type": "string", "description": "Colour inside a closed shape"},
        "background": {"type": "string", "description": "Behind a text: a colour, or none to write straight on the screen"}
    });
    if !alone {
        p["kind"]["enum"] = json!(["draw", "circle", "body", "box", "arrow", "text", "spotlight"]);
        p["limbs"] = json!({"type": "array", "items": {"type": "array", "items": {"type": "array", "items": {"type": "number"}}}, "description": "For body: arms, legs, tail, wings, each as [[x, y, thickness], ...] from the trunk outwards"});
        p["trunk"] = json!({"type": "array", "items": {"type": "array", "items": {"type": "number"}}, "description": "For body: chest to hips, or shoulders to rump, as [[x, y, thickness], ...]"});
        p["fill"]["description"] = json!("Colour inside a closed shape, only when the user asks for a picture that is coloured in");
    }
    if alone {
        p["seconds"] = json!({"type": "number", "description": "How long it stays. Leave out for the usual: a text or a drawing stays until it is cleared, a mark on something for a while"});
    }
    p
}

/// What the model reads about `draw`.
const DRAW: &str = "Draw a picture, a diagram, a list or several labels on the screen in one call, by hand, above every app. \
The items are drawn one after another; each takes what annotate takes. \
A picture is a line drawing with a marker, as a good illustrator makes it: lines only, the screen shows through. \
Think first of how the real thing looks, its proportions and what touches what, and put that into anchors. Then 15 to 40 items: \
the large outlines first, then what is inside and between them, such as seams, spokes, straps, windows, a face. \
Every line begins on one that is there, at the same numbers. \
Wheels, heads, eyes and everything round: kind circle, x and y its middle, with radius. Never an arc. \
People and animals: one item of kind body with the trunk and the limbs, and the app draws the line around them; the head is a circle that touches it. \
An animal from the side has a level trunk, legs that go down from both its ends, and its head in front of and above the shoulders. \
Everything else: kind draw, a path with curves, or points for straight lines. \
What is alike left and right you give once, with mirror, the x of the middle. \
Colours: #111111 and width 4.5 for people and what matters most; #1F8FEB, #34C759, #AF52DE or #FF9500 and width 2.5 for the parts; #8E8E93 and width 1.5 for what is thin. \
A picture is 500 to 700 units high unless the user wants it small, drawn as on square paper: 100 units across are as long as 100 units down. \
Somebody who hangs under a balloon: \
{\"kind\":\"draw\",\"path\":\"M 500 120 C 390 120, 330 200, 335 290 C 340 370, 410 430, 455 490\",\"mirror\":500,\"color\":\"#1F8FEB\",\"width\":3}, \
{\"kind\":\"draw\",\"path\":\"M 500 120 C 445 180, 440 340, 482 490\",\"mirror\":500,\"color\":\"#1F8FEB\",\"width\":2}, \
{\"kind\":\"draw\",\"points\":[[455,490],[462,560]],\"mirror\":500,\"color\":\"#8E8E93\",\"width\":1.5}, \
{\"kind\":\"circle\",\"x\":500,\"y\":590,\"radius\":24,\"color\":\"#111111\",\"width\":4.5}, \
{\"kind\":\"body\",\"trunk\":[[500,640,52],[500,730,58]],\"limbs\":[[[484,642,20],[462,610,17],[462,562,14]],[[488,735,28],[482,800,22],[486,860,17],[474,866,14]]],\"mirror\":500,\"color\":\"#111111\",\"width\":4.5}. \
In a list, a diagram or marks with arrows, x and y are places on the screen as everywhere. Short texts beside it say what is what. \
To make a drawing bigger or to move it use change_overlay, never draw it a second time over the first.";

pub fn specs() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "click",
            description: "Click an element. Always give its (x, y), the middle of the element in the newest frame, in the coordinate space described in the system prompt, and name it in `target` (its label as on screen). Many things (board squares, canvases, games, icons) have no name the app can find, so the point is what lands; where the name is found, a point that is a little off is moved onto it. On a chess board, put the square in target (\"e2\", \"e2 pawn\"): it is placed from the board's file and rank labels, so read them, as the board may be seen from black's side. A move is two clicks: the piece's square, then where it goes.",
            parameters: json!({"type": "object", "properties": {
                "x": xy(), "y": xy(),
                "target": {"type": "string", "description": "The visible label or name of what you are clicking, exactly as on screen, e.g. 'Polish', 'Compose', 'Send', 'Search mail'"},
                "button": {"type": "string", "enum": ["left", "right", "middle"]},
                "clicks": {"type": "integer", "description": "1 = click, 2 = double-click, 3 = triple-click"},
                "sensitive": sensitive_prop(),
                "reason": {"type": "string", "description": "If sensitive: what this does, e.g. 'Send the email to Dana'"}
            }, "required": ["x", "y", "target"]}),
        },
        ToolSpec {
            name: "move_mouse",
            description: "Hover without clicking. Name what you hover in `target`, as for click; (x, y) is optional when it has a name.",
            parameters: json!({"type": "object", "properties": {"x": xy(), "y": xy(),
                "target": {"type": "string", "description": "The visible label of what to hover, e.g. 'File'"}}}),
        },
        ToolSpec {
            name: "drag",
            description: "Press at (x1, y1), drag to (x2, y2) and release.",
            parameters: json!({"type": "object", "properties": {
                "x1": xy(), "y1": xy(), "x2": xy(), "y2": xy()}, "required": ["x1", "y1", "x2", "y2"]}),
        },
        ToolSpec {
            name: "scroll",
            description: "Scroll at (x, y). dy > 0 scrolls up / back, dy < 0 scrolls down. Units are wheel notches (3-10 is typical). In a voice call, keep: true keeps scrolling by itself (dy notches every 0.1 s: 1 slow, 2-4 normal, 6+ fast) until the user speaks or you act again: use it for \"keep scrolling\", \"scroll till I say stop\".",
            parameters: json!({"type": "object", "properties": {
                "x": xy(), "y": xy(), "dx": {"type": "integer"}, "dy": {"type": "integer"},
                "keep": {"type": "boolean", "description": "Voice call only: keep scrolling until the user speaks"}}, "required": ["x", "y", "dy"]}),
        },
        ToolSpec {
            name: "type_text",
            description: "Type text into the focused field. Use \\n for Enter.",
            parameters: json!({"type": "object", "properties": {
                "text": {"type": "string"},
                "sensitive": sensitive_prop(),
                "reason": {"type": "string"}}, "required": ["text"]}),
        },
        ToolSpec {
            name: "key",
            description: "Press a key or shortcut, e.g. 'enter', 'esc', 'cmd+c', 'cmd+shift+t', 'ctrl+l', 'tab', 'down'.",
            parameters: json!({"type": "object", "properties": {
                "combo": {"type": "string"},
                "sensitive": sensitive_prop(),
                "reason": {"type": "string"}}, "required": ["combo"]}),
        },
        ToolSpec {
            name: "wait",
            description: "Wait for the screen to change (loading, animations). The live feed keeps running.",
            parameters: json!({"type": "object", "properties": {"seconds": {"type": "number"}}, "required": ["seconds"]}),
        },
        ToolSpec {
            name: "open_app",
            description: "Open or bring to the front an application by name, e.g. \"Brave Browser\" (fastest way to switch apps). The result says which app is in front; don't call it again for the same app.",
            parameters: json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}),
        },
        ToolSpec {
            name: "open_url",
            description: "Open a web page in the browser the user is using (the one in front). Give app only when the user names a browser.",
            parameters: json!({"type": "object", "properties": {
                "url": {"type": "string"},
                "app": {"type": "string", "description": "Only if the user named a browser: its name as they said it"}
            }, "required": ["url"]}),
        },
        ToolSpec {
            name: "compose_email",
            description: "Open a new email with To, Subject and body already filled in. This is the reliable way to write an email: don't click Compose and type into fields. client: \"gmail\" (default; opens in the browser) or \"mail\" (Apple Mail). It never sends: check the draft on screen, and send only if the user asked, with sensitive: true.",
            parameters: json!({"type": "object", "properties": {
                "to": {"type": "string", "description": "Recipient address(es), comma-separated"},
                "subject": {"type": "string"},
                "body": {"type": "string"},
                "client": {"type": "string", "enum": ["gmail", "mail"]}
            }, "required": ["to"]}),
        },
        ToolSpec {
            name: "blender_script",
            description: "Build or change a 3D model in Blender: the only reliable way to model, since Blender's \
                viewport can't be driven by shortcuts and clicks. Write one complete Blender Python (bpy) script \
                that builds the whole thing; it runs in a background Blender starting from an empty scene, then \
                the result opens in Blender framed in Material Preview. Use primitives \
                (bpy.ops.mesh.primitive_*_add with location, scale, rotation), name every object, give each a \
                material (Principled BSDF Base Color), add a Subdivision Surface modifier and shade smooth for \
                soft cartoon shapes, and parent parts to one Empty. Only bpy, bmesh, math, mathutils, random and \
                colorsys may be imported; no files, no bpy.ops.wm. On an error you get Blender's traceback: fix \
                it and send the whole script again. To change the model, send the whole updated script again. \
                For a character, use_skill \"blender\" first.",
            parameters: json!({"type": "object", "properties": {
                "code": {"type": "string", "description": "The complete Blender Python script"},
                "title": {"type": "string", "description": "A short name for what it builds, e.g. \"Heatblast\""}
            }, "required": ["code"]}),
        },
        ToolSpec {
            name: "quit_app",
            description: "Quit an application by name, e.g. \"Safari\". Use this to close an app, not cmd+q: cmd+q quits whichever app is in front.",
            parameters: json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}),
        },
        ToolSpec {
            name: "annotate",
            description: "Write or draw on the screen itself, above every app, without clicking: to answer, to show or to teach. kind: text (writes label at x,y, its top left corner, anywhere on the screen), circle (around x,y), box (x,y to x2,y2), arrow (from x,y to x2,y2, or curved through points), spotlight (dims everything except box x,y,x2,y2), draw (freehand through points, or an SVG path in path). Put text where the screen is empty and near what it is about. For more than one mark use draw.",
            parameters: json!({"type": "object", "properties": mark_properties(true), "required": ["kind"]}),
        },
        ToolSpec {
            name: "draw",
            description: DRAW,
            parameters: json!({"type": "object", "properties": {
                "anchors": {"type": "string", "description": "Written first, never empty: where the parts meet and how large they are, worked out from how the real thing looks. A bicycle: hubs 330,640 and 690,640 r 105; pedals 480,640; saddle 440,400; handlebar 640,390. A skydiver: canopy 200 to 800 across, 120 to 330 down, its lower edge at 330; hands 440,560 and 560,560, where the cords end; head 500,570 r 26; chest 500,620; hips 500,720; knees 470,800; feet 465,880. A list: its left edge and its lines. The items then use these same numbers"},
                "items": {"type": "array", "items": {"type": "object", "properties": mark_properties(false), "required": ["kind"]}},
                "seconds": {"type": "number", "description": "Only when the user names a time. Else it stays until it is cleared"}
            }, "required": ["anchors", "items"]}),
        },
        ToolSpec {
            name: "change_overlay",
            description: "Change what you wrote or drew that is on the screen now: scale (1.6 makes it bigger, 0.6 smaller), x and y (move its top left corner there), color, text. With id only that mark, else everything. This is how a drawing gets bigger: scale it by at least 1.5. For your texts and answers use set_overlay_style.",
            parameters: json!({"type": "object", "properties": {
                "id": {"type": "number", "description": "The number annotate or draw gave it"},
                "scale": {"type": "number"}, "x": xy(), "y": xy(),
                "color": {"type": "string"}, "text": {"type": "string"}}}),
        },
        ToolSpec {
            name: "clear_overlay",
            description: "Remove what you wrote and drew from the screen: everything, or only the mark with this id.",
            parameters: json!({"type": "object", "properties": {"id": {"type": "number"}}}),
        },
        ToolSpec {
            name: "set_overlay_style",
            description: "How everything you write on the screen looks from now on, also your answers: colours when the user asks (hex like #1E293B or #1E293BCC) and text_size. When the user wants your text bigger or smaller, use text_size \"bigger\" or \"smaller\": what is on the screen changes at once too, so don't also call change_overlay.",
            parameters: json!({"type": "object", "properties": {
                "background": {"type": "string"}, "text": {"type": "string"}, "accent": {"type": "string"},
                "text_size": {"type": "string", "description": "\"bigger\", \"smaller\", \"normal\", or a height in points such as \"36\""}}}),
        },
        ToolSpec {
            name: "say",
            description: "Write a short message to the user on the screen (and speak it if voice replies are on). Use for answers, explanations and progress the user should notice. With x and y it is written there, top left corner; without, in a free place.",
            parameters: json!({"type": "object", "properties": {
                "text": {"type": "string"}, "x": xy(), "y": xy(),
                "size": {"type": "number", "description": "Text height in points; leave out for the usual size"}
            }, "required": ["text"]}),
        },
        ToolSpec {
            name: "ask_user",
            description: "Ask the user a question and wait for their answer (only when you truly cannot proceed).",
            parameters: json!({"type": "object", "properties": {"question": {"type": "string"}}, "required": ["question"]}),
        },
        ToolSpec {
            name: "remember",
            description: "Save something the user asks you to remember or note down (how they want a thing done, a preference, a fact about them) so it is in your instructions in every later session. Write it as an instruction to yourself, with the app or site it is about, e.g. \"On LinkedIn, move the mouse onto 'more' first, then click it.\" Only when the user asks; never say you noted something without calling this.",
            parameters: json!({"type": "object", "properties": {"note": {"type": "string"}}, "required": ["note"]}),
        },
        ToolSpec {
            name: "reflex",
            description: "Hand a fast, repetitive visual reaction to a local reflex loop that watches the live screen at up to 120 fps and acts within milliseconds (no model round trip): it finds blobs of the target colour, acts on each new one once (newest first), and returns a summary (hits, avg reaction ms) when it ends. Use for games, 'click X whenever it appears', or waiting for a button to appear and clicking it. Blocks until it finishes; the user can stop or take over at any time.",
            parameters: json!({"type": "object", "properties": {
                "target": {"type": "string", "description": "Colour to react to, hex like #4f9cff (read it off the frames)"},
                "tolerance": {"type": "integer", "description": "Max difference per RGB channel, 0-255 (default 40)"},
                "region": {"type": "array", "items": {"type": "number"}, "description": "[x, y, width, height] area to watch, in the same coordinates as click; omit for the whole screen. Smaller is faster and avoids look-alikes."},
                "min_size": {"type": "number", "description": "Ignore blobs narrower or shorter than this many screen points (default 6)"},
                "action": {"type": "string", "enum": ["click", "double_click", "move"], "description": "What to do with each target (default click)"},
                "seconds": {"type": "number", "description": "Maximum run time, up to 120 (default 30)"},
                "max_hits": {"type": "integer", "description": "Stop after acting on this many targets"},
                "stop_when_absent_seconds": {"type": "number", "description": "Stop once no target has been visible for this long (e.g. 1 for 'click the button when it appears')"}
            }, "required": ["target"]}),
        },
        ToolSpec {
            name: "done",
            description: "The task is complete. Give a one-sentence summary.",
            parameters: json!({"type": "object", "properties": {"summary": {"type": "string"}}, "required": ["summary"]}),
        },
    ]
}

fn num(v: &Value, k: &str) -> Option<f64> {
    match v.get(k)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

fn req_num(v: &Value, k: &str) -> Result<f64> {
    num(v, k).ok_or_else(|| anyhow!("missing number '{k}'"))
}

fn string(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|s| s.as_str()).map(str::to_string)
}

fn req_str(v: &Value, k: &str) -> Result<String> {
    string(v, k).ok_or_else(|| anyhow!("missing string '{k}'"))
}

/// The number `annotate` gave a mark.
fn id(v: &Value) -> Option<u64> {
    num(v, "id").filter(|n| *n >= 1.0).map(|n| n as u64)
}

fn point(v: &Value) -> Option<(f64, f64)> {
    Some((num(v, "x")?, num(v, "y")?))
}

/// The items of a drawing. Some models send the list as a string.
fn items(v: &Value) -> Option<Vec<Value>> {
    let list = ["items", "marks", "strokes", "shapes"].iter().find_map(|k| v.get(*k))?;
    match list {
        Value::Array(l) => Some(l.clone()),
        Value::String(s) => serde_json::from_str::<Vec<Value>>(s).ok(),
        _ => None,
    }
}

/// A text's height: a number of points, or a word for it.
fn size_of(v: &Value) -> Option<f64> {
    let word = v.get("size").or_else(|| v.get("text_size")).or_else(|| v.get("font_size"))?;
    if let Some(s) = word.as_str() {
        match s.trim().to_lowercase().as_str() {
            "small" => return Some(15.0),
            "normal" | "medium" | "default" => return Some(20.0),
            "large" | "big" => return Some(36.0),
            "huge" | "headline" | "title" => return Some(72.0),
            _ => {}
        }
    }
    let n = match word {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().trim_end_matches("pt").trim_end_matches("px").trim().parse().ok(),
        _ => None,
    };
    n.filter(|n: &f64| n.is_finite() && *n > 0.0)
}

fn text_size(v: &Value) -> Option<TextSize> {
    let word = v.get("text_size").or_else(|| v.get("size")).or_else(|| v.get("font_size"))?;
    match word.as_str().map(|s| s.trim().to_lowercase()).as_deref() {
        Some("bigger" | "larger" | "increase" | "+") => Some(TextSize::Times(1.5)),
        Some("smaller" | "decrease" | "-") => Some(TextSize::Times(1.0 / 1.5)),
        _ => size_of(v).map(TextSize::Points),
    }
}

/// One mark, from the arguments of `annotate` or an item of `draw`.
fn parse_mark(a: &Value) -> Result<MarkSpec> {
    let a = &normalise_args(a);
    let path = string(a, "path").or_else(|| string(a, "d")).filter(|p| !p.trim().is_empty());
    let label = string(a, "label").or_else(|| string(a, "text")).filter(|l| !l.trim().is_empty());
    // A screen holds no more, and each frame sets it anew.
    const LETTERS: usize = 3000;
    let label = label.map(|l| if l.chars().count() > LETTERS { l.chars().take(LETTERS).collect() } else { l });
    let mut list: Vec<(f64, f64)> = match a.get("points") {
        Some(Value::Array(arr)) => arr.iter().filter_map(point_of).collect(),
        // "10,20 30,40", as in SVG.
        Some(Value::String(s)) => {
            let n: Vec<f64> = s.split(|c: char| c == ',' || c.is_whitespace() || c == '[' || c == ']').filter_map(|w| w.parse().ok()).collect();
            n.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])).collect()
        }
        _ => Vec::new(),
    };
    // Each is joined to the next by a curve of many points.
    const POINTS: usize = 400;
    list.truncate(POINTS);
    let kind = match string(a, "kind").or_else(|| string(a, "type")).or_else(|| string(a, "shape")).map(|k| k.to_lowercase()).as_deref() {
        Some("box" | "rect" | "rectangle" | "highlight") => AnnotateKind::Box,
        Some("arrow") => AnnotateKind::Arrow,
        Some("draw" | "path" | "freehand" | "line" | "stroke" | "polyline" | "curve" | "polygon") => AnnotateKind::Draw,
        Some("spotlight") => AnnotateKind::Spotlight,
        Some("text" | "label") => AnnotateKind::Text,
        // A word of its own ("arc", "star", "triangle"): the points say it.
        Some(k) if k != "circle" && (path.is_some() || list.len() > 1) => AnnotateKind::Draw,
        Some(_) => AnnotateKind::Circle,
        // No kind: what is there says it.
        None if path.is_some() || list.len() > 1 || (num(a, "x1").is_some() && num(a, "x2").is_some()) => AnnotateKind::Draw,
        None if label.is_some() && a.get("radius").is_none() => AnnotateKind::Text,
        None => AnnotateKind::Circle,
    };
    if let Some(lines) = body_of(a) {
        return Ok(MarkSpec { kind: AnnotateKind::Draw, lines, body: true, exact: true, width: num(a, "width").filter(|w| *w > 0.0), color: string(a, "color"), ..Default::default() });
    }
    let polygon = string(a, "kind").is_some_and(|k| k.eq_ignore_ascii_case("polygon"));
    let mut lines = match &path {
        Some(d) if kind == AnnotateKind::Draw => crate::sketch::svg_path(d),
        _ => Vec::new(),
    };
    if polygon && let Some(first) = list.first().copied() {
        list.push(first);
    }
    let exact = !lines.is_empty();
    if lines.is_empty() && !list.is_empty() {
        lines.push(list);
    }
    if lines.is_empty() {
        let mut two = vec![(req_num(a, "x")?, req_num(a, "y")?)];
        match (num(a, "x2"), num(a, "y2")) {
            (Some(x2), Some(y2)) => two.push((x2, y2)),
            (None, None) => {}
            // Half a box would be drawn as a small one at the wrong place.
            _ => return Err(anyhow!("needs both x2 and y2, the opposite corner or the other end")),
        }
        if kind == AnnotateKind::Draw && two.len() < 2 {
            return Err(anyhow!("needs points or an SVG path that can be read"));
        }
        lines.push(two);
    }
    if kind == AnnotateKind::Text && label.is_none() {
        return Err(anyhow!("missing 'label', the text to write"));
    }
    Ok(MarkSpec {
        kind,
        lines,
        body: false,
        exact,
        radius: num(a, "radius").or_else(|| num(a, "r")),
        label,
        size: size_of(a),
        width: num(a, "width").filter(|w| *w > 0.0),
        color: string(a, "color"),
        fill: string(a, "fill").filter(|f| !f.eq_ignore_ascii_case("none")),
        background: string(a, "background"),
    })
}

/// The line around a body, given by its `limbs`. With `mirror` the limbs of
/// the other side are part of it, so there is no seam in the middle.
fn body_of(a: &Value) -> Option<Vec<Vec<(f64, f64)>>> {
    let none = Vec::new();
    let list = a.get("limbs").or_else(|| a.get("limb")).and_then(Value::as_array).unwrap_or(&none);
    let point = |p: &Value| -> Option<(f64, f64, f64)> {
        let n: Vec<f64> = p.as_array()?.iter().filter_map(Value::as_f64).collect();
        (n.len() >= 2).then(|| (n[0], n[1], n.get(2).copied().unwrap_or(24.0).max(4.0)))
    };
    let limb = |l: &Value| -> Option<crate::sketch::Limb> {
        let l = l.as_array()?;
        // A ball may come as [x, y, thickness], without the list around it.
        let points: Vec<_> = if l.first()?.is_number() { point(&json!(l)).into_iter().collect() } else { l.iter().filter_map(point).collect() };
        (!points.is_empty()).then_some(points)
    };
    // A centipede has fewer that matter; each one costs time.
    const LIMBS: usize = 40;
    const JOINTS: usize = 24;
    let limb = |l: &Value| {
        limb(l).map(|mut l| {
            l.truncate(JOINTS);
            l
        })
    };
    let trunk = a.get("trunk").and_then(limb);
    let has_trunk = trunk.is_some();
    let mut limbs: Vec<_> = trunk.into_iter().chain(list.iter().take(LIMBS).filter_map(limb)).collect();
    // A model makes them thin as wire. No arm of a person is thinner than
    // this for how tall they are.
    let side = |v: fn(&(f64, f64, f64)) -> f64| {
        let (a, b) = limbs.iter().flatten().map(v).fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
        b - a
    };
    let tall = side(|p| p.0).max(side(|p| p.1));
    for (i, l) in limbs.iter_mut().enumerate() {
        let n = l.len().max(2) - 1;
        for (k, p) in l.iter_mut().enumerate() {
            let least = if i == 0 && has_trunk { 0.17 } else { 0.065 - 0.025 * k as f64 / n as f64 };
            p.2 = p.2.max(least * tall);
        }
    }
    if let Some(axis) = num(a, "mirror") {
        limbs.extend(limbs.clone().into_iter().map(|l| l.into_iter().map(|p| (2.0 * axis - p.0, p.1, p.2)).collect()));
    }
    crate::sketch::join(&mut limbs, has_trunk);
    Some(crate::sketch::outline(&limbs)).filter(|l| !l.is_empty())
}

/// A picture that is alike left and right, where a model forgot it for the
/// cords or the straps: straight lines on one side only get the `mirror`
/// of the rest. Other shapes stay: a cup in one hand is meant.
fn both_sides(items: &mut [Value]) {
    let axes: Vec<f64> = items.iter().filter_map(|i| num(i, "mirror")).collect();
    let Some(&axis) = axes.first().filter(|a| axes.len() > 1 && axes.iter().all(|b| (*a - b).abs() < 1.0)) else { return };
    let ends = |i: &Value| -> Option<[(f64, f64); 2]> {
        let p: Vec<_> = i.get("points")?.as_array()?.iter().filter_map(point_of).collect();
        p.try_into().ok()
    };
    let line = |i: &Value| ends(i).filter(|_| string(i, "kind").is_none_or(|k| k == "draw" || k == "line"));
    let lines: Vec<[(f64, f64); 2]> = items.iter().filter_map(line).collect();
    for i in items.iter_mut().filter(|i| i.get("mirror").is_none()) {
        let Some([a, b]) = line(i) else { continue };
        let one_side = (a.0 - axis) * (b.0 - axis) > 0.0;
        let near = |p: (f64, f64), q: (f64, f64)| (2.0 * axis - p.0 - q.0).hypot(p.1 - q.1) < 25.0;
        let there = lines.iter().any(|[c, d]| (near(a, *c) && near(b, *d)) || (near(a, *d) && near(b, *c)));
        if one_side && !there {
            i["mirror"] = json!(axis);
        }
    }
}

/// The same mark on the other side of its `mirror`, an upright axis. None
/// without one, and for a mark that is already alike on both sides.
fn mirrored(m: &MarkSpec, a: &Value) -> Option<MarkSpec> {
    let axis = num(a, "mirror")?;
    if m.body || matches!(m.kind, AnnotateKind::Text | AnnotateKind::Spotlight) {
        return None;
    }
    let across = m.lines.iter().flatten().map(|p| p.0);
    let (left, right) = across.fold((f64::MAX, f64::MIN), |(a, b), x| (a.min(x), b.max(x)));
    if ((axis - left) - (right - axis)).abs() < 0.04 * (right - left).max(50.0) {
        return None;
    }
    let lines = m.lines.iter().map(|l| l.iter().map(|p| (2.0 * axis - p.0, p.1)).collect()).collect();
    Some(MarkSpec { lines, label: None, ..m.clone() })
}

fn point_of(p: &Value) -> Option<(f64, f64)> {
    match p {
        Value::Array(pa) if pa.len() >= 2 => Some((pa[0].as_f64()?, pa[1].as_f64()?)),
        Value::Object(_) => point(p),
        _ => None,
    }
}

/// The text to type. The tool says "use \n for Enter", and a model
/// sometimes escapes the backslash: the text then ends in a backslash and
/// an n, not in a newline. Typed as it came, those two characters show up
/// in the field and Enter is never pressed. At the end of the text they
/// mean Enter. Anywhere else they stay as written: they may be code the
/// user asked for, such as `printf("a\n")`. So does `\\n`, a backslash
/// the model escaped on purpose.
fn typed_text(mut text: String) -> String {
    let mut enters = 0;
    while let Some(rest) = text.strip_suffix("\\n") {
        if rest.ends_with('\\') {
            break;
        }
        text.truncate(rest.len());
        enters += 1;
    }
    text.push_str(&"\n".repeat(enters));
    text
}

/// Some models send `"coordinate": [x, y]` or `"point": [x, y]` instead of
/// x/y. Normalise into x/y.
fn normalise_args(args: &Value) -> Value {
    let mut a = if args.is_object() { args.clone() } else { json!({}) };
    for key in ["coordinate", "coordinates", "point", "position", "start"] {
        if let Some(arr) = a.get(key).and_then(|v| v.as_array()).cloned()
            && arr.len() >= 2 && a.get("x").is_none() {
                a["x"] = arr[0].clone();
                a["y"] = arr[1].clone();
            }
    }
    for (from, to) in [("x1", "x"), ("y1", "y")] {
        if a.get(to).is_none() && a.get("x2").is_some() && let Some(v) = a.get(from).cloned() {
            a[to] = v;
        }
    }
    for key in ["end", "to", "end_coordinate"] {
        if let Some(arr) = a.get(key).and_then(|v| v.as_array()).cloned()
            && arr.len() >= 2 && a.get("x2").is_none() {
                a["x2"] = arr[0].clone();
                a["y2"] = arr[1].clone();
            }
    }
    a
}

/// Arguments of the `reflex` tool. The region stays in model coordinates;
/// the agent maps it to the screen.
fn parse_reflex(a: &Value) -> Result<ReflexSpec> {
    let colour = string(a, "target")
        .or_else(|| string(a, "color"))
        .or_else(|| string(a, "colour"))
        .ok_or_else(|| anyhow!("missing string 'target' (hex colour like #4f9cff)"))?;
    let target = crate::reflex::parse_hex(&colour)
        .ok_or_else(|| anyhow!("'target' must be a hex colour like #4f9cff, got {colour:?}"))?;
    let region = match a.get("region") {
        Some(Value::Array(v)) if v.len() >= 4 => {
            let n: Vec<f64> = v.iter().take(4).filter_map(|x| x.as_f64()).collect();
            if n.len() < 4 || n[2] <= 0.0 || n[3] <= 0.0 {
                return Err(anyhow!("'region' must be [x, y, width, height] with positive size"));
            }
            Some((n[0], n[1], n[2], n[3]))
        }
        Some(Value::Object(_)) => {
            let r = &a["region"];
            let (w, h) = (req_num(r, "width").or(req_num(r, "w"))?, req_num(r, "height").or(req_num(r, "h"))?);
            if w <= 0.0 || h <= 0.0 {
                return Err(anyhow!("'region' must have a positive width and height"));
            }
            Some((req_num(r, "x")?, req_num(r, "y")?, w, h))
        }
        None | Some(Value::Null) => None,
        Some(_) => return Err(anyhow!("'region' must be [x, y, width, height]")),
    };
    let action_name = string(a, "action").unwrap_or_else(|| "click".into());
    let action = ReflexAction::parse(&action_name)
        .ok_or_else(|| anyhow!("'action' must be click, double_click or move, got {action_name:?}"))?;
    Ok(ReflexSpec {
        target,
        tolerance: num(a, "tolerance").unwrap_or(40.0).clamp(0.0, 255.0) as u8,
        region,
        min_size: num(a, "min_size").unwrap_or(6.0).clamp(1.0, 2000.0).round() as u32,
        action,
        seconds: num(a, "seconds").unwrap_or(30.0).clamp(0.1, crate::reflex::MAX_SECONDS),
        max_hits: num(a, "max_hits").filter(|n| *n >= 1.0).map(|n| n.round() as u32),
        stop_when_absent_seconds: num(a, "stop_when_absent_seconds").filter(|s| *s > 0.0),
    })
}

/// Most wheel notches one scroll call may move.
pub const MAX_NOTCHES: i32 = 50;
/// Roughly what a notch moves in a browser, for amounts given in pixels.
const PX_PER_NOTCH: f64 = 40.0;
/// Pixel amounts go at most this far in one call (about a screenful): the
/// model sends 800-1500 "pixels" at a time and overshoots what it looks for.
const MAX_PIXEL_NOTCHES: i32 = 12;

/// A scroll amount in wheel notches. The tool asks for notches (3-10), but
/// models sometimes send pixels: from a live call, dy -500 and -800 (500
/// notches flew to the end of the LinkedIn feed). Past `MAX_NOTCHES` the
/// amount is read as pixels, and capped either way.
pub fn notches(v: f64) -> i32 {
    let n = if v.abs() > MAX_NOTCHES as f64 {
        let n = (v / PX_PER_NOTCH).round().clamp(-MAX_PIXEL_NOTCHES as f64, MAX_PIXEL_NOTCHES as f64);
        log::info!("scroll: {v} read as pixels: {n} notches");
        n
    } else {
        v.round()
    };
    (n as i32).clamp(-MAX_NOTCHES, MAX_NOTCHES)
}

pub fn parse(call: &ToolCall) -> Result<Planned> {
    let a = normalise_args(&call.args);
    let sensitive = a.get("sensitive").and_then(|s| s.as_bool()).unwrap_or(false);
    let reason = string(&a, "reason");
    let name = call.name.to_lowercase();
    let action = match name.as_str() {
        "click" | "left_click" | "double_click" | "right_click" | "triple_click" => {
            let target = string(&a, "target").filter(|t| !t.trim().is_empty());
            let at = match (num(&a, "x"), num(&a, "y")) {
                (Some(x), Some(y)) => Some((x, y)),
                _ if target.is_some() => None,
                _ => return Err(anyhow!("click needs x and y, or a target to click by name")),
            };
            Action::Click {
            at,
            button: match name.as_str() {
                "right_click" => "right".into(),
                _ => string(&a, "button").unwrap_or_else(|| "left".into()),
            },
            clicks: match name.as_str() {
                "double_click" => 2,
                "triple_click" => 3,
                _ => num(&a, "clicks").map(|c| c.clamp(1.0, 3.0) as u32).unwrap_or(1),
            },
            target,
        }
        }
        "move_mouse" | "move" | "hover" | "mouse_move" => {
            let target = string(&a, "target").filter(|t| !t.trim().is_empty());
            let at = match (num(&a, "x"), num(&a, "y")) {
                (Some(x), Some(y)) => Some((x, y)),
                _ if target.is_some() => None,
                _ => return Err(anyhow!("move_mouse needs x and y, or a target to hover by name")),
            };
            Action::Move { at, target }
        }
        "drag" | "left_click_drag" => Action::Drag {
            x1: num(&a, "x1").or(num(&a, "x")).ok_or_else(|| anyhow!("missing x1"))?,
            y1: num(&a, "y1").or(num(&a, "y")).ok_or_else(|| anyhow!("missing y1"))?,
            x2: req_num(&a, "x2")?,
            y2: req_num(&a, "y2")?,
        },
        "scroll" => Action::Scroll {
            x: req_num(&a, "x")?,
            y: req_num(&a, "y")?,
            dx: notches(num(&a, "dx").unwrap_or(0.0)),
            dy: notches(num(&a, "dy").unwrap_or(0.0)),
        },
        "type_text" | "type" | "write" => Action::Type { text: typed_text(req_str(&a, "text")?) },
        "key" | "press" | "hotkey" | "key_press" => Action::Key {
            combo: string(&a, "combo")
                .or_else(|| string(&a, "key"))
                .or_else(|| string(&a, "keys"))
                .or_else(|| {
                    a.get("keys").and_then(|k| k.as_array()).map(|arr| {
                        arr.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("+")
                    })
                })
                .ok_or_else(|| anyhow!("missing 'combo'"))?,
        },
        "wait" | "sleep" => Action::Wait { seconds: num(&a, "seconds").unwrap_or(1.0).clamp(0.0, 30.0) },
        "open_app" | "launch" | "open_application" => Action::OpenApp {
            name: string(&a, "name").or_else(|| string(&a, "app")).ok_or_else(|| anyhow!("missing 'name'"))?,
        },
        "open_url" | "navigate" | "open" => Action::OpenUrl {
            url: req_str(&a, "url")?,
            app: string(&a, "app").or_else(|| string(&a, "browser")).filter(|s| !s.trim().is_empty()),
        },
        "compose_email" | "write_email" | "draft_email" => Action::ComposeEmail {
            to: string(&a, "to").or_else(|| string(&a, "recipient")).ok_or_else(|| anyhow!("missing 'to'"))?,
            subject: string(&a, "subject").unwrap_or_default(),
            body: string(&a, "body").unwrap_or_default(),
            client: string(&a, "client").filter(|s| !s.trim().is_empty()),
        },
        "blender_script" | "blender_python" | "run_blender" => Action::BlenderScript {
            code: string(&a, "code").or_else(|| string(&a, "script")).ok_or_else(|| anyhow!("missing 'code'"))?,
            title: string(&a, "title").or_else(|| string(&a, "name")).filter(|s| !s.trim().is_empty()),
        },
        "quit_app" | "close_app" | "quit" => Action::QuitApp {
            name: string(&a, "name").or_else(|| string(&a, "app")).ok_or_else(|| anyhow!("missing 'name'"))?,
        },
        "annotate" | "draw" | "sketch" => {
            let mut left_out = Vec::new();
            let marks = match items(&a) {
                Some(mut list) => {
                    // More than any picture needs; all of it is painted in
                    // every frame.
                    const MOST: usize = 200;
                    if list.len() > MOST {
                        left_out.push(format!("all after item {MOST}: that is the most for one call"));
                        list.truncate(MOST);
                    }
                    both_sides(&mut list);
                    // One item that can't be read does not cost the picture.
                    let mut marks = Vec::with_capacity(list.len());
                    for (i, item) in list.iter().enumerate() {
                        match parse_mark(item) {
                            Ok(m) => {
                                let twin = mirrored(&m, item);
                                marks.push(m);
                                marks.extend(twin);
                            }
                            Err(e) => left_out.push(format!("item {} ({e})", i + 1)),
                        }
                    }
                    if marks.is_empty() {
                        return Err(anyhow!("nothing to draw: {}", left_out.first().map_or("items is empty", |l| l.as_str())));
                    }
                    marks
                }
                None => {
                    let m = parse_mark(&a)?;
                    let twin = mirrored(&m, &a);
                    std::iter::once(m).chain(twin).collect()
                }
            };
            Action::Annotate { marks, seconds: num(&a, "seconds"), left_out }
        }
        "change_overlay" | "resize_overlay" | "move_overlay" => Action::ChangeOverlay {
            id: id(&a),
            scale: num(&a, "scale").filter(|s| *s > 0.0),
            to: point(&a),
            color: string(&a, "color"),
            text: string(&a, "text").or_else(|| string(&a, "label")),
        },
        "clear_overlay" | "clear" => Action::ClearOverlay { id: id(&a) },
        "set_overlay_style" => Action::SetOverlayStyle {
            background: string(&a, "background"),
            text: string(&a, "text"),
            accent: string(&a, "accent"),
            size: text_size(&a),
        },
        "say" | "reply" | "respond" | "message" => Action::Say {
            text: string(&a, "text").or_else(|| string(&a, "message")).ok_or_else(|| anyhow!("missing 'text'"))?,
            at: point(&a),
            size: size_of(&a),
        },
        "ask_user" | "ask" => Action::AskUser {
            question: string(&a, "question").or_else(|| string(&a, "text")).ok_or_else(|| anyhow!("missing 'question'"))?,
        },
        "remember" | "note" | "save_note" | "memorize" => Action::Remember {
            note: string(&a, "note").or_else(|| string(&a, "text")).ok_or_else(|| anyhow!("missing 'note'"))?,
        },
        "reflex" | "react" | "auto_click" | "watch_and_click" => Action::Reflex(parse_reflex(&a)?),
        "done" | "finish" | "complete" | "task_complete" => Action::Done {
            summary: string(&a, "summary").or_else(|| string(&a, "text")).unwrap_or_default(),
        },
        crate::llm::tags::UNREADABLE => {
            let raw = a.get("raw").and_then(|v| v.as_str()).unwrap_or("");
            return Err(anyhow!(
                "this tool call could not be read, so nothing was done: {raw}\nWrite each call as \
                 <tool_call>{{\"name\": \"click\", \"arguments\": {{\"x\": 100, \"y\": 200}}}}</tool_call> \
                 and try again."
            ));
        }
        other => return Err(anyhow!("unknown tool '{other}'")),
    };
    Ok(Planned { action, sensitive, reason })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_amounts_in_pixels_are_turned_into_notches() {
        assert_eq!(notches(-5.0), -5);
        assert_eq!(notches(10.0), 10);
        assert_eq!(notches(50.0), 50);
        // From a live call: pixels, not notches.
        assert_eq!(notches(-500.0), -12);
        assert_eq!(notches(-800.0), -12);
        assert_eq!(notches(-200.0), -5);
        assert_eq!(notches(-10000.0), -MAX_PIXEL_NOTCHES);
        let p = parse(&call("scroll", json!({"x": 500, "y": 500, "dy": -800}))).unwrap();
        assert!(matches!(p.action, Action::Scroll { dy: -12, .. }), "{:?}", p.action);
    }

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall { id: "1".into(), name: name.into(), args }
    }

    #[test]
    fn a_backslash_and_an_n_at_the_end_of_typed_text_is_enter() {
        let typed = |text: &str| match parse(&call("type_text", json!({"text": text}))).unwrap().action {
            Action::Type { text } => text,
            other => panic!("{other:?}"),
        };
        // From a real call: the model sent these two characters, they were
        // typed into the terminal and the command never ran.
        assert_eq!(typed("screen -ls\\n"), "screen -ls\n");
        assert_eq!(typed("continue\\n\\n"), "continue\n\n");
        // A real newline and plain text are left alone.
        assert_eq!(typed("ls\n"), "ls\n");
        assert_eq!(typed("continue"), "continue");
        // Inside the text it may be code, and so may an escaped backslash.
        assert_eq!(typed("printf(\"a\\n\")"), "printf(\"a\\n\")");
        assert_eq!(typed("echo a\\\\n"), "echo a\\\\n");
        // The guard sees the command run, as it does for a real newline.
        let p = parse(&call("type_text", json!({"text": "rm -rf build\\n"}))).unwrap();
        assert!(crate::guard::terminal_runs(&p.action));
    }

    #[test]
    fn what_the_user_asks_to_keep_can_be_saved() {
        // In a real call the user said "note it down" and the model answered
        // "I've noted it down" with no way to do so.
        assert!(specs().iter().any(|s| s.name == "remember"));
        let p = parse(&call("remember", json!({"note": "On LinkedIn, hover over more before clicking it."}))).unwrap();
        assert!(matches!(p.action, Action::Remember { ref note } if note.starts_with("On LinkedIn")));
        assert!(!p.action.is_input(), "saving a note doesn't touch the screen");
        assert!(parse(&call("remember", json!({}))).is_err());
    }

    #[test]
    fn a_click_always_asks_for_a_point() {
        // A name alone fails wherever the app names nothing (boards,
        // canvases): in the chess probe 31% of clicks came without a point.
        let click = specs().into_iter().find(|s| s.name == "click").unwrap();
        let req: Vec<&str> = click.parameters["required"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(req.contains(&"x") && req.contains(&"y") && req.contains(&"target"));
        assert!(!click.description.contains("give just `target`"));
        // A name-only click from an older prompt still parses.
        assert!(parse(&call("click", json!({"target": "Send"}))).is_ok());
    }

    #[test]
    fn hover_by_name() {
        let p = parse(&call("move_mouse", json!({"target": "File"}))).expect("a hover can be given by name alone");
        assert!(matches!(p.action, Action::Move { at: None, target: Some(ref t) } if t == "File"));
        let p = parse(&call("move_mouse", json!({"x": 10, "y": 20, "target": "Edit"}))).unwrap();
        assert!(matches!(p.action, Action::Move { at: Some((10.0, 20.0)), target: Some(_) }));
        assert!(parse(&call("move_mouse", json!({}))).is_err());
    }

    #[test]
    fn parses_click_variants() {
        let p = parse(&call("click", json!({"x": 10, "y": "20", "sensitive": true, "reason": "Send"}))).unwrap();
        assert_eq!(p.action, Action::Click { at: Some((10.0, 20.0)), button: "left".into(), clicks: 1, target: None });
        assert!(p.sensitive);
        let p = parse(&call("double_click", json!({"coordinate": [5, 6]}))).unwrap();
        assert_eq!(p.action, Action::Click { at: Some((5.0, 6.0)), button: "left".into(), clicks: 2, target: None });
        let p = parse(&call("click", json!({"x": 1, "y": 2, "target": "Polish"}))).unwrap();
        assert_eq!(p.action, Action::Click { at: Some((1.0, 2.0)), button: "left".into(), clicks: 1, target: Some("Polish".into()) });
    }

    #[test]
    fn a_click_can_be_by_name_only() {
        let p = parse(&call("click", json!({"target": "Compose"}))).unwrap();
        assert_eq!(p.action, Action::Click { at: None, button: "left".into(), clicks: 1, target: Some("Compose".into()) });
        assert!(parse(&call("click", json!({}))).is_err(), "no point and no name: nothing to click");
    }

    #[test]
    fn parses_browser_and_quit() {
        let p = parse(&call("open_url", json!({"url": "x.com", "app": "Brave Browser"}))).unwrap();
        assert_eq!(p.action, Action::OpenUrl { url: "x.com".into(), app: Some("Brave Browser".into()) });
        let p = parse(&call("open_url", json!({"url": "x.com", "app": " "}))).unwrap();
        assert_eq!(p.action, Action::OpenUrl { url: "x.com".into(), app: None });
        let p = parse(&call("compose_email", json!({"to": "a@b.com", "subject": "Hi"}))).unwrap();
        assert_eq!(
            p.action,
            Action::ComposeEmail { to: "a@b.com".into(), subject: "Hi".into(), body: String::new(), client: None }
        );
        let p = parse(&call("quit_app", json!({"name": "Safari"}))).unwrap();
        assert_eq!(p.action, Action::QuitApp { name: "Safari".into() });
        assert!(specs().iter().any(|s| s.name == "quit_app"));
    }

    #[test]
    fn parses_keys_from_arrays() {
        let p = parse(&call("hotkey", json!({"keys": ["cmd", "shift", "t"]}))).unwrap();
        assert_eq!(p.action, Action::Key { combo: "cmd+shift+t".into() });
    }

    fn marks(name: &str, args: Value) -> Vec<MarkSpec> {
        match parse(&call(name, args)).unwrap().action {
            Action::Annotate { marks, .. } => marks,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_annotations() {
        let m = &marks("annotate", json!({"kind": "arrow", "x": 1, "y": 2, "x2": 3, "y2": 4, "label": "here"}))[0];
        assert_eq!(m.kind, AnnotateKind::Arrow);
        assert_eq!(m.lines, vec![vec![(1.0, 2.0), (3.0, 4.0)]]);
        assert_eq!(m.label.as_deref(), Some("here"));
        // Text at a place and in a size, written straight on the screen.
        let m = &marks("annotate", json!({"kind": "text", "x": 500, "y": 600, "label": "Merhaba", "size": 64, "color": "#FF0000", "background": "none"}))[0];
        assert_eq!((m.kind, m.size), (AnnotateKind::Text, Some(64.0)));
        assert_eq!(m.lines, vec![vec![(500.0, 600.0)]]);
        assert_eq!((m.color.as_deref(), m.background.as_deref()), (Some("#FF0000"), Some("none")));
        // A text without words is an error the model can read.
        assert!(parse(&call("annotate", json!({"kind": "text", "x": 1, "y": 2}))).is_err());
    }

    #[test]
    fn parses_a_drawing() {
        let m = marks("draw", json!({"items": [
            {"kind": "draw", "path": "M0 0 L10 0 M5 5 L5 10", "color": "#0A84FF", "width": 3},
            {"points": [[1, 2], [3, 4], [5, 6]]},
            {"kind": "circle"},
            {"kind": "text", "x": 5, "y": 6, "text": "You ask", "size": "large"}
        ]}));
        // Shapes with a name of their own.
        let own = marks("draw", json!({"items": [
            {"kind": "arc", "path": "M0 0 Q5 5 10 0"},
            {"kind": "polygon", "points": [[0, 0], [10, 0], [5, 8]]},
            {"kind": "oval", "x": 5, "y": 5, "radius": 4}
        ]}));
        assert_eq!(own.iter().map(|m| m.kind).collect::<Vec<_>>(), [AnnotateKind::Draw, AnnotateKind::Draw, AnnotateKind::Circle]);
        assert_eq!(own[1].lines[0].last(), Some(&(0.0, 0.0)), "a polygon is closed");
        // The circle has no place: it is left out, the rest is drawn.
        assert_eq!(m.len(), 3);
        assert_eq!((m[0].kind, m[0].lines.len(), m[0].width), (AnnotateKind::Draw, 2, Some(3.0)));
        assert_eq!((m[1].kind, m[1].lines[0].len()), (AnnotateKind::Draw, 3));
        assert_eq!((m[2].kind, m[2].size, m[2].label.as_deref()), (AnnotateKind::Text, Some(36.0), Some("You ask")));
        // The list can come as a string, and a single mark needs no list.
        assert_eq!(marks("draw", json!({"items": "[{\"kind\": \"circle\", \"x\": 1, \"y\": 2}]"})).len(), 1);
        assert_eq!(marks("draw", json!({"kind": "draw", "points": "1,2 3,4"}))[0].lines, vec![vec![(1.0, 2.0), (3.0, 4.0)]]);
        assert!(parse(&call("draw", json!({"items": []}))).is_err());
        // Half a picture, and the app draws the other half.
        let both = marks("draw", json!({"items": [
            {"kind": "draw", "points": [[500, 100], [300, 400]], "mirror": 500},
            {"kind": "circle", "x": 460, "y": 200, "radius": 8, "mirror": 500},
            {"kind": "circle", "x": 500, "y": 200, "radius": 90, "mirror": 500},
            {"kind": "draw", "points": [[400, 500], [600, 500]], "mirror": 500},
        ]}));
        assert_eq!(both.len(), 6, "what is alike on both sides already is drawn once");
        assert_eq!(both[1].lines, vec![vec![(500.0, 100.0), (700.0, 400.0)]]);
        assert_eq!(both[3].lines, vec![vec![(540.0, 200.0)]]);
        // A body, with the line around it, and areas that stay clear.
        let person = marks("draw", json!({"anchors": "x", "items": [
            {"kind": "circle", "x": 500, "y": 300, "radius": 40, "fill": "#FF9500"},
            {"kind": "circle", "x": 490, "y": 295, "radius": 4, "fill": "#111111"},
            {"kind": "body", "limbs": [[[500, 370, 60], [500, 500, 60]], [[480, 370, 20], [400, 300, 16]]], "mirror": 500, "color": "#111111"},
        ]}));
        assert_eq!(person.len(), 3);
        assert!(person[2].body && person[2].lines.len() == 1 && person[2].lines[0].iter().any(|p| p.0 > 600.0));
        // A flood of items is cut, and the model hears of it.
        let many = json!({"items": (0..900).map(|i| json!({"kind": "circle", "x": i, "y": 1})).collect::<Vec<_>>()});
        match parse(&call("draw", many)).unwrap().action {
            Action::Annotate { marks, left_out, .. } => assert!(marks.len() == 200 && left_out[0].contains("after item 200"), "{left_out:?}"),
            other => panic!("{other:?}"),
        }
        // The cords of one side, where the rest is alike on both.
        let round = |r: i32| json!({"kind": "draw", "path": format!("M 500 100 Q {r} 100 {r} 300"), "mirror": 500});
        let cord = |x: i32, to: i32| json!({"kind": "draw", "points": [[x, 300], [to, 500]]});
        let flag = json!({"kind": "draw", "points": [[600, 500], [700, 480], [650, 460]]});
        assert_eq!(marks("draw", json!({"items": [round(200), round(300), cord(250, 450), flag]})).len(), 7);
        assert_eq!(marks("draw", json!({"items": [round(200), round(300), cord(250, 450), cord(752, 548)]})).len(), 6);
        assert_eq!(marks("draw", json!({"items": [round(200), cord(250, 450)]})).len(), 3, "one is not enough to say so");
        // The model is told what was left out, and why.
        match parse(&call("draw", json!({"items": [{"kind": "circle", "x": 1, "y": 2}, {"kind": "box", "x": 1, "x2": 9, "y": 2}]}))).unwrap().action {
            Action::Annotate { marks, left_out, .. } => {
                assert_eq!(marks.len(), 1);
                assert!(left_out[0].starts_with("item 2") && left_out[0].contains("y2"), "{left_out:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn parses_bigger() {
        let style = |v: Value| match parse(&call("set_overlay_style", v)).unwrap().action {
            Action::SetOverlayStyle { size, .. } => size,
            other => panic!("{other:?}"),
        };
        assert_eq!(style(json!({"text_size": "bigger"})), Some(TextSize::Times(1.5)));
        assert_eq!(style(json!({"text_size": "36"})), Some(TextSize::Points(36.0)));
        assert_eq!(style(json!({"text_size": 36})), Some(TextSize::Points(36.0)));
        assert_eq!(style(json!({"text_size": "normal"})), Some(TextSize::Points(20.0)));
        assert_eq!(style(json!({"text": "#fff"})), None);
        assert_eq!(
            parse(&call("change_overlay", json!({"id": 3, "scale": 2, "x": 10, "y": 20}))).unwrap().action,
            Action::ChangeOverlay { id: Some(3), scale: Some(2.0), to: Some((10.0, 20.0)), color: None, text: None }
        );
        assert_eq!(parse(&call("clear_overlay", json!({}))).unwrap().action, Action::ClearOverlay { id: None });
        assert_eq!(
            parse(&call("say", json!({"text": "Hi", "x": 5, "y": 6, "size": 40}))).unwrap().action,
            Action::Say { text: "Hi".into(), at: Some((5.0, 6.0)), size: Some(40.0) }
        );
    }

    #[test]
    fn rejects_unknown_and_missing() {
        assert!(parse(&call("teleport", json!({}))).is_err());
        assert!(parse(&call("click", json!({"x": 1}))).is_err());
    }

    #[test]
    fn parses_reflex() {
        let spec = ReflexSpec {
            target: [0x4f, 0x9c, 0xff],
            tolerance: 30,
            region: None,
            min_size: 8,
            action: ReflexAction::DoubleClick,
            seconds: crate::reflex::MAX_SECONDS,
            max_hits: Some(5),
            stop_when_absent_seconds: Some(1.5),
        };
        // Non-numbers in the region array are rejected.
        assert!(parse(&call("reflex", json!({"target": "#4f9cff", "region": [10, 20, 300, "200"]}))).is_err());
        let p = parse(&call(
            "reflex",
            json!({"target": "#4F9CFF", "tolerance": 30, "region": [10, 20, 300, 200], "min_size": 8,
                   "action": "double_click", "seconds": 500, "max_hits": 5, "stop_when_absent_seconds": 1.5}),
        ))
        .unwrap();
        assert_eq!(p.action, Action::Reflex(ReflexSpec { region: Some((10.0, 20.0, 300.0, 200.0)), ..spec }));
        assert!(p.action.is_input());

        // Defaults; object regions; move is not click-sensitive input.
        let p = parse(&call("reflex", json!({"color": "4af", "action": "move", "region": {"x": 1, "y": 2, "w": 3, "h": 4}}))).unwrap();
        match &p.action {
            Action::Reflex(s) => {
                assert_eq!(s.target, [0x44, 0xaa, 0xff]);
                assert_eq!((s.tolerance, s.min_size, s.seconds), (40, 6, 30.0));
                assert_eq!(s.region, Some((1.0, 2.0, 3.0, 4.0)));
                assert_eq!((s.max_hits, s.stop_when_absent_seconds), (None, None));
            }
            other => panic!("{other:?}"),
        }
        assert!(!p.action.is_input());
        assert!(p.action.describe().starts_with("Reflex: move to #44aaff"));

        assert!(parse(&call("reflex", json!({}))).is_err());
        assert!(parse(&call("reflex", json!({"target": "blue"}))).is_err());
        assert!(parse(&call("reflex", json!({"target": "#fff", "action": "drag"}))).is_err());
        assert!(parse(&call("reflex", json!({"target": "#fff", "region": [0, 0, 0, 10]}))).is_err());
    }

    #[test]
    fn every_spec_has_object_schema() {
        for s in specs() {
            assert_eq!(s.parameters["type"], "object", "{}", s.name);
        }
    }
}
