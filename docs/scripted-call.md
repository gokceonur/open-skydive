# A whole call without a voice

The probes in `src/agent/live.rs` talk to the live model with a copy of the
parts of a call that matter. They do not run the call itself. Three switches
let the real app run a real call where nobody is present.

| Set this | What it does |
|---|---|
| `OPEN_SKYDIVE_MIC_SCRIPT=<file>` | The microphone reads a script. Each line is spoken by the system voice; `wait 8` is eight seconds of silence; a line that starts with `#` is skipped. |
| `OPEN_SKYDIVE_MIC_VOICE=<name>` | The voice that speaks, "Yelda" if unset. |
| `OPEN_SKYDIVE_SCREEN_STILL=<picture>` | A picture stands in for the screen. A Mac with its lid closed has no display to capture, and a call ends without frames. |
| `OPEN_SKYDIVE_HANDS_OFF=1` | Nothing is clicked, typed, opened or closed on the screen. The model is told so. Tools of connected servers still run. |

The scripted microphone uses the `say` command, so it works on macOS only.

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
