# Windows (early)

Open Skydive builds and runs on Windows 10 and 11. Everything it does through cross-platform Rust crates works there, but the Windows-specific parts are not written yet, so it sees the screen only as an image. The plan and progress are tracked in [#121](https://github.com/Rikinshah787/open-skydive/issues/121).

**How well this is tested:** CI builds, lints and runs the tests on Windows for every change. The tests have also passed on a Windows 10 PC. Nobody has run a full task on a Windows desktop yet, so please [report what you find in #121](https://github.com/Rikinshah787/open-skydive/issues/121).

## What works

| Area | How it works |
|---|---|
| **Chat window and bar** | The same egui window as on macOS. Shortcuts use Ctrl: Ctrl+N for a new chat, Ctrl+Comma for Settings, Ctrl+Shift+S for the sidebar. |
| **Screen capture** | `xcap`, through Windows Graphics Capture, as screenshots and as live video. |
| **Mouse and keyboard** | `enigo`, through `SendInput`. |
| **Takeover, Esc Esc and the hotkey** | `device_query` reads the real mouse and keyboard: move the mouse and the agent pauses, press Esc twice to stop. |
| **Microphone and live calls** | `cpal`, with Gemini Live or OpenAI Realtime. |
| **Spoken replies** | The Windows voice through PowerShell (`System.Speech`), or any OpenAI-compatible `/audio/speech` server. |
| **Speech to text** | Any OpenAI-compatible `/audio/transcriptions` server (the default engine on Windows). |
| **Opening apps, links and files** | `cmd /C start` and Explorer. |
| **Models, skills, MCP tools and the phone page** | The same code as on macOS: it can use MCP servers' tools. The phone page finds Tailscale in Program Files or on the PATH, and plays no computer sound on Windows. |

## Not yet on Windows

| Missing | What it means | Plan |
|---|---|---|
| **Accessibility (UI Automation)** | No checked clicks, no finding buttons by name, no reading the focused field, and no automatic refusal to type into password fields. The model aims from the screenshot alone. | Step 2 of #121 |
| **The app in front** | Private mode, the terminal guard and switching to an app don't know which window is in front. | Step 3 |
| **Keeping its own windows out of captures** | Not checked yet on Windows. | Step 4 |
| **Display scaling** | Not checked yet at 125 % or 150 %, or across monitors. | Step 5 |
| **Keeping the PC awake during a task** | Not done. | Step 6 |
| **Reading web pages** | The page tool uses AppleScript on macOS and fails on Windows. | Step 7 |
| **Speech to text on the PC** | Needs a speech server and key for now. | Step 8 |
| **Installer** | Build from source. | Step 9 |
| **MCP server for other agents** | `open-skydive --mcp` talks to the app over a Unix socket, so on Windows it stops with "--mcp needs Unix sockets" and Claude Code or Cursor can't drive the app yet. | Step 10 |

The virtual display for a closed lid and the computer's sound on the phone are macOS-only.

## Setup

### 1. Build

Install Rust with [rustup](https://rustup.rs) (it also offers to install the Microsoft C++ build tools it needs), then:

```powershell
git clone https://github.com/Rikinshah787/open-skydive
cd open-skydive
cargo run --release -- --demo   # no model and no key needed
cargo run --release             # the real thing
```

### 2. Config

The config file is `%APPDATA%\open-skydive\config.toml`. On-device speech is macOS-only, so on Windows speech to text already defaults to a speech server (`[voice] engine = "api"`): give it a URL and key in **Settings → Voice**, or in the `[voice]` section. Spoken replies use the Windows voice unless you choose a server.

Put keys in an environment variable, or in a file that `api_key_file` points to, as on macOS.

## For contributors

Every Windows-only piece goes behind `#[cfg(target_os = "windows")]` and stays in Rust: use Microsoft's [`windows`](https://crates.io/crates/windows) crate. The most useful piece is `src/ax/windows.rs`, which implements the `Tree` trait in `src/ax/tree.rs` on UI Automation, like `src/ax/mac.rs` and `src/ax/linux.rs` do. Say in #121 which step you're taking.

Before opening a PR, run on Windows:

```powershell
cargo clippy --all-targets -- -D warnings
cargo test
```
