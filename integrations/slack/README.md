# Slack channels for Open Skydive

`slack_mcp.py` is a small MCP server with one tool, `open_channel`. It opens a
channel in the Slack app by name, and it presses no key and clicks nothing.

Done through the screen, opening a channel takes Slack's quick switcher: a
shortcut, the name typed, Enter. That is three steps for the model to get
right. This server opens the channel with Slack's own link,
`slack://channel?team=...&id=...`, in one step.

## What you can say

- "Open the checkout channel in Slack."
- "Open channel 42."
- "Open this epic's feature channel in Slack." The model finds the epic in
  the session you last worked with (see `integrations/rex`).

"This epic" works when the session's text names its epic. In one call of
six minutes the right channel was opened eight times of eight, after a
message, after a switch and after a question, with two sessions in turn.
When the session names no epic, the model says so or opens the channel
that fits the session's title. Before the Rex server reminded it, it had
opened the channel of the session before.

The server only opens channels. It sends, writes and reads no message, and
it tells the model so: asked to "send the message in Slack", the model is
to say that this cannot be done from here, and to open no channel. In a
test call it had opened #general for that sentence, a channel nobody had
named. If you have a message typed in another channel, that takes you away
from it.

The tool finds a channel by its whole name, by words of its name or of what
it is about, or by the number in its name. When several channels fit it
opens none and names them. When none fits it lists the channels it knows,
so a name that was heard wrong can be put right.

## The channel file

Slack's link needs the channel's ID, and the ID cannot be read from the
screen. So the server reads a file that you keep:

```json
{
  "team": "T0AAAAAAAA1",
  "channels": [
    {"name": "ft-42-login", "id": "C0AAAAAAA42", "about": "Login: send the user to the login page"}
  ]
}
```

`team` is the workspace's ID. `about` is optional: words in it find the
channel too. A channel in another workspace can carry its own `"team"`.
With `"archived": true` a channel is only opened when no channel in use
fits, and it is left out of the list of channels.

The file is only as new as its last change. A channel made after that is
not in it. When a channel is not found and the file is a day old or more,
the tool says how old it is, so that the model can tell you why.

You find the IDs in Slack: a channel's link ends in its ID
(`.../archives/C0AAAAAAA42`), and the workspace's ID is in the address of
Slack in a browser (`app.slack.com/client/T0AAAAAAAA1/...`).

Only an ID gets into the link. An entry whose ID does not look like one is
left out.

## Set it up

```toml
[[mcp.servers]]
name = "slack"
command = "python3"
args = ["/path/to/open-skydive/integrations/slack/slack_mcp.py"]

[mcp.servers.env]
SLACK_CHANNELS = "/path/to/slack-channels.json"
```

To keep the model from typing in Slack, add `drives = ["Slack"]` under
`name`. While Slack is in front, Open Skydive then refuses the model's own
typing and key tools. In a test call the model typed a message of its own
making into a channel and pressed Enter. With the setting, opening a
channel still works. Writing a message by voice does not, because this
server has no tool for it.

Without `SLACK_CHANNELS` the file is `~/.config/open-skydive/slack-channels.json`.
With `SLACK_MCP_DRY = "1"` the server says what it would open and opens
nothing, for trying it out.

```sh
python3 -m unittest discover integrations/slack
```
