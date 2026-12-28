# A whole call without a voice

The probes in `src/agent/live.rs` talk to the live model with a copy of the
parts of a call that matter. They do not run the call itself. Three switches
let the real app run a real call where nobody is present.

| Set this | What it does |
|---|---|
| `OPEN_SKYDIVE_MIC_SCRIPT=<file>` | The microphone reads a script. Each line is spoken by the system voice; `wait 8` is eight seconds of silence; a line that starts with `#` is skipped. `{code}` in a line becomes the number on the review card that waits at that moment. `play file.m4a` plays a recording. |
| `OPEN_SKYDIVE_MIC_VOICE=<name>` | The voice that speaks, "Yelda" if unset. |
| `OPEN_SKYDIVE_SCREEN_STILL=<picture>` | A picture stands in for the screen. A Mac with its lid closed has no display to capture, and a call ends without frames. Write the file anew during the call and the screen "changes" to the new picture. |
| `OPEN_SKYDIVE_HANDS_OFF=1` | Nothing is clicked, typed, opened or closed on the screen, and the screen's own text is not read. The model is told so. Tools of connected servers still run, and a skill is still read. |
| `OPEN_SKYDIVE_FRONT_APP=<name>` | The app the picture shows in front, such as `Rex`. A server's `drives` setting then applies as if that app were in front. Read only together with `OPEN_SKYDIVE_HANDS_OFF`. |
| `OPEN_SKYDIVE_CONTEXT_TRIGGER=16000:12000` | The server drops the oldest turns once the context holds the first number of tokens, and keeps the second; the second may be left out. Without this it drops them at four fifths of the model's window, which a call reaches after a long time. A call then shows in minutes what it does after such a drop. The server takes 5,000 or more. The instructions and tools alone are about 6,400 tokens: with `12000` nothing else is kept. |

The scripted microphone uses the `say` command, so it works on macOS only.

The sounds of the spoken lines are made ahead, from the start of the call
on and in the script's order. A line begins after as much silence as its
sound took to make, and after one second at most. On a machine under load
`say` is slow, and each line was late by several seconds. Now a line is on
time as long as the sounds are made faster than the script asks for them.
If a line's sound is not there when that silence is over, the line begins
as soon as the sound is there. A line with `{code}` and a `play` line are
made when their turn comes, so they are still late under load.

## Example

```sh
OPEN_SKYDIVE_CONFIG_DIR=/path/to/a/test/config \
OPEN_SKYDIVE_DATA_DIR=/path/to/a/test/data \
OPEN_SKYDIVE_MIC_SCRIPT=call.txt \
OPEN_SKYDIVE_SCREEN_STILL=screen.jpg \
OPEN_SKYDIVE_HANDS_OFF=1 \
target/release/open-skydive --listen 2> call.log
```

Use a config of its own for this: one whose servers cannot do harm. The Rex
server can be pointed at `integrations/rex/fake_rex.py`, and the Slack
server opens nothing with `SLACK_MCP_DRY=1`. The call's log goes to stderr.
Stop the app when the log says "the script is over".

In a scripted call the log also has what the app heard and what the user
was shown, in lines that start with `live: heard:` and `live: shown:`.

## With your own voice

The system voice is not your voice, and how well a call hears you decides
most of how well it works. A script line `play recording.m4a` plays a
recording instead of speaking a line. The file can be anything `afconvert`
reads, such as a voice memo. Its path is taken from the script's folder.

Record once, with the pauses you would make in a call:

```
# script.txt
play my-call.m4a
wait 25
```

The same recording can then be played after every change, and the
`live: heard:` lines show what was understood each time.

The lightest way to see how a call hears you needs no recording at all.
Start the app with `OPEN_SKYDIVE_LOG_SPEECH=1` and use it as you always do:
the log in the terminal then has a `live: heard:` line for each sentence
and a `live: shown:` line for each answer. Nothing is written to a file.

A real call can be the recording. With this in `config.toml` the app keeps
the microphone's sound of each live call:

```toml
[privacy]
keep_call_audio = true
```

The files are WAV files in the data folder's `recordings`, named for the
time the call started, readable only by their owner. They stay on this
computer. Nothing is kept unless you set this, and the Settings window
says so while it is on. A kept call holds everything the microphone heard,
so delete what you do not want to keep.

## What one run showed

A script of six sentences, against the stand-in Rex and made-up Slack
channels:

1. A message was dictated in two pieces. The second piece was added by the
   app, not by the model.
2. The model tried to send before the user said so, twice. Both were refused.
3. After "gönder" the message was sent, with both pieces.
4. Nine seconds later the news that the session had finished reached the
   model, with no one asking.
5. "Open this epic's feature channel in Slack" was one tool call, with the
   epic's number, and no key press.
6. "İzin ver" answered a permission prompt. The model wrote "1" as the
   user's words; the server went by the sentence the app had heard.

## Against the real Rex

The Rex server can also work on the real Rex in such a call, limited to
one group of sessions. `REX_ONLY` in its `env` names the groups it may
see. The other sessions do not exist for it, so their text cannot reach
the model.

One run used a Rex session made for it, with Claude Code in an empty
folder that held a list of three fruits:

| Spoken | What happened |
|---|---|
| "Which sessions are open?" | Two were listed: the two tabs of the session made for the run. |
| "Show the Claude Code session" | Rex's own data named that tab as the active one afterwards. |
| A message in two pieces, then "gönder" | Claude Code got one message with both pieces and answered it. |
| (silence) | Six seconds later the user was told what Claude had answered. |
| "Add a banana to the file", then "gönder" | Claude Code asked for permission to change the file. Four seconds later the user was told that it asks, and what for. |
| "Evet, izin ver" | The prompt was answered with "Yes" and the file was changed. |
| (silence) | Four seconds later the user was told: the banana is added, and the file now has four fruits. |

## The review card

In a watch-only call an action that sends, pays or deletes still gets its
review card. Whatever the answer, the action is not done. So a script can
try the card and its spoken answer. A person reads the number from the
card; a script writes `{code}`:

```
Ekrandaki Gönder butonuna tıkla
wait 7
evet
wait 5
evet {code}
```

One run, with a picture of a message window as the screen:

| Spoken at the card | What the card did |
|---|---|
| "evet" | Nothing. It went on waiting. |
| "evet" and the card's number | Approved. |
| "evet 5" at the next card, a wrong number | It locked: no spoken approval from then on. |
| "evet" and the right number, after that | Nothing, because the card was locked. |
| "hayır" | Cancelled. |

