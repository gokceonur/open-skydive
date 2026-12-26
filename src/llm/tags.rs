//! Incremental parser for text-embedded tool calls and reasoning.
//!
//! Handles Hermes `<tool_call>{json}</tool_call>`, `<think>..</think>`
//! reasoning blocks, and (at the end of a stream) bare JSON objects or
//! fenced ```json blocks that look like tool calls. Text is emitted as soon
//! as it cannot be the start of a tag, so the UI streams smoothly.

use super::ToolCall;
use serde_json::Value;

pub enum TagEvent {
    Text(String),
    Thinking(String),
    Call(ToolCall),
}

#[derive(PartialEq)]
enum Mode {
    Text,
    ToolCall,
    Think,
}

const OPEN_CALL: &str = "<tool_call>";
const CLOSE_CALL: &str = "</tool_call>";
const OPEN_THINK: &str = "<think>";
const CLOSE_THINK: &str = "</think>";

pub struct TagParser {
    buf: String,
    mode: Mode,
    counter: usize,
    /// All visible text, for the end-of-stream JSON fallback.
    visible: String,
    emitted_calls: usize,
}

impl Default for TagParser {
    fn default() -> Self {
        Self::new()
    }
}

impl TagParser {
    pub fn new() -> Self {
        Self {
            buf: String::new(),
            mode: Mode::Text,
            counter: 0,
            visible: String::new(),
            emitted_calls: 0,
        }
    }

    pub fn feed(&mut self, delta: &str, out: &mut dyn FnMut(TagEvent)) {
        self.buf.push_str(delta);
        loop {
            match self.mode {
                Mode::Text => {
                    let call = self.buf.find(OPEN_CALL);
                    let think = self.buf.find(OPEN_THINK);
                    let next = match (call, think) {
                        (Some(a), Some(b)) => Some(if a < b { (a, Mode::ToolCall) } else { (b, Mode::Think) }),
                        (Some(a), None) => Some((a, Mode::ToolCall)),
                        (None, Some(b)) => Some((b, Mode::Think)),
                        (None, None) => None,
                    };
                    match next {
                        Some((pos, mode)) => {
                            let before: String = self.buf[..pos].to_string();
                            self.emit_text(before, out);
                            let tag_len = if mode == Mode::ToolCall { OPEN_CALL.len() } else { OPEN_THINK.len() };
                            self.buf.drain(..pos + tag_len);
                            self.mode = mode;
                        }
                        None => {
                            // Hold back a possible partial tag at the end.
                            let keep = partial_tag_suffix(&self.buf);
                            let cut = self.buf.len() - keep;
                            if cut > 0 {
                                let text: String = self.buf.drain(..cut).collect();
                                self.emit_text(text, out);
                            }
                            return;
                        }
                    }
                }
                Mode::ToolCall => match self.buf.find(CLOSE_CALL) {
                    Some(pos) => {
                        let body: String = self.buf[..pos].to_string();
                        self.buf.drain(..pos + CLOSE_CALL.len());
                        self.mode = Mode::Text;
                        for c in parse_calls(&body, &mut self.counter) {
                            self.emitted_calls += 1;
                            out(TagEvent::Call(c));
                        }
                    }
                    None => return,
                },
                Mode::Think => match self.buf.find(CLOSE_THINK) {
                    Some(pos) => {
                        let body: String = self.buf[..pos].to_string();
                        self.buf.drain(..pos + CLOSE_THINK.len());
                        self.mode = Mode::Text;
                        if !body.trim().is_empty() {
                            out(TagEvent::Thinking(body));
                        }
                    }
                    None => {
                        // Stream reasoning out as it comes, keeping a
                        // possible partial closing tag.
                        let keep = partial_suffix_of(&self.buf, CLOSE_THINK);
                        let cut = self.buf.len() - keep;
                        if cut > 0 {
                            let t: String = self.buf.drain(..cut).collect();
                            out(TagEvent::Thinking(t));
                        }
                        return;
                    }
                },
            }
        }
    }

    /// Flush at end of stream. An unterminated `<tool_call>` is still parsed,
    /// and if the model produced no calls at all, JSON in the visible text
    /// that looks like a call is accepted.
    pub fn finish(&mut self, out: &mut dyn FnMut(TagEvent)) {
        let rest = std::mem::take(&mut self.buf);
        match self.mode {
            Mode::ToolCall => {
                for c in parse_calls(&rest, &mut self.counter) {
                    self.emitted_calls += 1;
                    out(TagEvent::Call(c));
                }
            }
            Mode::Think => {
                if !rest.trim().is_empty() {
                    out(TagEvent::Thinking(rest));
                }
            }
            Mode::Text => self.emit_text(rest, out),
        }
        self.mode = Mode::Text;
        if self.emitted_calls == 0 {
            let visible = std::mem::take(&mut self.visible);
            for c in fallback_calls(&visible, &mut self.counter) {
                self.emitted_calls += 1;
                out(TagEvent::Call(c));
            }
        }
    }

    fn emit_text(&mut self, text: String, out: &mut dyn FnMut(TagEvent)) {
        if text.is_empty() {
            return;
        }
        self.visible.push_str(&text);
        out(TagEvent::Text(text));
    }
}

fn partial_suffix_of(buf: &str, tag: &str) -> usize {
    for len in (1..tag.len()).rev() {
        if buf.len() >= len && buf.is_char_boundary(buf.len() - len) && tag.starts_with(&buf[buf.len() - len..]) {
            return len;
        }
    }
    0
}

fn partial_tag_suffix(buf: &str) -> usize {
    partial_suffix_of(buf, OPEN_CALL).max(partial_suffix_of(buf, OPEN_THINK))
}

/// Parse the inside of a `<tool_call>` block: one JSON object, several, or
/// a JSON array.
fn parse_calls(body: &str, counter: &mut usize) -> Vec<ToolCall> {
    let body = strip_fence(body.trim());
    let mut out = Vec::new();
    if let Ok(v) = serde_json::from_str::<Value>(body) {
        collect_calls(&v, counter, &mut out);
        return out;
    }
    for v in json_objects(body) {
        collect_calls(&v, counter, &mut out);
    }
    if out.is_empty()
        && let Some((name, args)) = loose_call(body)
    {
        *counter += 1;
        out.push(ToolCall { id: format!("call_{}", *counter), name, args });
    }
    if out.is_empty() && !body.is_empty() {
        // Passed on rather than dropped: the model is told it could not be
        // read and how to write it, instead of the task ending quietly.
        log::warn!("could not parse tool call: {}", body.chars().take(300).collect::<String>());
        *counter += 1;
        out.push(ToolCall {
            id: format!("call_{}", *counter),
            name: UNREADABLE.into(),
            args: serde_json::json!({ "raw": body.chars().take(300).collect::<String>() }),
        });
    }
    out
}

/// The name given to a tool call that could not be read.
pub const UNREADABLE: &str = "unreadable_tool_call";

/// Calls written in other shapes some models use inside `<tool_call>`:
/// * `click({"x": 1, "y": 2})` or `click {"x": 1}`: a name, then its
///   arguments as one JSON object;
/// * GLM's own format: the name, then `<arg_key>x</arg_key>
///   <arg_value>1</arg_value>` pairs (values that read as JSON are taken as
///   JSON, the rest as text).
fn loose_call(body: &str) -> Option<(String, Value)> {
    let name_len = body
        .char_indices()
        .find(|&(_, c)| !(c.is_ascii_alphanumeric() || c == '_'))
        .map_or(body.len(), |(i, _)| i);
    let name = &body[..name_len];
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let rest = &body[name_len..];
    if rest.contains("<arg_key>") {
        let mut args = serde_json::Map::new();
        for part in rest.split("<arg_key>").skip(1) {
            // `<arg_key>summary":"Done."}</arg_value>`: the key ran into a
            // JSON-style value.
            let (key, after) = match part.split_once("</arg_key>") {
                Some(kv) => kv,
                None => {
                    let (k, v) = part.split_once("\":")?;
                    let v = v.trim().trim_end_matches("</arg_value>").trim_end_matches('}').trim();
                    let v = v.strip_prefix('"').unwrap_or(v);
                    let v = v.strip_suffix('"').unwrap_or(v);
                    // More JSON or another call inside: too garbled to guess.
                    if v.contains(['{', '[']) || v.contains("<tool_call>") {
                        return None;
                    }
                    (k, v)
                }
            };
            let key = key.trim();
            // The opening <arg_value> is sometimes left out.
            let after = after.trim_start();
            let after = after.strip_prefix("<arg_value>").unwrap_or(after);
            let value = after.split("</arg_value>").next().unwrap_or(after).trim();
            if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return None; // garbled
            }
            args.insert(key.to_string(), json_or_text(value));
        }
        return Some((name.to_string(), Value::Object(args)));
    }
    let rest = rest.trim_start();
    if rest.starts_with('(') || rest.starts_with('{') {
        let args = json_objects(rest).into_iter().next().filter(Value::is_object)?;
        return Some((name.to_string(), args));
    }
    attributes(rest).map(|args| (name.to_string(), args))
}

/// `dy="-10" x="320"`: arguments written like XML attributes. Every word
/// must be a `key="value"` pair, else `None`.
fn attributes(text: &str) -> Option<Value> {
    let text = text.trim();
    let text = text.strip_suffix("</arg_value>").or_else(|| text.strip_suffix("/>")).unwrap_or(text).trim();
    let mut args = serde_json::Map::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (key, after) = rest.split_once('=')?;
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return None;
        }
        let after = after.trim_start().strip_prefix('"')?;
        let (value, after) = after.split_once('"')?;
        args.insert(key.to_string(), json_or_text(value));
        rest = after.trim_start();
    }
    (!args.is_empty()).then_some(Value::Object(args))
}

/// `120` → 120, `true` → true, `"Save"` → "Save", `Save` → "Save".
fn json_or_text(v: &str) -> Value {
    serde_json::from_str::<Value>(v).unwrap_or_else(|_| Value::String(v.to_string()))
}

fn collect_calls(v: &Value, counter: &mut usize, out: &mut Vec<ToolCall>) {
    match v {
        Value::Array(items) => {
            for i in items {
                collect_calls(i, counter, out);
            }
        }
        Value::Object(map) => {
            if let Some(actions) = map.get("actions").or_else(|| map.get("tool_calls")) {
                collect_calls(actions, counter, out);
                return;
            }
            if let Some(f) = map.get("function") {
                // OpenAI-shaped object inside text.
                collect_calls(f, counter, out);
                return;
            }
            let name = map
                .get("name")
                .or_else(|| map.get("tool"))
                .or_else(|| map.get("action"))
                .and_then(|n| n.as_str());
            if let Some(name) = name {
                let mut args = map
                    .get("arguments")
                    .or_else(|| map.get("args"))
                    .or_else(|| map.get("parameters"))
                    .or_else(|| map.get("input"))
                    .cloned()
                    .unwrap_or(Value::Object(Default::default()));
                if let Value::String(s) = &args {
                    args = serde_json::from_str(s).unwrap_or(Value::Object(Default::default()));
                }
                *counter += 1;
                out.push(ToolCall {
                    id: format!("call_{}", *counter),
                    name: name.to_string(),
                    args,
                });
            }
        }
        _ => {}
    }
}

fn strip_fence(s: &str) -> &str {
    let s = s.trim();
    let s = s
        .strip_prefix("```json")
        .or_else(|| s.strip_prefix("```"))
        .unwrap_or(s);
    s.strip_suffix("```").unwrap_or(s).trim()
}

/// Find top-level `{...}` objects in free text.
fn json_objects(text: &str) -> Vec<Value> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let mut depth = 0i32;
            let mut in_str = false;
            let mut esc = false;
            let mut end = None;
            for (j, &b) in bytes.iter().enumerate().skip(i) {
                if in_str {
                    if esc {
                        esc = false;
                    } else if b == b'\\' {
                        esc = true;
                    } else if b == b'"' {
                        in_str = false;
                    }
                    continue;
                }
                match b {
                    b'"' => in_str = true,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(j);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(e) = end
                && let Ok(v) = serde_json::from_str::<Value>(&text[i..=e]) {
                    out.push(v);
                    i = e + 1;
                    continue;
                }
        }
        i += 1;
    }
    out
}

fn fallback_calls(text: &str, counter: &mut usize) -> Vec<ToolCall> {
    if !text.contains('{') {
        return Vec::new();
    }
    let mut out = Vec::new();
    for v in json_objects(text) {
        let looks_like_call = v.get("name").is_some() && (v.get("arguments").is_some() || v.get("args").is_some())
            || v.get("actions").is_some()
            || v.get("tool").is_some();
        if looks_like_call {
            collect_calls(&v, counter, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod loose_tests {
    use super::*;
    use serde_json::json;

    fn calls(body: &str) -> Vec<ToolCall> {
        parse_calls(body, &mut 0)
    }

    /// From a benchmark run with GLM-5.4: a function-call shape with a
    /// stray closing tag from GLM's own format.
    #[test]
    fn reads_a_name_with_its_arguments_in_brackets() {
        let c = calls(r#"click({"x": 463, "y": 246, "target": "Continue"})</arg_value>"#);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, "click");
        assert_eq!(c[0].args, json!({"x": 463, "y": 246, "target": "Continue"}));
        assert_eq!(calls(r#"type_text {"text": "hi"}"#)[0].args, json!({"text": "hi"}));
    }

    #[test]
    fn reads_glm_arg_key_and_arg_value_pairs() {
        let c = calls("click\n<arg_key>x</arg_key>\n<arg_value>120</arg_value>\n<arg_key>target</arg_key>\n<arg_value>Save</arg_value>\n");
        assert_eq!(c[0].name, "click");
        assert_eq!(c[0].args, json!({"x": 120, "target": "Save"}));
        // A last value without its closing tag still counts.
        let c = calls("type_text\n<arg_key>text</arg_key>\n<arg_value>Ada Lovelace");
        assert_eq!(c[0].args, json!({"text": "Ada Lovelace"}));
    }

    /// More shapes from the same benchmark run.
    #[test]
    fn reads_attribute_style_and_glm_pairs_missing_a_tag() {
        let c = calls(r#"scroll dy="-10" x="320" y="400"</arg_value>"#);
        assert_eq!((c[0].name.as_str(), &c[0].args), ("scroll", &json!({"dy": -10, "x": 320, "y": 400})));
        let c = calls(r#"drag x1="329" x2="848" y1="322" y2="358"/>"#);
        assert_eq!(c[0].args, json!({"x1": 329, "x2": 848, "y1": 322, "y2": 358}));
        let c = calls(r#"click<arg_key>target</arg_key> "Appearance tab"</arg_value><arg_key>x</arg_key> 412</arg_value><arg_key>y</arg_key> 215</arg_value>"#);
        assert_eq!(c[0].args, json!({"target": "Appearance tab", "x": 412, "y": 215}));
    }

    #[test]
    fn reads_a_key_that_ran_into_its_value() {
        let c = calls(r#"done<arg_key>summary":"Clicked + four times so the counter reads 4."}</arg_value>"#);
        assert_eq!(c[0].name, "done");
        assert_eq!(c[0].args, json!({"summary": "Clicked + four times so the counter reads 4."}));
        let c = calls(r#"done<arg_key>summary":"Typed "Lunch at noon?" and sent it.</arg_value>"#);
        assert_eq!(c[0].args, json!({"summary": "Typed \"Lunch at noon?\" and sent it."}));
    }

    #[test]
    fn garbled_calls_are_passed_on_as_unreadable() {
        for body in [
            r#"click<arg_key>target":"+"},{"x":373,"y":219}]<tool_call>click<arg_key>target":"+"}"#,
            r#"click(target":"Code field", x":415, "y":275)</arg_value>"#,
            "scroll down a bit",
        ] {
            let c = calls(body);
            assert_eq!(c.len(), 1, "{body}");
            assert_eq!(c[0].name, UNREADABLE, "{body}");
        }
    }

    #[test]
    fn an_unreadable_call_is_passed_on_not_dropped() {
        let c = calls("click here please");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].name, UNREADABLE);
        assert_eq!(c[0].args["raw"], "click here please");
        assert!(calls("").is_empty());
    }

    #[test]
    fn the_usual_json_shape_is_unchanged() {
        let c = calls(r#"{"name": "scroll", "arguments": {"dy": -3}}"#);
        assert_eq!((c[0].name.as_str(), &c[0].args), ("scroll", &json!({"dy": -3})));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(chunks: &[&str]) -> (String, String, Vec<ToolCall>) {
        let mut p = TagParser::new();
        let (mut text, mut think, mut calls) = (String::new(), String::new(), Vec::new());
        let mut sink = |e: TagEvent| match e {
            TagEvent::Text(t) => text.push_str(&t),
            TagEvent::Thinking(t) => think.push_str(&t),
            TagEvent::Call(c) => calls.push(c),
        };
        for c in chunks {
            p.feed(c, &mut sink);
        }
        p.finish(&mut sink);
        (text, think, calls)
    }

    #[test]
    fn parses_split_hermes_tags() {
        let (text, _, calls) = run(&[
            "Opening Safari. <tool",
            "_call>\n{\"name\": \"open_app\", \"argu",
            "ments\": {\"name\": \"Safari\"}}\n</tool_c",
            "all> done",
        ]);
        assert_eq!(text, "Opening Safari.  done");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "open_app");
        assert_eq!(calls[0].args, json!({"name": "Safari"}));
    }

    #[test]
    fn emits_calls_incrementally() {
        let mut p = TagParser::new();
        let mut n = 0;
        p.feed("<tool_call>{\"name\":\"a\",\"arguments\":{}}</tool_call>", &mut |e| {
            if matches!(e, TagEvent::Call(_)) {
                n += 1
            }
        });
        assert_eq!(n, 1, "call must be emitted before the stream ends");
    }

    #[test]
    fn separates_thinking() {
        let (text, think, calls) = run(&["<think>the button is", " top-left</think>Clicking."]);
        assert_eq!(text, "Clicking.");
        assert_eq!(think, "the button is top-left");
        assert!(calls.is_empty());
    }

    #[test]
    fn fallback_json_in_text() {
        let (_, _, calls) = run(&["Sure: ```json\n{\"actions\": [{\"tool\": \"click\", \"args\": {\"x\": 5, \"y\": 6}}]}\n```"]);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "click");
        assert_eq!(calls[0].args, json!({"x": 5, "y": 6}));
    }

    #[test]
    fn plain_text_has_no_calls() {
        let (text, _, calls) = run(&["The answer is {not json} 42 < 50."]);
        assert!(calls.is_empty());
        assert_eq!(text, "The answer is {not json} 42 < 50.");
    }

    #[test]
    fn string_arguments_are_decoded() {
        let (_, _, calls) = run(&["<tool_call>{\"name\":\"key\",\"arguments\":\"{\\\"combo\\\":\\\"enter\\\"}\"}</tool_call>"]);
        assert_eq!(calls[0].args, json!({"combo": "enter"}));
    }
}
