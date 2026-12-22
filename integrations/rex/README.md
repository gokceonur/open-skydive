# Rex sessions for Open Skydive

`rex_mcp.py` is a small MCP server. It lets the model work with the terminal
sessions in [Rex](https://www.superlogical.com/rex) through the `rex` command.
Most of those sessions run Claude Code, so in a call you can say:

- "Go to the payment page tab."
- "What did Claude say in the login session? Sum it up."
- "Which session is waiting for me?"
- "Tell Claude to fix the card field first, then run the tests."

Without it the model has to read small terminal text from a screenshot and
guess which key switches a tab.

## Tools

| Tool | What it does |
|---|---|
| `sessions` | Lists every terminal: number, title, program, state, group, folder. |
| `show` | Brings one to the front in Rex. |
| `read` | Returns the newest text of one, for the model to sum up. |
| `draft` | Writes a message into one's prompt. Does not press Enter. |
| `send` | Presses Enter on the draft. |

## Sending is two steps

A message heard wrong and sent to a coding agent can do damage. So the model
cannot send in one step:

1. `draft` writes the text into the prompt and shows the session. You read it.
2. You say "send". The model calls `send`, which presses Enter.

`send` is refused when nothing was drafted in that session, and for the first
two seconds after a draft. The app also shows its review countdown before
`send` runs, because the tool is marked as one that changes something.

A new draft replaces the last one. If you go on talking, the model drafts
again with all of it.

## What the server refuses

Text sent to a terminal can act as key presses, so the server is strict:

- A draft is plain text on one line. Control characters, such as Escape and
  Enter, are removed, and so are characters that show nothing.
- Where the program supports it, the draft goes in as a paste. A program
  reads a paste as text, never as keys.
- Nothing is written into a session that is asking you something, such as a
  permission prompt. Anything typed there would be the answer. `send` is
  refused there too, because Enter would be the answer.
- Nothing is written into a program without a prompt, such as an editor or a
  pager. Only Claude Code, Codex and the common shells are accepted.
- `send` is refused when the program in the session changed after the draft.

## Set it up

It needs Python 3 and the `rex` command. Add the server to `config.toml`:

```toml
[[mcp.servers]]
name = "rex"
command = "python3"
args = ["/path/to/open-skydive/integrations/rex/rex_mcp.py"]
```

Restart Open Skydive. The server appears under MCP servers in Settings, with five tools.

## What leaves your computer

`read` gives the model the text of a terminal, and the model runs at your
realtime provider. Ask it to read a session only if that text may go there.
`sessions` gives it the titles, programs and folder names of every session.

## Try it without Rex

`fake_rex.py` answers like `rex` with four made-up sessions and changes
nothing. Set `REX_BIN` to its path in the server's `env`. The tests use the
same idea:

```sh
python3 -m unittest discover integrations/rex
```
