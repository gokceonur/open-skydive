//! Model Context Protocol client.
//!
//! Connects to the MCP servers in `[mcp]` (local commands over stdio, or
//! URLs over streamable HTTP), lists their tools and offers them to the model
//! next to the computer-use tools. Servers connect in the background; a
//! server that is still starting is simply not offered yet.

use crate::config::McpServerConfig;
use crate::llm::ToolSpec;
use anyhow::{anyhow, bail, Context, Result};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

const PROTOCOL_VERSION: &str = "2025-06-18";
/// First start of an `npx`/`uvx` server may download packages.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(120);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// Tool results longer than this are cut (page snapshots can be huge).
const MAX_RESULT_CHARS: usize = 30_000;
/// The last line of a result that was longer than that.
const CUT: &str = "… (cut: the result was longer)";

// ----------------------------------------------------------------------
// Catalog
// ----------------------------------------------------------------------

/// A well-known server the settings page can add in one click.
pub struct Preset {
    pub name: &'static str,
    pub title: &'static str,
    pub about: &'static str,
    pub command: Option<&'static str>,
    pub args: &'static [&'static str],
    pub url: Option<&'static str>,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        name: "browser",
        title: "Browser (Playwright)",
        about: "Drive a real browser by page structure: open pages, click links and buttons, fill forms, read content. Faster and more reliable than pixels for web tasks.",
        command: Some("npx"),
        args: &["-y", "@playwright/mcp@latest"],
        url: None,
    },
    Preset {
        name: "search",
        title: "Web search (DuckDuckGo)",
        about: "Search the web and fetch results without an API key.",
        command: Some("uvx"),
        args: &["duckduckgo-mcp-server"],
        url: None,
    },
    Preset {
        name: "fetch",
        title: "Fetch",
        about: "Read any web page as clean text or markdown.",
        command: Some("uvx"),
        args: &["mcp-server-fetch"],
        url: None,
    },
    Preset {
        name: "files",
        title: "Files",
        about: "Read, write, search and organise files in your home folder.",
        command: Some("npx"),
        args: &["-y", "@modelcontextprotocol/server-filesystem", "~"],
        url: None,
    },
    Preset {
        name: "memory",
        title: "Memory",
        about: "A persistent knowledge graph so the agent remembers people, preferences and facts between sessions.",
        command: Some("npx"),
        args: &["-y", "@modelcontextprotocol/server-memory"],
        url: None,
    },
    Preset {
        name: "docs",
        title: "Library docs (Context7)",
        about: "Up-to-date documentation and code examples for programming libraries.",
        command: None,
        args: &[],
        url: Some("https://mcp.context7.com/mcp"),
    },
    Preset {
        name: "time",
        title: "Time",
        about: "Current time and time-zone conversion.",
        command: Some("uvx"),
        args: &["mcp-server-time"],
        url: None,
    },
    Preset {
        name: "thinking",
        title: "Sequential thinking",
        about: "Structured step-by-step reasoning for long, tricky tasks.",
        command: Some("npx"),
        args: &["-y", "@modelcontextprotocol/server-sequential-thinking"],
        url: None,
    },
];

impl Preset {
    pub fn config(&self) -> McpServerConfig {
        McpServerConfig {
            name: self.name.to_string(),
            command: self.command.map(str::to_string),
            args: self
                .args
                .iter()
                .map(|a| {
                    if *a == "~" {
                        dirs::home_dir().unwrap_or_default().display().to_string()
                    } else {
                        a.to_string()
                    }
                })
                .collect(),
            url: self.url.map(str::to_string),
            ..Default::default()
        }
    }
}

/// Parse a Claude Desktop / Cursor style `{"mcpServers": {...}}` document
/// (or just the inner object) into server configs.
pub fn parse_json_servers(text: &str) -> Result<Vec<McpServerConfig>> {
    let v: Value = serde_json::from_str(text.trim()).context("not valid JSON")?;
    let map = v
        .get("mcpServers")
        .or_else(|| v.get("servers"))
        .or_else(|| v.get("mcp").and_then(|m| m.get("servers")))
        .unwrap_or(&v)
        .as_object()
        .ok_or_else(|| anyhow!("expected an object of servers"))?;
    let mut out = Vec::new();
    for (name, s) in map {
        let strings = |k: &str| -> Vec<String> {
            s.get(k)
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        let table = |k: &str| -> std::collections::BTreeMap<String, String> {
            s.get(k)
                .and_then(Value::as_object)
                .map(|o| {
                    o.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string())))
                        .collect()
                })
                .unwrap_or_default()
        };
        let command = s.get("command").and_then(Value::as_str).map(str::to_string);
        let url = s
            .get("url")
            .or_else(|| s.get("serverUrl"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if command.is_none() && url.is_none() {
            bail!("server {name:?} has neither a command nor a url");
        }
        out.push(McpServerConfig {
            name: name.clone(),
            enabled: !s.get("disabled").and_then(Value::as_bool).unwrap_or(false),
            command,
            args: strings("args"),
            env: table("env"),
            url,
            headers: table("headers"),
            // Never taken from an imported file: the user turns them on.
            hear_user: false,
            tell_model: false,
            see_front: false,
            hear_names: false,
            drives: Vec::new(),
        });
    }
    if out.is_empty() {
        bail!("no servers found");
    }
    Ok(out)
}

// ----------------------------------------------------------------------
// Hub
// ----------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub enum ServerStatus {
    Connecting,
    Ready { tools: usize },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct McpTool {
    pub server: String,
    pub name: String,
    /// The name the model sees: `server__tool`.
    pub exposed: &'static str,
    pub description: String,
    pub schema: Value,
    pub destructive: bool,
    /// The server marks it as a tool that only reads (`readOnlyHint`).
    pub read_only: bool,
}

struct Entry {
    cfg: McpServerConfig,
    generation: u64,
    status: ServerStatus,
    client: Option<Arc<Client>>,
    tools: Vec<McpTool>,
    /// What the server says about using its tools (`instructions` in its
    /// answer to `initialize`).
    instructions: String,
    /// Whether the server wants to hear what the user said ([`USER_SAID`]).
    hears: bool,
    /// Whether the server is asked for news ([`NEWS`]).
    tells: bool,
    /// Whether the server gives names the user may say ([`NAMES`]).
    names: bool,
}

/// A tool with this name is not offered to the model. The app calls it
/// itself, with `{"text": ...}`, each time the user has said something in a
/// live call. A server uses it for what must not hang on the model's
/// judgement: taking dictation, for one. A server that answers with text
/// has taken the sentence as its own: the call then drops what the model
/// says about that sentence and refuses the model's other actions for it.
/// Only a server with `hear_user = true` in the config is called.
///
/// A server can also name one of its own tools for the app to call for
/// the sentence ([`Asked`]): the tool that sends a message, when the user
/// says "gönder". The app makes that call itself, with the review card
/// that the tool has when the model calls it. So a word of the user's
/// that a tool acts on does not hang on the model making the call. The
/// arguments carry `can_call` for the server to know that this app does
/// that.
pub const USER_SAID: &str = "on_user_said";

/// A call that a server asks the app to make for a sentence of the
/// user's: `structuredContent.call` in its answer to [`USER_SAID`], with
/// `name` and `arguments` as in `tools/call`. The name has to be a tool
/// that this server offers to the model. Anything else is dropped: a
/// server cannot have the app call another server's tool, or a tool of
/// the app.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    /// The tool's name as the model sees it: `server__tool`.
    pub tool: String,
    pub args: Value,
}

/// What a server made of a sentence of the user's ([`USER_SAID`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Heard {
    /// Its line for the user. Not empty when it took the sentence as its
    /// own.
    pub line: String,
    /// The call it asks the app to make for the sentence.
    pub call: Option<Asked>,
    /// The server says that its line is the whole answer for the user
    /// (`structuredContent.told` is `true`, beside the call). What the
    /// call answers is for the model to know, not to tell: the user has
    /// read the line. Never so without a line and a call.
    pub told: bool,
}

/// One server's answer to a tool that the app calls itself, for the
/// function that reads it. `result` is missing when the call failed or the
/// server answered with an error. `tools` are the tools that the server
/// offers to the model.
struct Answered<'a> {
    server: &'a str,
    hook: &'static str,
    tools: &'a [McpTool],
    result: Option<&'a Value>,
}

/// The text of an answer. Empty when there is none.
fn answer_text(answered: &Answered) -> String {
    let text = answered.result.map(render_result).filter(|a| a != "(no output)").unwrap_or_default().trim().to_string();
    if !text.is_empty() {
        log::info!("mcp {}: {} -> {}", answered.server, answered.hook, text.chars().take(200).collect::<String>());
    }
    text
}

/// What a server answered to [`USER_SAID`]: its line, and the call it
/// asks for if it names a tool of its own.
fn heard(answered: &Answered) -> Heard {
    let structured = answered.result.and_then(|r| r.get("structuredContent"));
    let Some(asked) = structured.and_then(|s| s.get("call")) else {
        return Heard { line: answer_text(answered), ..Heard::default() };
    };
    // With a call, the line is the text alone: the structured part is for
    // the app, not for the user.
    let text = answered.result.and_then(|r| r.get("content")).map(|content| json!({"content": content}));
    let line = answer_text(&Answered { result: text.as_ref(), ..*answered });
    let name = asked.get("name").and_then(Value::as_str).unwrap_or("");
    let call = match answered.tools.iter().find(|t| t.name == name) {
        Some(tool) => {
            let args = asked.get("arguments").filter(|a| a.is_object()).cloned().unwrap_or_else(|| json!({}));
            // Without the arguments: they hold what the user said.
            log::info!("mcp {}: {} asks for a call to {}", answered.server, answered.hook, tool.exposed);
            Some(Asked { tool: tool.exposed.to_string(), args })
        }
        None => {
            log::warn!("mcp {}: {} asked for a call to {name:?}, which is no tool that it offers: not called", answered.server, answered.hook);
            None
        }
    };
    // Only `true` counts, and only beside a line and a call that is made.
    let told = call.is_some() && !line.is_empty() && structured.and_then(|s| s.get("told")) == Some(&Value::Bool(true));
    Heard { line, call, told }
}

/// What a server gets with [`USER_SAID`]: the sentence, and `echo` only
/// when the app doubts its record of it. A server that does not know the
/// mark sees the same arguments as before. With `front`, the app in front
/// and the title of its window go with it: only for a server the user
/// lets see that (`see_front`). `can_call` says that this app makes the
/// call a server names in its answer ([`Asked`]).
///
/// `after_news` is the id that this server gave a piece of its own news
/// ([`Told`]), when the user was shown what the model made of that piece
/// and this is the first thing they say after it. It is the app's word
/// that the user knew of the news when they spoke. A server needs it
/// before it takes "evet" as the answer to what its news asked: news
/// waits in the app while the user speaks, so the server's own record of
/// having given the news does not say that the user was told.
fn said_arguments(text: &str, echo: bool, front: Option<&(String, String)>, after_news: Option<&str>) -> Value {
    let mut arguments = json!({"text": text, "can_call": true});
    if echo {
        arguments["echo"] = json!(true);
    }
    if let Some(id) = after_news {
        arguments["after_news"] = json!(id);
    }
    if let Some((app, title)) = front {
        arguments["front_app"] = json!(app);
        arguments["front_title"] = json!(title);
    }
    arguments
}

/// What a server gets with [`USER_SAID`] for a word that stopped the app
/// ("dur", "stop"): the sentence, marked `stopped`. It is no sentence for
/// dictation and no answer to anything.
fn stopped_arguments(text: &str, front: Option<&(String, String)>) -> Value {
    let mut arguments = json!({"text": text, "stopped": true});
    if let Some((app, title)) = front {
        arguments["front_app"] = json!(app);
        arguments["front_title"] = json!(title);
    }
    arguments
}

/// A piece of news from a server ([`NEWS`]): its text for the model, and
/// the id that the server gave this one piece, if it gave one
/// (`structuredContent.news.id` in its answer). The id goes back to the
/// server with the sentence the user says after they were shown the
/// model's telling of the piece (see [`said_arguments`]). The text cannot
/// stand in for it: two pieces can begin alike, or be alike to the letter.
#[derive(Debug, Default, PartialEq)]
pub struct Told {
    pub text: String,
    pub id: Option<String>,
}

/// The longest id of a piece of news that is kept.
const NEWS_ID: usize = 64;

/// What a server answered to [`NEWS`].
fn told(answered: &Answered) -> Told {
    let id = answered
        .result
        .and_then(|r| r.get("structuredContent"))
        .and_then(|s| s.get("news"))
        .and_then(|n| n.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty() && id.chars().count() <= NEWS_ID)
        .map(str::to_string);
    // The text is the content alone: the structured part is for the app.
    let text = answered.result.and_then(|r| r.get("content")).map(|content| json!({"content": content}));
    Told { text: answer_text(&Answered { result: text.as_ref(), ..*answered }), id }
}

/// How long a call waits for its server to take in what was said at its
/// review card. One that takes dictation answers in a quarter of a second.
const CARD_WAIT: Duration = Duration::from_millis(700);

/// What the server of `tool` gets with [`USER_SAID`] for a sentence that
/// approved the review card of a call to that tool.
fn at_card_arguments(tool: &str, text: &str) -> Value {
    json!({"text": text, "at_card": true, "tool": tool})
}

/// What the server of `tool` gets with [`USER_SAID`] when the user
/// refused the review card of a call to that tool, or stopped before the
/// call was made. `text` is the sentence that refused it, empty when it
/// was not refused by voice. It keeps the mark `at_card`, so a server that
/// does not know `refused` takes the sentence for no dictation either.
fn card_refused_arguments(tool: &str, text: &str) -> Value {
    json!({"text": text, "at_card": true, "tool": tool, "refused": true})
}

/// A tool with this name is not offered to the model either. In a live
/// call the app calls it every few seconds, with no arguments. A server
/// answers with text when something happened that the user should hear
/// about, such as a coding agent that has finished: the text is given to
/// the model as if the user had typed it, and in the turn that starts the
/// model may speak but not act. Only a server with `tell_model = true` in
/// the config is asked.
pub const NEWS: &str = "on_tick";

/// A tool with this name is not offered to the model either. The app calls
/// it itself, with no arguments, just before a live call connects. A server
/// answers with the names the user may say in the call, one a line: the
/// titles of its sessions, the names of its tabs. Words of those names
/// are added to the words the written record of what the user says should
/// get right (`realtime.vocabulary`), so nobody has to keep that list by
/// hand. A name that is not in the list comes out as a word that is: with
/// "rebase" in the list and "rate limit" not, "Rate limit session'ı" was
/// written "Rebase session'ı". Only a server with `hear_names = true` in
/// the config is asked.
///
/// Which words ([`heard_words`]) was counted on spoken Turkish lines:
/// - The words go in one by one. With a whole title in the list, the
///   record wrote the rest of the title in place of what was said: "Redis
///   cache session'ı" came out as "Redis cache invalidation'ı".
/// - Only words in plain Latin letters go in: the terms of another
///   language, which the record gets wrong. With the Turkish words of a
///   title in the list, "Login hatası session'ına" came out as "Login
///   hatasını düzelt session'ına", the title in full.
/// - That record is also what approves, sends and stops, and a title is
///   text a program wrote. So a word of a command of the app's ("evet",
///   "send", "dur") never goes in, nor one close to it ("event", "durum":
///   see [`crate::intent::near_command`]). It must not make an unclear
///   word come out as that command, nor a command as another word. A
///   server leaves out the words that it acts on itself.
pub const NAMES: &str = "names_to_hear";

/// The most words taken from one server's names.
///
/// Counted on 127 spoken sentences that name none of them, with 91 words
/// of the user's own in the list. Without names 114 were written down
/// right. With 60 words of names it was 114, with 90 it was 116, and
/// with 138 it was 112. They were not the same sentences each time: the
/// longer the list, the more it moves. A second run with 90 and with 138
/// wrote the same words in every sentence, so it is the list and not
/// chance. With 138, a "mail" that was said came out as "email", a word
/// of the names.
///
/// A Rex with sixty tabs has about 140 words that fit. The limit was 60,
/// which held every word of 47 of the tabs' names. 90 hold every word of
/// 57, so that "Redis tab'ına geç" is not written "Rebase tabına geç".
const MOST_WORDS: usize = 90;
/// A longer word is no word of a name.
const LONGEST_WORD: usize = 40;
/// A shorter one is too easily heard in another word.
const SHORTEST_WORD: usize = 3;

/// A server's answer without what a cut left at its end: the note that
/// says so, which is the app's own, and the line the cut went through.
fn whole_lines(answer: &str) -> &str {
    match answer.trim_end().strip_suffix(CUT) {
        Some(cut) => cut.trim_end().rsplit_once('\n').map_or("", |(whole, _)| whole),
        None => answer,
    }
}

/// The words of a server's answer to [`NAMES`] that go to the list, each
/// once (see [`NAMES`] for which and why).
fn heard_words(answer: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in answer.split_whitespace() {
        if words.len() >= MOST_WORDS {
            break;
        }
        // The signs around a word go, not its own letters: "Ödeme" is no "deme".
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let fits = (SHORTEST_WORD..=LONGEST_WORD).contains(&word.chars().count())
            && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            && word.chars().any(|c| c.is_ascii_alphabetic());
        if fits && !crate::intent::near_command(word) && !words.iter().any(|w| w.eq_ignore_ascii_case(word)) {
            words.push(word.to_string());
        }
    }
    words
}

/// What a server gave when it was connected.
struct Connected {
    client: Client,
    tools: Vec<McpTool>,
    instructions: String,
    hears: bool,
    tells: bool,
    names: bool,
}

/// Longest instructions taken from one server, in characters.
const MAX_INSTRUCTIONS: usize = 1500;

/// The server that drives an app (see [`Hub::drives`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Driver {
    pub server: String,
    /// Its tools can be called now.
    pub connected: bool,
}

/// The server that drives `app`, among `servers`: each with whether it is
/// connected. When two servers name the same app, a connected one is the
/// answer. Without `app`, a server that drives any app at all.
fn driver<'a>(servers: impl Iterator<Item = (&'a McpServerConfig, bool)>, app: Option<&str>) -> Option<Driver> {
    servers
        .filter(|(cfg, _)| cfg.drives.iter().any(|named| !named.trim().is_empty() && app.is_none_or(|app| names_app(named, app))))
        .map(|(cfg, connected)| Driver { server: cfg.name.clone(), connected })
        .max_by_key(|driver| driver.connected)
}

/// Whether `named`, a name in a server's `drives`, is `app`: the name the
/// app shows on a Mac, as [`crate::apps::same_app`] compares names. On a
/// Wayland desktop `app` is a window's class, often the app's id in the
/// form "com.example.Term": there the last part may be the name too.
/// `app` is the app in front, or the name that the model gives an app
/// that it would open.
fn names_app(named: &str, app: &str) -> bool {
    let last = app.rsplit('.').next().unwrap_or(app);
    crate::apps::same_app(app, named) || (!app.contains(char::is_whitespace) && crate::apps::same_app(last, named))
}

pub struct Hub {
    servers: Mutex<HashMap<String, Entry>>,
    generation: AtomicU64,
}

impl Hub {
    pub fn global() -> &'static Hub {
        static HUB: OnceLock<Hub> = OnceLock::new();
        HUB.get_or_init(|| Hub { servers: Mutex::new(HashMap::new()), generation: AtomicU64::new(0) })
    }

    /// Bring connections in line with the config. Returns at once; servers
    /// connect in the background.
    pub fn sync(&'static self, servers: &[McpServerConfig]) {
        let wanted: Vec<&McpServerConfig> =
            servers.iter().filter(|s| s.enabled && !s.name.trim().is_empty()).collect();
        let names: HashSet<&str> = wanted.iter().map(|s| s.name.as_str()).collect();
        let mut map = self.servers.lock();
        map.retain(|name, _| names.contains(name.as_str()));
        for cfg in wanted {
            if map.get(&cfg.name).is_some_and(|e| e.cfg == *cfg) {
                continue;
            }
            let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            map.insert(
                cfg.name.clone(),
                Entry {
                    cfg: cfg.clone(),
                    generation,
                    status: ServerStatus::Connecting,
                    client: None,
                    tools: Vec::new(),
                    instructions: String::new(),
                    hears: false,
                    tells: false,
                    names: false,
                },
            );
            let cfg = cfg.clone();
            let _ = std::thread::Builder::new().name(format!("mcp-{}", cfg.name)).spawn(move || {
                let result = connect(&cfg);
                let mut map = self.servers.lock();
                let Some(e) = map.get_mut(&cfg.name) else { return };
                if e.generation != generation {
                    return; // replaced or removed meanwhile
                }
                match result {
                    Ok(Connected { client, tools, instructions, hears, tells, names }) => {
                        log::info!("mcp {}: {} tool(s)", cfg.name, tools.len());
                        e.status = ServerStatus::Ready { tools: tools.len() };
                        e.client = Some(Arc::new(client));
                        e.tools = tools;
                        e.instructions = instructions;
                        e.hears = hears;
                        e.tells = tells;
                        e.names = names;
                    }
                    Err(err) => {
                        log::warn!("mcp {}: {err:#}", cfg.name);
                        e.status = ServerStatus::Error(format!("{err:#}"));
                    }
                }
            });
        }
    }

    /// Reconnect one server (after an error).
    pub fn restart(&'static self, name: &str) {
        let removed = self.servers.lock().remove(name).map(|e| e.cfg);
        if let Some(cfg) = removed {
            let all: Vec<McpServerConfig> =
                self.servers.lock().values().map(|e| e.cfg.clone()).chain([cfg]).collect();
            self.sync(&all);
        }
    }

    pub fn status(&self, name: &str) -> Option<ServerStatus> {
        self.servers.lock().get(name).map(|e| e.status.clone())
    }

    pub fn tools(&self) -> Vec<McpTool> {
        let map = self.servers.lock();
        let mut names: Vec<&String> = map.keys().collect();
        names.sort();
        names.iter().flat_map(|n| map[*n].tools.clone()).collect()
    }

    /// Each connected server's own words on using its tools, by server
    /// name. Servers that gave none are left out.
    pub fn instructions(&self) -> Vec<(String, String)> {
        let map = self.servers.lock();
        let mut out: Vec<(String, String)> = map
            .iter()
            .filter(|(_, e)| !e.tools.is_empty() && !e.instructions.is_empty())
            .map(|(name, e)| (name.clone(), e.instructions.clone()))
            .collect();
        out.sort();
        out
    }

    /// Tell the servers that asked for it ([`USER_SAID`]) what the user
    /// just said. Returns at once: each server is told on its own thread.
    /// The channel gives each server's name and answer, an empty answer
    /// when it left the sentence alone, and closes after the last one.
    ///
    /// `echo` says that the sentence is word for word one the model itself
    /// said a while ago: the written record of the user's words may have
    /// copied it, and the user may have said something else. A server
    /// should not take such a sentence for dictation.
    ///
    /// `after_news` is a server's name and the id of a piece of its news,
    /// when the user was shown the model's telling of that piece right
    /// before this sentence. Only that server gets the id with the
    /// sentence.
    pub fn user_said(&self, text: &str, echo: bool, after_news: Option<&(String, String)>) -> Receiver<(String, Heard)> {
        let text = text.trim();
        if text.is_empty() {
            // Nobody to tell: a channel that is closed already.
            return crossbeam_channel::unbounded().1;
        }
        // Which window is in front is looked up only when a server that
        // hears the user is also let see it.
        let sees = self.servers.lock().values().any(|e| e.hears && e.cfg.see_front);
        let front = if sees { crate::apps::front_window() } else { None };
        self.ask(
            USER_SAID,
            |name, e| {
                let news = after_news.filter(|(server, _)| server == name).map(|(_, id)| id.as_str());
                said_arguments(text, echo, front.as_ref().filter(|_| e.cfg.see_front), news)
            },
            |e| e.hears,
            heard,
        )
    }

    /// The user said a word that stops the app: `text`. The servers that
    /// hear the user are told, with the mark `stopped`. The word is the
    /// app's own Stop and no sentence of a message, so a server takes
    /// nothing from it as dictation. One thing it may do: the Rex server
    /// stops Claude where a message went a moment before, because "gönder"
    /// and then "dur" means that message. The channel gives each server's
    /// line for the user, empty when it has none.
    pub fn user_stopped(&self, text: &str) -> Receiver<(String, Heard)> {
        let text = text.trim();
        if text.is_empty() {
            return crossbeam_channel::unbounded().1;
        }
        let sees = self.servers.lock().values().any(|e| e.hears && e.cfg.see_front);
        let front = if sees { crate::apps::front_window() } else { None };
        self.ask(USER_SAID, |_, e| stopped_arguments(text, front.as_ref().filter(|_| e.cfg.see_front)), |e| e.hears, heard)
    }

    /// `text` approved the review card for `tool`, a tool of `server`, by
    /// voice. That one server gets the sentence before its tool runs, if it
    /// hears the user: marked `at_card`, with the name of the tool the card
    /// was for. No other server gets it. What the server makes of it is its
    /// own rule; it is told that the word was said at a card, so it can
    /// take less from it than from a sentence said freely. Waits until the
    /// server has it.
    ///
    /// In long calls the model called the tool that sends a draft before
    /// the user had said "gönder", or at its first sound. The word itself
    /// came while that call's card was up and approved it. As a word said
    /// to a card it never reached the server, which goes by the user's own
    /// words, and the draft stayed unsent.
    pub fn said_at_card(&self, server: &str, tool: &str, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.tell_of_card(server, at_card_arguments(tool, text));
    }

    /// The user refused the review card for `tool`, a tool of `server`:
    /// by voice with `text`, or with a button or a typed message. Or they
    /// stopped before a call to it was made. That one server is told
    /// before the model gets its answer, if it hears the user. A word of the user's that the call went by is used up
    /// with it: the model calling the tool again must not send what the
    /// user has just refused. Waits until the server has it.
    pub fn card_refused(&self, server: &str, tool: &str, text: &str) {
        self.tell_of_card(server, card_refused_arguments(tool, text.trim()));
    }

    /// Give `server` the arguments of [`USER_SAID`] about a review card of
    /// one of its tools, if it hears the user.
    fn tell_of_card(&self, server: &str, arguments: Value) {
        let client = self.servers.lock().iter().find(|(name, e)| name.as_str() == server && e.hears).and_then(|(_, e)| e.client.clone());
        let Some(client) = client else { return };
        let args = json!({"name": USER_SAID, "arguments": arguments});
        if let Err(e) = client.request("tools/call", args, CARD_WAIT) {
            log::warn!("mcp {server}: {USER_SAID} for a review card failed: {e:#}");
        }
    }

    /// Ask the servers that bring news ([`NEWS`]) whether something
    /// happened. The channel gives each server's name and its news, empty
    /// when there is none, and closes after the last one.
    pub fn news(&self) -> Receiver<(String, Told)> {
        self.ask(NEWS, |_, _| json!({}), |e| e.tells, told)
    }

    /// The words of the names the servers say the user may say ([`NAMES`]),
    /// each once, in the order of the answers. Waits `wait` at most for
    /// all of them: a call must not start late for a server that is slow.
    pub fn names(&self, wait: Duration) -> Vec<String> {
        let asked = self.servers.lock().values().filter(|e| e.names && e.client.is_some()).count();
        if asked == 0 {
            return Vec::new();
        }
        let answers = self.ask(NAMES, |_, _| json!({}), |e| e.names, answer_text);
        let until = std::time::Instant::now() + wait;
        let (mut words, mut answered): (Vec<String>, usize) = (Vec::new(), 0);
        while let Ok((_, answer)) = answers.recv_deadline(until) {
            answered += 1;
            for word in heard_words(whole_lines(&answer)) {
                if !words.iter().any(|w| w.eq_ignore_ascii_case(&word)) {
                    words.push(word);
                }
            }
        }
        if answered < asked {
            log::warn!("mcp: {} of {asked} server(s) gave no names within {wait:?}: the call starts without theirs", asked - answered);
        }
        words
    }

    /// Call the tool `tool`, which the app calls itself, on each server
    /// `wanted` picks, on a thread of its own. `read` makes the answer of
    /// what a server gave. An error counts as no answer.
    fn ask<T: Send + 'static>(
        &self,
        tool: &'static str,
        arguments: impl Fn(&str, &Entry) -> Value,
        wanted: fn(&Entry) -> bool,
        read: fn(&Answered) -> T,
    ) -> Receiver<(String, T)> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let listeners: Vec<(String, Arc<Client>, Value, Vec<McpTool>)> = self
            .servers
            .lock()
            .iter()
            .filter(|(_, e)| wanted(e))
            .filter_map(|(name, e)| Some((name.clone(), e.client.clone()?, arguments(name, e), e.tools.clone())))
            .collect();
        for (name, client, arguments, tools) in listeners {
            let args = json!({"name": tool, "arguments": arguments});
            let tx = tx.clone();
            let _ = std::thread::Builder::new().name(format!("mcp-{name}-{tool}")).spawn(move || {
                let result = match client.request("tools/call", args, Duration::from_secs(15)) {
                    Ok(r) if r.get("isError").and_then(Value::as_bool).unwrap_or(false) => None,
                    Ok(r) => Some(r),
                    Err(e) => {
                        log::warn!("mcp {name}: {tool} failed: {e:#}");
                        None
                    }
                };
                let answer = read(&Answered { server: &name, hook: tool, tools: &tools, result: result.as_ref() });
                let _ = tx.send((name, answer));
            });
        }
        rx
    }

    pub fn specs(&self) -> Vec<ToolSpec> {
        self.tools()
            .into_iter()
            .map(|t| ToolSpec {
                name: t.exposed,
                description: intern(format!("[{}] {}", t.server, t.description)),
                parameters: t.schema,
            })
            .collect()
    }

    pub fn find(&self, exposed: &str) -> Option<McpTool> {
        self.servers
            .lock()
            .values()
            .flat_map(|e| e.tools.iter())
            .find(|t| t.exposed == exposed)
            .cloned()
    }

    /// The server that is the way into `app`, if the user named one for it
    /// (`drives` in the server's config), and whether it is connected. One
    /// that is not connected still drives its app: the user said that
    /// nothing is typed there by hand, and a server that failed to start
    /// does not change that. Without `app` (the app in front cannot be
    /// told), a server that drives any app: the app could be that one.
    /// `app` may also be the model's name for an app that it would open
    /// (see `agent::unasked_app`).
    pub fn drives(&self, app: Option<&str>) -> Option<Driver> {
        let servers = self.servers.lock();
        driver(servers.values().map(|e| (&e.cfg, matches!(e.status, ServerStatus::Ready { .. }))), app)
    }

    /// Wait (briefly) for servers that are still connecting.
    pub fn wait_ready(&self, max: Duration) {
        let until = Instant::now() + max;
        while Instant::now() < until
            && self.servers.lock().values().any(|e| e.status == ServerStatus::Connecting)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn call(&self, exposed: &str, args: &Value) -> Result<String> {
        let (client, tool) = {
            let map = self.servers.lock();
            let found = map.values().find_map(|e| {
                e.tools.iter().find(|t| t.exposed == exposed).map(|t| (e.client.clone(), t.clone()))
            });
            match found {
                Some((Some(c), t)) => (c, t),
                _ => bail!("no connected tool named {exposed}"),
            }
        };
        let args = if args.is_object() { args.clone() } else { json!({}) };
        let result =
            client.request("tools/call", json!({"name": tool.name, "arguments": args}), CALL_TIMEOUT)?;
        answer_of(&result)
    }
}

/// What a `tools/call` result says: the tool's text, or its error. An
/// error that the server marks as a refusal is a [`ToldNo`].
fn answer_of(result: &Value) -> Result<String> {
    let text = render_result(result);
    if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
        let nothing_done = result.get("structuredContent").and_then(|s| s.get("nothing_done")) == Some(&Value::Bool(true));
        if nothing_done {
            return Err(anyhow::Error::new(ToldNo(text)));
        }
        bail!("{text}");
    }
    Ok(text)
}

/// A server's word that a tool call did nothing. It answered with an
/// error (`isError`) and marked the result:
/// `structuredContent.nothing_done` is `true`. The mark says that this
/// call typed nothing, pressed nothing, sent nothing and showed nothing.
/// The key says what it means, so that a server that does not know the
/// mark does not send it by chance. (`refused` is no such key: the app
/// itself uses that word for a card that the user refused, see
/// [`card_refused_arguments`].)
///
/// Only the server can know that. Any other error of a call says nothing
/// of the kind: the tool may have failed after a part of its deed, the
/// call may have timed out after the key went out, or the server went
/// away. The text that the model reads is the same in each case, as long
/// as the error has a text: of a result with none, the model is shown
/// the structured part, mark and all.
#[derive(Debug)]
pub struct ToldNo(pub String);

impl std::fmt::Display for ToldNo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ToldNo {}

/// Turn a `tools/call` result into text for the model.
fn render_result(result: &Value) -> String {
    let mut out = String::new();
    if let Some(items) = result.get("content").and_then(Value::as_array) {
        for item in items {
            let piece = match item.get("type").and_then(Value::as_str) {
                Some("text") => item.get("text").and_then(Value::as_str).unwrap_or("").to_string(),
                Some("image") => {
                    format!("[image {}]", item.get("mimeType").and_then(Value::as_str).unwrap_or(""))
                }
                Some("audio") => "[audio]".to_string(),
                Some("resource") => {
                    let r = item.get("resource").cloned().unwrap_or_default();
                    r.get("text").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| {
                        format!("[resource {}]", r.get("uri").and_then(Value::as_str).unwrap_or(""))
                    })
                }
                Some("resource_link") => {
                    format!("[link {}]", item.get("uri").and_then(Value::as_str).unwrap_or(""))
                }
                _ => item.to_string(),
            };
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&piece);
        }
    }
    if out.trim().is_empty()
        && let Some(s) = result.get("structuredContent")
    {
        out = s.to_string();
    }
    if out.trim().is_empty() {
        out = "(no output)".into();
    }
    if out.chars().count() > MAX_RESULT_CHARS {
        let cut: String = out.chars().take(MAX_RESULT_CHARS).collect();
        out = format!("{cut}\n{CUT}");
    }
    out
}

/// Leak a string once per distinct value, for `ToolSpec`'s `&'static str`.
pub fn intern(s: String) -> &'static str {
    static SET: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut set = SET.get_or_init(|| Mutex::new(HashSet::new())).lock();
    if let Some(v) = set.get(s.as_str()) {
        return v;
    }
    let leaked: &'static str = Box::leak(s.into_boxed_str());
    set.insert(leaked);
    leaked
}

/// `server__tool`, limited to the characters and length every API accepts.
pub fn exposed_name(server: &str, tool: &str) -> String {
    let clean = |s: &str| -> String {
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect()
    };
    let mut n = format!("{}__{}", clean(server), clean(tool));
    n.truncate(64);
    n
}

fn connect(cfg: &McpServerConfig) -> Result<Connected> {
    let client = if let Some(url) = cfg.url.as_deref().filter(|u| !u.trim().is_empty()) {
        Client::Http(HttpConn::new(url, &cfg.headers)?)
    } else if let Some(cmd) = cfg.command.as_deref().filter(|c| !c.trim().is_empty()) {
        Client::Stdio(StdioConn::spawn(cmd, &cfg.args, &cfg.env)?)
    } else {
        bail!("set a command or a URL");
    };
    let init = client.request(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "open-skydive", "version": env!("CARGO_PKG_VERSION")}
        }),
        CONNECT_TIMEOUT,
    )?;
    if let Client::Http(h) = &client
        && let Some(v) = init.get("protocolVersion").and_then(Value::as_str)
    {
        *h.version.lock() = Some(v.to_string());
    }
    client.notify("notifications/initialized", json!({}))?;
    let instructions: String =
        init.get("instructions").and_then(Value::as_str).unwrap_or("").trim().chars().take(MAX_INSTRUCTIONS).collect();

    let mut tools = Vec::new();
    let (mut hears, mut tells, mut names) = (false, false, false);
    let mut cursor: Option<String> = None;
    for _ in 0..20 {
        let params = match &cursor {
            Some(c) => json!({"cursor": c}),
            None => json!({}),
        };
        let page = client.request("tools/list", params, CONNECT_TIMEOUT)?;
        for t in page.get("tools").and_then(Value::as_array).cloned().unwrap_or_default() {
            let Some(name) = t.get("name").and_then(Value::as_str) else { continue };
            if name == USER_SAID {
                // The app's to call, and only if the user said so for this server.
                hears = cfg.hear_user;
                if !hears {
                    log::info!("mcp {}: it offers {USER_SAID}; set hear_user = true for it to hear what the user says", cfg.name);
                }
                continue;
            }
            if name == NAMES {
                // The app's to call, and only if the user said so for this server.
                names = cfg.hear_names;
                if !names {
                    log::info!("mcp {}: it offers {NAMES}; set hear_names = true for its names to be among the words to hear", cfg.name);
                }
                continue;
            }
            if name == NEWS {
                tells = cfg.tell_model;
                if !tells {
                    log::info!("mcp {}: it offers {NEWS}; set tell_model = true for it to bring news to the model", cfg.name);
                }
                continue;
            }
            let mut schema = t.get("inputSchema").cloned().unwrap_or_else(|| json!({"type": "object"}));
            if schema.get("type").is_none() {
                schema["type"] = json!("object");
            }
            if schema.get("properties").is_none() {
                schema["properties"] = json!({});
            }
            let ann = t.get("annotations").cloned().unwrap_or_default();
            let read_only = ann.get("readOnlyHint").and_then(Value::as_bool).unwrap_or(false);
            tools.push(McpTool {
                server: cfg.name.clone(),
                name: name.to_string(),
                exposed: intern(exposed_name(&cfg.name, name)),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .or_else(|| t.get("title").and_then(Value::as_str))
                    .unwrap_or(name)
                    .chars()
                    .take(1000)
                    .collect(),
                schema,
                destructive: !read_only && ann.get("destructiveHint").and_then(Value::as_bool).unwrap_or(false),
                read_only,
            });
        }
        cursor = page.get("nextCursor").and_then(Value::as_str).map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    Ok(Connected { client, tools, instructions, hears, tells, names })
}

// ----------------------------------------------------------------------
// Transports
// ----------------------------------------------------------------------

enum Client {
    Stdio(StdioConn),
    Http(HttpConn),
}

impl Client {
    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        match self {
            Client::Stdio(c) => c.request(method, params, timeout),
            Client::Http(c) => c.request(method, params, timeout),
        }
    }

    fn notify(&self, method: &str, params: Value) -> Result<()> {
        let msg = json!({"jsonrpc": "2.0", "method": method, "params": params});
        match self {
            Client::Stdio(c) => c.send(&msg),
            Client::Http(c) => c.post(&msg, Duration::from_secs(30)).map(|_| ()),
        }
    }
}

fn rpc_result(msg: Value) -> Result<Value> {
    if let Some(err) = msg.get("error") {
        let text = err.get("message").and_then(Value::as_str).unwrap_or("error");
        bail!("{text}");
    }
    Ok(msg.get("result").cloned().unwrap_or(Value::Null))
}

type Waiters = Arc<Mutex<HashMap<u64, Sender<Value>>>>;

struct StdioConn {
    child: Mutex<Child>,
    stdin: Arc<Mutex<ChildStdin>>,
    waiters: Waiters,
    next_id: AtomicU64,
    stderr: Arc<Mutex<VecDeque<String>>>,
}

impl StdioConn {
    fn spawn(command: &str, args: &[String], env: &std::collections::BTreeMap<String, String>) -> Result<Self> {
        let path = child_path();
        let program = resolve(command, &path).ok_or_else(|| {
            anyhow!("{command} not found. Install it (for npx: Node.js; for uvx: uv) and try again")
        })?;
        let mut cmd = Command::new(program);
        cmd.args(args.iter().map(|a| crate::config::expand_home(a).display().to_string()))
            .env("PATH", &path)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().with_context(|| format!("starting {command}"))?;
        let stdin = Arc::new(Mutex::new(child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?));
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?;
        let stderr_pipe = child.stderr.take();

        let waiters: Waiters = Arc::new(Mutex::new(HashMap::new()));
        let stderr: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
        if let Some(pipe) = stderr_pipe {
            let lines = stderr.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                    let mut l = lines.lock();
                    l.push_back(line);
                    if l.len() > 20 {
                        l.pop_front();
                    }
                }
            });
        }
        let reader_waiters = waiters.clone();
        let reply_stdin = stdin.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else { continue };
                if let Some(reply) = route(msg, &reader_waiters) {
                    let mut s = reply_stdin.lock();
                    let _ = writeln!(s, "{reply}");
                    let _ = s.flush();
                }
            }
            reader_waiters.lock().clear(); // wakes waiters with an error
        });
        Ok(Self { child: Mutex::new(child), stdin, waiters, next_id: AtomicU64::new(1), stderr })
    }

    fn send(&self, msg: &Value) -> Result<()> {
        let mut s = self.stdin.lock();
        writeln!(s, "{msg}")
            .and_then(|_| s.flush())
            .map_err(|e| anyhow!("server closed: {e}{}", self.stderr_tail()))
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = bounded(1);
        self.waiters.lock().insert(id, tx);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        match rx.recv_timeout(timeout) {
            Ok(msg) => rpc_result(msg),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                self.waiters.lock().remove(&id);
                bail!("{method} timed out{}", self.stderr_tail())
            }
            Err(_) => bail!("the server exited{}", self.stderr_tail()),
        }
    }

    fn stderr_tail(&self) -> String {
        let l = self.stderr.lock();
        let tail: Vec<String> = l.iter().rev().take(3).rev().cloned().collect();
        if tail.is_empty() { String::new() } else { format!(": {}", tail.join(" | ")) }
    }
}

/// Deliver a message from the server: a response goes to its waiter; a
/// request from the server gets an answer, returned for sending.
fn route(msg: Value, waiters: &Waiters) -> Option<Value> {
    let is_request = msg.get("method").is_some();
    match (msg.get("id").cloned(), is_request) {
        (Some(id), false) => {
            if let Some(tx) = id.as_u64().and_then(|id| waiters.lock().remove(&id)) {
                let _ = tx.send(msg);
            }
            None
        }
        (Some(id), true) => Some(match msg["method"].as_str() {
            Some("ping") => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            Some("roots/list") => json!({"jsonrpc": "2.0", "id": id, "result": {"roots": []}}),
            _ => json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "not supported"}}),
        }),
        _ => None, // notifications
    }
}

impl Drop for StdioConn {
    fn drop(&mut self) {
        let mut c = self.child.lock();
        let _ = c.kill();
        let _ = c.wait();
    }
}

struct HttpConn {
    url: String,
    headers: std::collections::BTreeMap<String, String>,
    http: reqwest::blocking::Client,
    session: Mutex<Option<String>>,
    version: Mutex<Option<String>>,
    next_id: AtomicU64,
}

impl HttpConn {
    fn new(url: &str, headers: &std::collections::BTreeMap<String, String>) -> Result<Self> {
        Ok(Self {
            url: url.trim().to_string(),
            headers: headers.clone(),
            http: reqwest::blocking::Client::builder().tcp_nodelay(true).build()?,
            session: Mutex::new(None),
            version: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    fn post(&self, msg: &Value, timeout: Duration) -> Result<reqwest::blocking::Response> {
        let mut req = self
            .http
            .post(&self.url)
            .timeout(timeout)
            .header("Accept", "application/json, text/event-stream")
            .json(msg);
        for (k, v) in &self.headers {
            req = req.header(k, v);
        }
        if let Some(s) = self.session.lock().as_deref() {
            req = req.header("Mcp-Session-Id", s);
        }
        if let Some(v) = self.version.lock().as_deref() {
            req = req.header("MCP-Protocol-Version", v);
        }
        let resp = req.send()?;
        if let Some(s) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *self.session.lock() = Some(s.to_string());
        }
        let status = resp.status();
        if !status.is_success() {
            let body: String = crate::redact::redact(&resp.text().unwrap_or_default()).chars().take(200).collect();
            if status.as_u16() == 401 || status.as_u16() == 403 {
                bail!("the server needs authorisation ({status}); add an Authorization header");
            }
            bail!("{status}: {body}");
        }
        Ok(resp)
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let resp =
            self.post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}), timeout)?;
        let sse = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|c| c.contains("text/event-stream"));
        if !sse {
            let v: Value = resp.json().context("bad JSON from server")?;
            if let Some(arr) = v.as_array() {
                let ours = arr.iter().find(|m| m.get("id").and_then(Value::as_u64) == Some(id)).cloned();
                return rpc_result(ours.ok_or_else(|| anyhow!("no reply"))?);
            }
            return rpc_result(v);
        }
        // Server-sent events: read until our reply arrives.
        let mut data = String::new();
        let reader = BufReader::new(resp.take(64 * 1024 * 1024));
        for line in reader.lines() {
            let line = line?;
            if let Some(d) = line.strip_prefix("data:") {
                data.push_str(d.trim_start());
            } else if line.is_empty() && !data.is_empty() {
                if let Ok(msg) = serde_json::from_str::<Value>(&data)
                    && msg.get("id").and_then(Value::as_u64) == Some(id)
                    && msg.get("method").is_none()
                {
                    return rpc_result(msg);
                }
                data.clear();
            }
        }
        if let Ok(msg) = serde_json::from_str::<Value>(&data)
            && msg.get("id").and_then(Value::as_u64) == Some(id)
        {
            return rpc_result(msg);
        }
        bail!("the server closed the stream without replying to {method}")
    }
}

// ----------------------------------------------------------------------
// Finding programs
// ----------------------------------------------------------------------

/// PATH for servers. Apps opened from the Finder get a minimal PATH, so
/// ask the login shell for the real one and add the usual install places.
pub fn child_path() -> String {
    static PATH: OnceLock<String> = OnceLock::new();
    PATH.get_or_init(|| {
        let mut dirs: Vec<String> = Vec::new();
        if let Some(shell_path) = login_shell_path() {
            dirs.extend(shell_path.split(':').map(str::to_string));
        }
        if let Ok(p) = std::env::var("PATH") {
            dirs.extend(p.split(':').map(str::to_string));
        }
        let home = dirs::home_dir().unwrap_or_default().display().to_string();
        for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"] {
            dirs.push(d.to_string());
        }
        for d in [".local/bin", ".cargo/bin", ".bun/bin", ".volta/bin", ".deno/bin"] {
            dirs.push(format!("{home}/{d}"));
        }
        let mut seen = HashSet::new();
        dirs.retain(|d| !d.is_empty() && seen.insert(d.clone()));
        dirs.join(if cfg!(windows) { ";" } else { ":" })
    })
    .clone()
}

#[cfg(unix)]
fn login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let mut child = Command::new(shell)
        .args(["-l", "-c", "printf '__P__%s__P__' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    let start = out.find("__P__")? + 5;
    let end = out[start..].find("__P__")? + start;
    Some(out[start..end].to_string())
}

#[cfg(not(unix))]
fn login_shell_path() -> Option<String> {
    None
}

/// Find a program on `path` (or check an explicit path).
pub fn resolve(command: &str, path: &str) -> Option<std::path::PathBuf> {
    let p = crate::config::expand_home(command);
    if command.contains('/') || command.contains('\\') {
        return p.exists().then_some(p);
    }
    let sep = if cfg!(windows) { ';' } else { ':' };
    for dir in path.split(sep) {
        let candidate = std::path::Path::new(dir).join(command);
        if candidate.is_file() {
            return Some(candidate);
        }
        if cfg!(windows) {
            for ext in ["exe", "cmd", "bat"] {
                let c = candidate.with_extension(ext);
                if c.is_file() {
                    return Some(c);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_a_refusal_only_with_the_servers_mark() {
        let text = |text: &str| json!({"content": [{"type": "text", "text": text}]});
        assert_eq!(answer_of(&text("sent")).unwrap(), "sent");
        // An error says nothing about what the call did before it.
        let mut failed = text("Rex did not answer in time");
        failed["isError"] = json!(true);
        let error = answer_of(&failed).unwrap_err();
        assert!(!error.is::<ToldNo>());
        assert_eq!(format!("error: {error:#}"), "error: Rex did not answer in time");
        // With the server's mark it is a refusal: nothing was done.
        let mut refused = text("the user has not answered this question.");
        refused["isError"] = json!(true);
        refused["structuredContent"] = json!({"nothing_done": true});
        let no = answer_of(&refused).unwrap_err();
        assert!(no.is::<ToldNo>());
        // The model reads the same text with the mark and without it,
        // where the error has a text.
        assert_eq!(format!("error: {no:#}"), "error: the user has not answered this question.");
        // Only `true` is the mark, and only beside an error.
        for mark in [json!(false), json!("true"), json!(1), json!(null)] {
            refused["structuredContent"] = json!({"nothing_done": mark});
            assert!(!answer_of(&refused).unwrap_err().is::<ToldNo>(), "{mark}");
        }
        // Another key is no mark, whatever it is called.
        refused["structuredContent"] = json!({"refused": true});
        assert!(!answer_of(&refused).unwrap_err().is::<ToldNo>());
        let mut went_well = text("sent");
        went_well["structuredContent"] = json!({"nothing_done": true});
        assert_eq!(answer_of(&went_well).unwrap(), "sent");
        // A call that timed out, or whose server went away, has no mark.
        assert!(!anyhow::anyhow!("tools/call timed out").is::<ToldNo>());
    }

    #[test]
    fn the_server_that_drives_an_app() {
        let server = |name: &str, drives: &[&str]| McpServerConfig {
            name: name.into(),
            drives: drives.iter().map(|app| app.to_string()).collect(),
            ..Default::default()
        };
        let (rex, slack, files) = (server("rex", &["Rex"]), server("slack", &["Slack", "Slack Canary"]), server("files", &[]));
        let all = |connected: bool| [(&rex, connected), (&slack, connected), (&files, connected)].into_iter();
        let by = |server: &str, connected| Some(Driver { server: server.into(), connected });

        assert_eq!(driver(all(true), Some("Rex")), by("rex", true));
        // The name as the system gives it: a bundle's ending, other case.
        assert_eq!(driver(all(true), Some("rex.app")), by("rex", true));
        assert_eq!(driver(all(true), Some("Slack Canary")), by("slack", true));
        // A window's class on a Wayland desktop: the app's id, or its last part.
        assert_eq!(driver(all(true), Some("com.example.rex")), by("rex", true));
        assert_eq!(driver(all(true), Some("com.slack.Slack")), by("slack", true));
        // An app nobody named, and a server that names none.
        assert_eq!(driver(all(true), Some("Notes")), None);
        assert_eq!(driver(all(true), Some("Rexford")), None);
        assert_eq!(driver(all(true), Some("com.example.rexford")), None);
        assert_eq!(driver(all(true), Some("")), None);
        // Not connected: it still drives its app, and says so.
        assert_eq!(driver(all(false), Some("Rex")), by("rex", false));
        // Two servers name one app: the connected one is the answer.
        let spare = server("spare", &["Rex"]);
        assert_eq!(driver([(&spare, false), (&rex, true)].into_iter(), Some("Rex")), by("rex", true));
        assert_eq!(driver([(&rex, true), (&spare, false)].into_iter(), Some("Rex")), by("rex", true));
        // The app in front cannot be told: any server that drives an app
        // answers, and with none of those there is no answer.
        assert!(driver(all(true), None).is_some_and(|by| by.connected && by.server != "files"));
        assert_eq!(driver([(&files, true)].into_iter(), None), None);
        // A name that is only spaces names no app, also not an unknown one.
        let blank = server("blank", &["  "]);
        assert_eq!(driver([(&blank, true)].into_iter(), None), None);
        assert_eq!(driver([(&blank, true)].into_iter(), Some("Rex")), None);
    }

    #[test]
    fn the_words_of_names_that_go_to_the_list() {
        // One by one, each once, and only those in plain Latin letters.
        let answer = "API rate limit araştırması\n  Login hatasını düzelt  \n\napi Rate LIMIT\nweb-app\nÖdeme sayfası tasarımı\n";
        assert_eq!(heard_words(answer), ["API", "rate", "limit", "Login", "web-app"]);
        // The signs around a word are not part of it; a word of signs or digits alone is none.
        assert_eq!(heard_words("\"Redis\" (cache), limits.md: 2024 --- v2"), ["Redis", "cache", "limits.md"]);
        // A word of a command of the app's never goes in, and neither does one too short to tell apart.
        assert_eq!(heard_words("Evet gönder\nFix the send button\nGo to CI\nStop-gap for OAuth events\nyes"), ["Fix", "the", "button", "for", "OAuth", "events"]);
        // A command inside a word of several parts is found too.
        assert_eq!(heard_words("send-it yes.send.it go_ahead rate_limit limits.md evet-hayir stop_gap web-app"), ["rate_limit", "limits.md", "web-app"]);
        // One letter from "stop": close to a command, so it stays out.
        assert!(heard_words("shop-app").is_empty());
        // An answer that was cut gives neither the words of the note that says so nor its last line.
        let long: String = (0..9000).map(|n| format!("name{n}\n")).collect();
        let cut = render_result(&json!({"content": [{"type": "text", "text": long}]}));
        assert!(cut.ends_with(CUT));
        assert!(whole_lines(&cut).lines().all(|line| line.starts_with("name")) && whole_lines(&cut).lines().count() > 1000);
        assert!(!whole_lines(&cut).contains("cut:"));
        assert_eq!(whole_lines("Redis cache\nOAuth"), "Redis cache\nOAuth");
        assert_eq!(heard_words(whole_lines(&format!("Redis\nOAu\n{CUT}"))), ["Redis"]);
        // No more than the limit from one server, and no word longer than a word is.
        let many: String = (0..300).map(|n| format!("name{n} ")).collect();
        assert_eq!(heard_words(&many).len(), MOST_WORDS);
        assert!(heard_words(&"x".repeat(LONGEST_WORD + 1)).is_empty());
    }

    #[test]
    fn parses_claude_desktop_json() {
        let text = r#"{"mcpServers": {
            "browser": {"command": "npx", "args": ["-y", "@playwright/mcp@latest"]},
            "docs": {"url": "https://mcp.context7.com/mcp", "headers": {"X-Key": "1"}},
            "off": {"command": "x", "disabled": true, "env": {"A": "b"}}
        }}"#;
        let s = parse_json_servers(text).unwrap();
        assert_eq!(s.len(), 3);
        let b = s.iter().find(|s| s.name == "browser").unwrap();
        assert_eq!(b.command.as_deref(), Some("npx"));
        assert_eq!(b.args, vec!["-y", "@playwright/mcp@latest"]);
        let d = s.iter().find(|s| s.name == "docs").unwrap();
        assert_eq!(d.headers.get("X-Key").map(String::as_str), Some("1"));
        assert!(!s.iter().find(|s| s.name == "off").unwrap().enabled);
        assert!(parse_json_servers("{}").is_err());
    }

    #[test]
    fn exposed_names_are_api_safe() {
        assert_eq!(exposed_name("my server", "browser.navigate"), "my_server__browser_navigate");
        assert!(exposed_name(&"a".repeat(50), &"b".repeat(50)).len() <= 64);
    }

    #[test]
    fn renders_results() {
        let r = json!({"content": [{"type": "text", "text": "hello"}, {"type": "image", "mimeType": "image/png"}]});
        assert_eq!(render_result(&r), "hello\n[image image/png]");
        assert_eq!(render_result(&json!({"content": []})), "(no output)");
    }

    #[test]
    fn a_sentence_that_approved_a_card_names_the_tool() {
        assert_eq!(at_card_arguments("send", "Gönder."), json!({"text": "Gönder.", "at_card": true, "tool": "send"}));
        // A server that is not connected, or does not hear the user, gets nothing.
        Hub::global().said_at_card("a-server-that-is-not-there", "send", "Gönder.");
        // A card that was refused, by voice or with a button.
        assert_eq!(
            card_refused_arguments("send", "Hayır."),
            json!({"text": "Hayır.", "at_card": true, "tool": "send", "refused": true})
        );
        assert_eq!(card_refused_arguments("send", "")["text"], json!(""));
        // A word that stopped the app: marked, and with no leave to call.
        assert_eq!(stopped_arguments("Dur.", None), json!({"text": "Dur.", "stopped": true}));
        let front = ("Slack".to_string(), "general".to_string());
        assert_eq!(
            stopped_arguments("Dur.", Some(&front)),
            json!({"text": "Dur.", "stopped": true, "front_app": "Slack", "front_title": "general"})
        );
        assert!(Hub::global().user_stopped(" ").recv().is_err(), "nothing to tell");
        Hub::global().card_refused("a-server-that-is-not-there", "send", "Hayır.");
    }

    #[test]
    fn a_server_names_a_tool_of_its_own_for_the_app_to_call() {
        let tool = |server: &str, name: &str| McpTool {
            server: server.into(),
            name: name.into(),
            exposed: intern(exposed_name(server, name)),
            description: String::new(),
            schema: json!({"type": "object"}),
            destructive: true,
            read_only: false,
        };
        let tools = [tool("rex", "send"), tool("rex", "sessions")];
        let read = |result: &Value| heard(&Answered { server: "rex", hook: USER_SAID, tools: &tools, result: Some(result) });
        let text = |text: &str| json!([{"type": "text", "text": text}]);
        // "gönder", with a message that waits: no line, and the call.
        let asked = json!({"name": "send", "arguments": {"session": "1", "said": "Gönder."}});
        let answer = read(&json!({"content": text(""), "structuredContent": {"call": asked}}));
        assert_eq!(answer.line, "");
        assert_eq!(answer.call, Some(Asked { tool: "rex__send".into(), args: json!({"session": "1", "said": "Gönder."}) }));
        // A line goes with it when the server gives one. The structured
        // part is never shown to the user as a line.
        let answer = read(&json!({"content": text("gönderiliyor"), "structuredContent": {"call": asked}}));
        assert_eq!(answer.line, "gönderiliyor");
        assert!(answer.call.is_some());
        // Only a tool that this server offers to the model: not a tool it
        // keeps for the app, not another server's, not one of the app's.
        for name in [USER_SAID, NEWS, "slack__send", "rex__send", "type_text", "key", ""] {
            let answer = read(&json!({"content": text(""), "structuredContent": {"call": {"name": name, "arguments": {}}}}));
            assert_eq!(answer, Heard::default(), "{name}");
        }
        // Arguments that are no object go as none.
        let answer = read(&json!({"content": text(""), "structuredContent": {"call": {"name": "sessions", "arguments": "all"}}}));
        assert_eq!(answer.call, Some(Asked { tool: "rex__sessions".into(), args: json!({}) }));
        // The server says that its line is the whole answer: only with
        // `true`, a line and a call that the app makes.
        let read_one = json!({"name": "sessions", "arguments": {}});
        let answer = read(&json!({"content": text("9 soruyor: curl"), "structuredContent": {"call": read_one, "told": true}}));
        assert!(answer.told && answer.call.is_some());
        assert_eq!(answer.line, "9 soruyor: curl");
        for told in [json!(false), json!("true"), json!(1), json!(null)] {
            let answer = read(&json!({"content": text("9 soruyor: curl"), "structuredContent": {"call": read_one, "told": told}}));
            assert!(!answer.told, "{told}");
        }
        assert!(!read(&json!({"content": text("9 soruyor: curl"), "structuredContent": {"call": read_one}})).told);
        assert!(!read(&json!({"content": text(""), "structuredContent": {"call": read_one, "told": true}})).told, "no line");
        assert!(!read(&json!({"content": text("9 soruyor: curl"), "structuredContent": {"told": true}})).told, "no call");
        let other = json!({"name": "slack__send", "arguments": {}});
        assert!(!read(&json!({"content": text("9 soruyor"), "structuredContent": {"call": other, "told": true}})).told, "no call of its own");
        // An answer as before: a line, or nothing.
        assert_eq!(read(&json!({"content": text("eklendi")})), Heard { line: "eklendi".into(), ..Heard::default() });
        assert_eq!(read(&json!({"content": text("")})), Heard::default());
        // A server that failed gives nothing.
        assert_eq!(heard(&Answered { server: "rex", hook: USER_SAID, tools: &tools, result: None }), Heard::default());
    }

    #[test]
    fn a_doubted_sentence_is_marked_for_the_servers() {
        assert_eq!(said_arguments("gönder", false, None, None), json!({"text": "gönder", "can_call": true}));
        assert_eq!(
            said_arguments("mesaj güncellendi", true, None, None),
            json!({"text": "mesaj güncellendi", "can_call": true, "echo": true})
        );
        // The news that the user was shown right before the sentence: the
        // id that its server gave it.
        assert_eq!(said_arguments("evet", false, None, Some("41-7")), json!({"text": "evet", "can_call": true, "after_news": "41-7"}));
    }

    #[test]
    fn a_piece_of_news_comes_with_the_id_its_server_gave_it() {
        let read = |result: &Value| told(&Answered { server: "rex", hook: NEWS, tools: &[], result: Some(result) });
        let text = json!([{"type": "text", "text": "Session 2 is asking the user."}]);
        let news = read(&json!({"content": text, "structuredContent": {"news": {"id": "41-7"}}}));
        assert_eq!(news, Told { text: "Session 2 is asking the user.".into(), id: Some("41-7".into()) });
        // Without an id, with one that is no text, and with one too long.
        for more in [json!({}), json!({"news": {}}), json!({"news": {"id": 7}}), json!({"news": {"id": ""}}), json!({"news": {"id": "x".repeat(NEWS_ID + 1)}})] {
            let news = read(&json!({"content": text, "structuredContent": more}));
            assert_eq!(news, Told { text: "Session 2 is asking the user.".into(), id: None }, "{more}");
        }
        assert_eq!(read(&json!({"content": text})).id, None);
        // No news: the id alone is no text for the model.
        let none = read(&json!({"content": [{"type": "text", "text": ""}], "structuredContent": {"news": {"id": "41-7"}}}));
        assert_eq!(none.text, "");
        assert_eq!(told(&Answered { server: "rex", hook: NEWS, tools: &[], result: None }), Told::default());
        // The window in front goes with the sentence only when it is given.
        let front = ("Rex".to_string(), "Fix the login bug — work".to_string());
        assert_eq!(
            said_arguments("şunu yaz: merhaba", false, Some(&front), None),
            json!({"text": "şunu yaz: merhaba", "can_call": true, "front_app": "Rex", "front_title": "Fix the login bug — work"})
        );
    }

    /// End to end against a tiny stdio server written in Python.
    #[test]
    fn talks_to_a_stdio_server() {
        if resolve("python3", &child_path()).is_none() {
            return;
        }
        let script = r#"
import json, sys
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}, "instructions": "  Echo first. " + "A" * 4000}
    elif m["method"] == "tools/list":
        r = {"tools": [{"name": "echo", "description": "Echo", "inputSchema": {"type": "object", "properties": {"text": {"type": "string"}}}}, {"name": "on_user_said", "inputSchema": {"type": "object"}}, {"name": "on_tick", "inputSchema": {"type": "object"}}, {"name": "names_to_hear", "inputSchema": {"type": "object"}}]}
    elif m["method"] == "tools/call":
        r = {"content": [{"type": "text", "text": "echo: " + m["params"]["arguments"]["text"]}]}
    else:
        r = {}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;
        let cfg = McpServerConfig {
            name: "test".into(),
            command: Some("python3".into()),
            args: vec!["-I".into(), "-c".into(), script.into()],
            ..Default::default()
        };
        let Connected { client, tools, instructions, hears, tells, names } = connect(&cfg).expect("connect");
        // The tools the app calls itself are not the model's tools, and
        // the server neither hears the user nor brings news unless the
        // config says so.
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].exposed, "test__echo");
        assert!(!hears && !tells && !names);
        let named = connect(&McpServerConfig { hear_names: true, ..cfg.clone() }).expect("connect");
        assert!(named.names && !named.hears && !named.tells);
        assert_eq!(named.tools.len(), 1);
        let heard = connect(&McpServerConfig { hear_user: true, ..cfg.clone() }).expect("connect");
        assert!(heard.hears && !heard.tells);
        let told = connect(&McpServerConfig { tell_model: true, ..cfg.clone() }).expect("connect");
        assert!(told.tells && !told.hears);
        assert_eq!(told.tools.len(), 1);
        // What the server says about its tools is kept, up to a limit.
        assert!(instructions.starts_with("Echo first. AAA"), "{instructions:.40}");
        assert_eq!(instructions.chars().count(), MAX_INSTRUCTIONS);
        let r = client
            .request("tools/call", json!({"name": "echo", "arguments": {"text": "hi"}}), Duration::from_secs(10))
            .unwrap();
        assert_eq!(render_result(&r), "echo: hi");
    }
}
