# Benchmarks

How Open Skydive is measured, what the numbers are, and how to run each
benchmark yourself. Every number on this page comes from a run you can repeat
with the commands at the end. Ideas that were measured and did not help are
listed too, so nobody has to try them again.

- [How we measure](#how-we-measure)
- [Multi-step tasks](#multi-step-tasks)
- [Click accuracy on a chess board](#click-accuracy-on-a-chess-board)
- [Clicks on named controls](#clicks-on-named-controls)
- [Acting without narrating](#acting-without-narrating)
- [Reaction speed: the reflex engine](#reaction-speed-the-reflex-engine)
- [Live call latency](#live-call-latency)
- [Echo cancellation](#echo-cancellation)
- [The advisor model](#the-advisor-model)
- [Ideas that did not help](#ideas-that-did-not-help)
- [Running the benchmarks](#running-the-benchmarks)

## How we measure

- **The real model, not a mock.** The click and talking probes open real
  Gemini Live sessions (`gemini-4-live`) through the same `setup()` a live call
  uses. The system prompt and tool list are exactly what ships.
- **Off screen.** The probes send a screenshot instead of your screen. They
  never move the mouse or use the microphone, so they can run while you work.
- **Scored by code, not by eye.** The chess board has a fixed layout (top-left
  corner at (40, 80), 72 px squares, in a 1280×832 frame, the size a live
  call sends). Each click is scored against the exact square it was meant for.
- **Many sessions, alternating.** The model varies a lot between sessions: in
  about a third of them it aims badly for the whole session. So each result
  covers several sessions, and A/B runs alternate between the two versions.
- **One session at a time.** The free Gemini tier allows about 65K tokens a
  minute, and parallel sessions run into it.

## Multi-step tasks

Does the agent finish a task, in how many actions, and how fast?
`--bench-tasks` gives it 14 small tasks, each in its own test window: click
one of four buttons, type a name, fill a form and save it, untick and tick
checkboxes, pick from a dropdown, find order #1087 in a list of 120, set a
slider, switch tabs, drag a square into a box, press + until a counter shows
4, copy a code that changes every run, go through a nested menu, clear a text
box, and send a chat message. **The window judges the result**, not the
model: the task passes only if the window ends in the right state (the right
button pressed once, the form saved with the box ticked, and so on). Each run
gets a fresh data folder, so it can't learn from earlier runs.

Measured on 24 December 2026 with `zai-org/GLM-5.4` on Nebius (vision,
image coordinates), on a Linux desktop in Docker (Xvfb at 1280×800, openbox),
where the agent aims from the screenshot alone. Each task ran twice per row:

| | Text tool tags (`hermes`) | Native tool calls |
|---|---:|---:|
| Before | **0/28** | 28/28 (25/28 in an earlier run) |
| With [#128](https://github.com/Rikinshah787/open-skydive/pull/128) and [#129](https://github.com/Rikinshah787/open-skydive/pull/129) | **28/28** | 28/28 |

Tasks that passed took a median of 2 to 3 actions and 6 to 8 seconds per row. The send
task paused for the user's OK in every run, as it should.

What it found:

- **Text tags failed every task.** GLM-5.4 aimed correctly but wrote its
  calls in shapes the tag reader didn't know: `click({...})`,
  `scroll dy="-10" x="320"`, and its own `<arg_key>`/`<arg_value>` format,
  often with a tag missing. Each call was dropped and the task ended at once.
  [#128](https://github.com/Rikinshah787/open-skydive/pull/128) reads these
  shapes and tells the model when a call still can't be read: 24/28 on its own.
- **An empty reply ended the task.** Now and then the model answered with
  nothing at all, and the agent took that as its answer. The slider task
  failed this way in 6 of 10 runs.
  [#129](https://github.com/Rikinshah787/open-skydive/pull/129) asks again,
  up to twice a task.
- **A click with nothing to show for it gets repeated.** On a test button
  that changed nothing on screen, the agent clicked Continue three times. A
  real button shows that it worked, so the test window now does too.

Caveats: one model, 14 short tasks in one plain toolkit, and no
accessibility tree (on a Mac the agent also reads the controls' names, which
should help). The model varies from run to run, so compare with `--repeat`.

## Click accuracy on a chess board

[`bench/chess.html`](../bench/chess.html) is a chess game against a simple
computer. You play white by clicking a piece, then its target square. With
`?plain=1` the squares have no Accessibility names, like lichess or chess.com.
Then nothing can check or correct a click, and only the model's aim decides
where it lands. It is the hardest case for a screen agent: 64 targets that look
alike and carry no labels.

`aim_probe` gives Gemini Live a screenshot of the board and asks it to click a
list of squares in turn, like a game. A hit is a click inside the right square.

| Version | Squares hit | Worst session | Notes |
|---|---|---|---|
| Before #29: a click could carry only a name | 28/48 (58%) | | 31% of clicks had no point, which fails on an unnamed board |
| #29: every click carries x and y | 30/48 (62%) | | no clicks without a point |
| The same, rerun in #32's A/B | 32/64 (50%) | 0/8 | 8 sessions × 8 squares |
| **#32: aim check on each new screen** | **58/64 (91%)** | **6/8** | about 1.8 s, once per screen |

The squares the model *names* were right in every run, and wrong-square
targets were 0. The problem is only where it points.

**Why the aim check works.** The model's first point on a screen is often far
off: in #31 the page title was missed by 220–640 px in every session. After the
model has pointed at a couple of named things *on the same screen*, in turns of
their own, it lands within a few pixels:

| Before the board (from #31) | Sessions on target | Squares hit |
|---|---|---|
| Nothing | about 6/10 | about 62% |
| 2–3 named texts on the same screen | **15/15** | **106/110** |
| 2 named texts on a different screen | 0/5 | 2/40 |

A calibration doesn't carry over from one screen to the next, so a one-time
calibration at the start of a call would not help. The live call therefore
checks each new screen once, the first time a click there can't be confirmed.
How that works: [live-calls.md](live-calls.md#the-aim-check).

### From black's side: squares placed from the board's labels

`bench/chess.html?plain=1&black=1` draws the board from black's side, as
lichess does when you play black: a1 is in the top right. Gemini Live is much
worse at aiming on that layout:

| Black's side, 4 moves per session | Clicks on the named square |
|---|---|
| Model's aim alone | 2/15 |
| Model's aim, with “read the file and rank labels” in the request | 0/24 |
| Model's aim, with the aim check | 9/23 |
| **Placed from the board's file and rank labels** | **every click lands on the square it names** |

The model *names* the squares well: with the click tool's description, it
named the right piece and square in 10 of 12 moves. So when a click target
names a square (“c7”, “pawn at e7”) and nothing on screen confirms the point,
Open Skydive reads the board's edge labels (the letters a–h and digits 1–8)
from Accessibility. It then clicks at the file label's x and the rank label's
y. That works whichever side the board faces. It is used only when all 16
labels are there, each edge in a line, and evenly spaced.

It was checked on a real page with real clicks: Chrome, black's side, both
clicks aimed one square off on purpose. “c7” then “c6” played pawn c7–c6, with
0 wasted clicks.

## Clicks on named controls

When the page has Accessibility names, each click is checked before the mouse
moves (#13). The test page copies Gmail's AI-draft layout: a text box, then
**Polish**, **Formalize** and a trash icon.

| Probe | Result |
|---|---|
| Gemini Live asked to click “Polish” (6 runs) | named it right 6/6; aimed 240–440 pt off 6/6 |
| The same 6 aims, as real clicks, before #13 | 0/6 on Polish |
| The same 6 aims, as real clicks, after #13 | **6/6 on Polish** (moved onto the named button) |
| Clicks by name alone: Polish, Formalize, Discard (#14) | 3/3 |
| Brave, same page: all four controls found by name | 4/4 |

Rules from a real call (#30): a click moves far from where it was aimed only
to the one element whose name matches the target exactly, so a second “more”
500 pt away doesn't count. A control's name is its label up to the first comma
(LinkedIn's “see more, visually reveals content…” is “see more”).

## The decision model (Jev)

Measured on 2026-12-16 with a TypeSafe key (`jev-latest`, Jev 1.14).

**Replaying real misses** (`jev_probe`: four clicks that went wrong in real calls, as the element lists Accessibility gave):

| Click | Jev's pick | Right? | Time |
|---|---|---|---|
| "Search" aimed at the search box, next to a hidden *Skip to search* link | the search box | ✓ | 138 ms |
| "Polish" aimed at the *Describe your changes* box beside it | Polish | ✓ | 57 ms |
| A LinkedIn tab, next to its hover card | the tab | ✓ | 66 ms |
| "Close" aimed 60 pt from a Chrome tab's close button | that close button | ✗ | 63 ms |

3/4. Jev picks the nearest same-named button, as the old rule did, so a Close, Delete or Leave click is never moved more than 24 pt on Jev's say-so either (#42).

**Finding icons nothing names** (`bench/clicks.html`, three icon buttons with no accessible name; the box from a screenshot of the real screen, 1280×832):

| Look | Right icon, centre inside the box | Off by | Time |
|---|---|---|---|
| One look | 2/3 (the bookmark box was 30 px off) | 4–30 px | 140–220 ms |
| One look + zoomed look (320 px around the first box) | **6/6** (3 icons × 2 runs) | 2–5 px | 250–390 ms |

Jev's boxes come in hundredths of the image, which is 13 px on the frame and 15 pt on the screen: too coarse for a 24 px icon. The zoomed second look fixes that. Jev is less sure of boxes on the zoomed square (0.38–0.48 for the bookmark, each within 3 px), so a zoomed box near the first look counts from 0.3.

**End to end** (the real app, `--ax-click` on `bench/clicks.html` in Chrome, every click aimed off target on purpose, the page's own log as the judge):

| Click | Without Jev | With Jev | Time |
|---|---|---|---|
| Like (unnamed heart icon), 46 pt off | empty space | heart ✓ | 434 ms |
| Save (unnamed bookmark icon) | empty space | bookmark ✓ | 357 ms |
| Comment (unnamed bubble icon) | empty space | bubble ✓ | 397 ms |
| Search, on the search box | search box ✓ (rules) | search box ✓ (rules, Jev not asked) | – |
| Polish, aimed at the text box beside it | Polish ✓ (rules) | Polish ✓ (Jev agrees, 0.72) | 176 ms |
| Close, 60 pt from a tab's × | – | no tab closed ✓ (guard) | 427 ms |

**Is it done?** (the `done` check on a real screenshot of the page after those clicks): 3/4. *save Ada's post* passed (0.86); *close the Feed tab* (0.18) and *search for data analyst jobs* (0.06), neither done, were held. *click the Polish button* was done but held (0.23), because the page shows Polish only as a small log line. Each `done` is checked once, so a wrong hold costs one more turn. 0.16–0.2 s each.

The run also found that "click where it aimed" from Jev could let a click through that the rules had refused (#44): it can't any more.

Image questions need the `TypeSafe-Danger-Zone-Images: true` header. Without it, every request with a screenshot failed with 400.

## Acting without narrating

`live_probe` sends real requests (open Calculator, write an email, open
YouTube) and records everything the user would hear.

| | Talked before acting | More than one spoken line | Time to first action |
|---|---|---|---|
| Before #12 | 5/6 runs | 6/6 runs | usually 0.4–1.1 s, up to 4.9 s |
| **After #12** | **0/15** | **0/15** | usually 0.4–0.8 s |
| After #24 (one rule for how to finish) | 0/15 | 0/15 | |

## Reaction speed: the reflex engine

Apple M5 MacBook, release build. The built-in reaction test is a 16×16 grid
where one square lights up at a time. Each run lasts 30 s and is counted by the
test window itself.

| | Clicks / min | Avg reaction |
|---|---:|---:|
| Screenshot → model → click loop (published figure) | 12.1 | 4,507 ms |
| **Open Skydive reflex** (no model in the loop) | **1,442** | **42 ms** (median 37, p90 51) |

721 hits, 0 misses. Capture runs at 60 fps; detection takes 0.22 ms a frame and
input 0.07 ms. This is not a like-for-like comparison: the reflex engine reacts
locally, and the model only sets its goal. The point is architectural:
anything that needs a reaction should not wait for a model round trip.

## Live call latency

Gemini Live (`gemini-4-live`), all tools loaded:

| | |
|---|---:|
| Session accepted | 270–430 ms |
| First spoken audio after a request | 600–700 ms |
| Tool call for “open chrome and go to my linkedin messages” | ~500 ms |
| Aim check on a new unlabelled screen | ~1.8 s, once per screen |

## Echo cancellation

How much of the model's voice the echo canceller takes out of the
microphone ([how it works](live-calls.md#talking-over-it-the-echo-canceller)).
These numbers are from a simulated room, not from a real speaker: a voice-like
sound, played through a made-up room (the direct sound and 50 ms of
reflections), 37 ms late, at the rates real devices use. They are the unit
tests in `src/aec.rs`: `cargo test aec -- --nocapture` prints them again.

| Speaker | Microphone | Model's voice in the microphone, eighth second |
|---|---|---:|
| 48 kHz | 48 kHz | 27 dB quieter |
| 48 kHz | 44.1 kHz | 27 dB quieter |
| 44.1 kHz | 44.1 kHz | 27 dB quieter |
| 24 kHz | 16 kHz | 23 dB quieter |

| The filter alone, at 16 kHz | |
|---|---:|
| Model's voice after 1 s of it | 31 dB quieter |
| After 3 s | 34 dB quieter |
| Your words while you talk over it, against what is wrong with them | 23 dB |
| Model's voice in the second after you talked | 27 dB quieter |

| Cost, release build, Apple M5 | |
|---|---:|
| One 16 ms block | 0.10 ms (0.7% of a core) |
| One look for the delay (once a second) | 2.7 ms |
| The slowest 50 ms tick (when the delay is first found) | 7.8 ms |

A real speaker distorts, and a real room is longer: expect less there. On
real hardware it has been run three times so far, on an Apple M5 MacBook Pro:

| Speaker and microphone | What `echo_probe` found |
|---|---|
| AirPods Pro, both | No echo, as it should be: the microphone came out as it went in (0.0 dB) |
| The MacBook's own, speakers turned low | The speakers 70 ms behind. Their sound, 4 to 12 dB over the room's in each half second, came out at about the room's own level |
| The same, speakers lower still | The speakers 66 ms behind. Their sound was hardly over the room's, and came out 2 dB quieter |

With the speakers that low there was little to take out, so these runs say
that the delay is found on real devices and that nothing is added. They do
not say how much it takes out at a normal volume: that run is still to do.

To measure your own speakers and microphone (it plays about 18 s of speech,
and needs the microphone's permission):

```sh
cargo test --release echo_cost -- --ignored --nocapture                   # the cost table
cargo test --release echo_probe -- --ignored --nocapture                  # the default output and input: the delay found, and how much quieter
PROBE_SPEAKER="MacBook Pro Speakers" PROBE_MIC="MacBook Pro Microphone" \
  cargo test --release echo_probe -- --ignored --nocapture                # other devices, by a part of their names, without changing the defaults
PROBE_OUT=/tmp cargo test --release echo_probe -- --ignored --nocapture   # also leaves echo-raw.wav and echo-clean.wav to listen to
```

## The advisor model

When a call gets stuck, a stronger chat model is asked what to do next
(#25). That happens on a refused click, clicks that change nothing, or a
`done` that hasn't been proved.

| Advisor | Answer time | On the “stuck on Polish” screenshot |
|---|---:|---|
| `zai-org/GLM-5.4` | 7.2 s (probe) | correct: the page already showed “clicked: Polish”, so the task was finished |

Each consultation pauses the call for several seconds. So it happens only on
trouble: at most twice per request, plus once more when the model asks with
`think`. A faster vision model under `[advisor]` shortens the pause.

## Ideas that did not help

Each was measured on the plain chess board with `aim_probe`:

| Idea | Result | Verdict |
|---|---|---|
| Coordinates in frame pixels instead of 0–1000 | 3/48 (6%) | much worse |
| Hold the first click once and ask again | 24/48; 2 of 6 sessions still off | no gain |
| Draw a red ring where the click landed, then ask again | no gain | dropped |
| Wait 3 s, or send the frame 3 times, before asking | no gain | dropped: frame timing is not the cause |
| Tell the model where two landmarks are, in the held click's result | 60% | weaker than separate turns |
| Have it point at landmarks inside the held click's own turn | 65% | weaker than separate turns |
| Point at landmarks on a *different* screen first | 2/40 | aim doesn't carry over between screens |
| **Point at landmarks in turns of their own, on the same screen** | **91%** | **shipped in #32** |

## Running the benchmarks

`bench/clicks.html` is a test page with the clicks that went wrong in real calls: unnamed icon buttons, a search box with a hidden skip link, Polish beside a text box, and tabs that each have a Close. Every click is logged on the page and in the tab title. Open it in Chrome and click through the app with the decider on:

```sh
AX_REQUEST="like the post" open -n -g -W -a "target/Open Skydive.app" --stdout out.txt --stderr out.txt \
  --env AX_REQUEST --args --ax-click 126 402 "Like (heart icon)"
```


The model probes need the realtime key (`~/.config/open-skydive/gemini.key`)
and run one at a time.

```sh
# 1. Render the plain board off screen at the live frame size
"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" --headless=new \
  --hide-scrollbars --force-device-scale-factor=1 --window-size=1280,832 \
  --screenshot="$PWD/chess.png" "file://$PWD/bench/chess.html?plain=1"
sips -s format jpeg chess.png --out chess.jpg

# 2. Click accuracy without the aim check
PROBE_FRAME=chess.jpg PROBE_SQUARES="e2 c5 g3 a7 h1 d8 b4 f6" \
  cargo test --release aim_probe -- --ignored --nocapture

# 3. The same, with the aim check that live calls run (the page's two named texts)
PROBE_FRAME=chess.jpg PROBE_SQUARES="e2 c5 g3 a7 h1 d8 b4 f6" PROBE_GROUND=aim \
PROBE_GROUND_MARKS="Chess benchmark@152,33;Moves@689,178" \
  cargo test --release aim_probe -- --ignored --nocapture

# Talking: does it act without narrating?
PROBE_ROUNDS=5 cargo test --release live_probe -- --ignored --nocapture

# What the model clicks on any screenshot
PROBE_FRAME=shot.jpg PROBE_ASK="Click the Polish button." \
  cargo test --release click_probe -- --ignored --nocapture

# The advisor on a screenshot
PROBE_FRAME=shot.jpg PROBE_ASK="polish my draft" \
  cargo test --release advisor_probe -- --ignored --nocapture

# Reflex engine (needs Screen Recording + Accessibility)
cargo run --release -- --bench-reflex --seconds 30
```

The task benchmark uses the model in your config. It drives the real mouse
and keyboard, so run it in Docker to keep your own screen free:

```sh
scripts/bench-tasks-docker.sh                      # all 14 tasks once
scripts/bench-tasks-docker.sh --only form,drag --repeat 3
BENCH_TOOL_PROTOCOL=native scripts/bench-tasks-docker.sh   # try native tool calls
```

The script builds the app in the container, mounts only your model's key
file (read-only), and writes the results, a screenshot of the screen as each
task ended and the agent's transcripts to `target/bench-tasks/`. On a Mac
you can also run `cargo run --release -- --bench-tasks` directly; keep your
hands off the mouse while it runs (moving it pauses the agent).

A task that pauses for your OK, such as the send task, gets that OK only in
the container: the script sets `OPEN_SKYDIVE_BENCH_SANDBOX=1`. Run directly,
the benchmark uses your own mouse and keyboard, and an OK given for you
could approve a send or a delete in another app. So there the task is
stopped at the pause and listed as held, which counts as not passed.

`aim_probe` prints one line per click, then a summary:

```
AIM e2  HIT  at (364,551) off (-0,+3) target="e2"
AIM SUMMARY asked 8 clicks 8 hits 8 no-point 0 wrong-square 0 median error 5px
```

Other options:

| Option | What it does |
|---|---|
| `PROBE_ASK` | the request per square; `{t}` is replaced by the square (default `Click the square {t}.`) |
| `PROBE_LANDMARKS="Name@x,y;…"` | asks the model to point at these named texts before the squares |
| `PROBE_LANDMARK_FRAME` | shows the landmarks on a different screenshot |
| `PROBE_SPACE=image` | pixel coordinates instead of 0–1000 |
| `PROBE_SIDE=black` | score against the board from black's side (`chess.html?black=1`) |
| `PROBE_DELAY_MS`, `PROBE_COPIES` | wait before asking, or send the frame several times |

To play it in a real live call, open `bench/chess.html?plain=1` in your
browser and say “play e2 to e4”. The page counts clicks, moves and wasted
clicks.

## Timings from real use

Every action the agent runs (typed tasks and live calls) appends one line to
`timings.jsonl` in the data folder (`~/Library/Application Support/open-skydive/`
on macOS): the tool, its target, how long it took, how it ended, and for clicks
whether it was an Accessibility press or a pointer click. Live `find` calls are
logged too. To see p50, p90 and max per tool:

```sh
"/Applications/Open Skydive.app/Contents/MacOS/open-skydive" --timings
```

The file starts over past 5 MB; the previous one is kept as `timings.jsonl.1`.
