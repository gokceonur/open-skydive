#!/usr/bin/env python3
"""An MCP server that opens a Slack channel by name, without a key press.

Done through the screen, opening a channel takes the quick switcher: a
shortcut, the name typed, Enter. This server opens the channel with Slack's
own link instead (slack://channel?team=...&id=...), which needs the
channel's ID. The IDs come from a file the user keeps: see README.md.

It speaks MCP over stdin and stdout, one JSON message per line, and needs
nothing but Python's standard library.
"""

import json
import os
import platform
import re
import subprocess
import sys
import time

NAME = "slack"
VERSION = "0.1.0"
PROTOCOL = "2025-06-18"

# What an ID in the file must look like. The link is built from the file,
# and nothing but an ID may get into it.
TEAM_ID = re.compile(r"^[TE][A-Z0-9]{6,14}$")
CHANNEL_ID = re.compile(r"^[CGD][A-Z0-9]{6,14}$")
# From this length on a word also fits a longer one that begins with it
# ("checkout" fits "checkout'u"). A shorter word has to be the same.
SAME_WORD = 4
# Endings of three letters that a Turkish word may carry ("testler").
ENDINGS = {"lar", "ler", "dan", "den", "tan", "ten", "nın", "nin", "nun", "nün", "yla", "yle", "ına", "ine"}
# Words that name no channel.
SMALL_WORDS = {
    "the", "and", "for", "of", "on", "in", "to", "is", "a", "an", "ft", "channel", "slack",
    "ve", "bir", "bu", "şu", "ile", "için", "kanal", "kanalı", "kanalını", "kanalına",
}

INSTRUCTIONS = (
    "To open a channel in Slack, call open_channel with the channel's name, some words of it, or the number "
    "in its name. It opens in the Slack app at once: do not press keys or click in Slack for that. A feature "
    "channel is named after its epic: ft-<the epic's number>-<the epic's name>. A task has another number "
    "than its epic. When the user says 'this epic' (bu epic), find the epic's number or name in the session "
    "you last worked with, and pass that. "
    # In a call of a test set the user said "Slack'teki mesajı gönder",
    # and the model opened #general, a channel nobody had named. Where
    # the user has a message typed in another channel, that takes them
    # away from it.
    "This server only opens channels: it sends, writes and reads no message. When the user asks to send or "
    "write a message in Slack, tell them that this cannot be done from here, and open no channel for it. "
    "Open a channel only when the user asks to open, show or go to one, and never one that you picked yourself."
)


class Refused(Exception):
    """Nothing was opened, with a message the model can pass on."""


def words(text):
    """The words of `text`, in lower case, without the signs around them."""
    out = []
    for word in re.split(r"[\s\-_/#]+", str(text)):
        word = word.strip(".,!?;:…'\"“”‘’()[]").replace("İ", "i").casefold().replace("\u0307", "")
        if word:
            out.append(word)
    return out


def load(path):
    """The team's ID and the channels in the file at `path`. A channel with
    a bad ID, or without a name, is left out."""
    try:
        with open(path) as f:
            data = json.load(f)
    except (OSError, ValueError):
        return "", []
    team = data.get("team", "")
    channels = []
    for channel in data.get("channels", []):
        if not isinstance(channel, dict) or not channel.get("name") or not CHANNEL_ID.match(str(channel.get("id", ""))):
            continue
        channels.append({
            "name": str(channel["name"]).lstrip("#"),
            "id": channel["id"],
            "about": str(channel.get("about", "")),
            "team": str(channel.get("team") or team),
            "archived": bool(channel.get("archived")),
        })
    return team, [c for c in channels if TEAM_ID.match(c["team"])]


def found(query, channels):
    """The channels that `query` names. A number in it names the channels
    with that number in their name. Otherwise every word of it has to begin
    like a word of the channel's name or of what the channel is about."""
    asked = words(query)
    if not asked:
        return []
    exact = [c for c in channels if c["name"].casefold() == str(query).strip().lstrip("#").casefold()]
    if exact:
        return exact
    numbers = [w for w in asked if w.isdigit()]
    if numbers:
        return [c for c in channels if all(n in words(c["name"]) for n in numbers)]
    # "Slack'te" is "slack" with an ending: as small a word.
    asked = [w for w in asked if w not in SMALL_WORDS and re.split("['’]", w)[0] not in SMALL_WORDS]
    if not asked:
        return []

    def alike(part, word):
        """Whether the word the user said is this word of the channel: the
        same, its beginning ("check" for "checkout"), or it with an ending
        ("footer'ı", "yönlendirme" for "yönlendir"). "cookbook" is not "cook"
        and "cartoon" is not "cart"."""
        if part == word:
            return True
        if len(word) >= SAME_WORD and part.startswith(word):
            return True
        ending = word[len(part):]
        return len(part) >= SAME_WORD and word.startswith(part) and (ending[:1] in "'’" or len(ending) <= 2 or ending in ENDINGS)

    def has(channel, word):
        return any(alike(part, word) for part in words(channel["name"] + " " + channel["about"]))

    return [c for c in channels if all(has(c, word) for word in asked)]


def link(channel):
    return f"slack://channel?team={channel['team']}&id={channel['id']}"


def start(url):
    """Hand `url` to the system, which passes it to Slack."""
    command = ["/usr/bin/open", url] if platform.system() == "Darwin" else ["xdg-open", url]
    done = subprocess.run(command, capture_output=True, text=True, timeout=10)
    if done.returncode != 0:
        raise Refused("Slack could not be opened: " + ((done.stderr or done.stdout).strip() or "the system refused the link"))


class Slack:
    def __init__(self, path=None, opener=None, now=time.time):
        self.path = path or os.environ.get("SLACK_CHANNELS") or os.path.expanduser("~/.config/open-skydive/slack-channels.json")
        # SLACK_MCP_DRY: say what would open, and open nothing (for probes).
        dry = os.environ.get("SLACK_MCP_DRY")
        self.opener = opener or ((lambda url: None) if dry else start)
        self.now = now

    def age(self):
        """What to say about how old the list of channels is, when that may
        be why a channel was not found: the list is a file somebody wrote,
        and a channel made after that is not in it."""
        try:
            days = int((self.now() - os.path.getmtime(self.path)) // 86400)
        except OSError:
            return ""
        if days < 1:
            return ""
        return f" The list of channels was last changed {days} day{'s' if days != 1 else ''} ago: a channel made since then is not in it, and the user has to add it."

    def open_channel(self, args):
        query = str(args.get("name", "")).strip()
        _, channels = load(self.path)
        if not channels:
            raise Refused(f"no channels are known: the file {self.path} is missing or empty. The user fills it in.")
        if not query:
            raise Refused("say which channel: its name, some words of it, or the number in its name.")
        hits = found(query, channels)
        # A channel that is still in use comes before archived ones.
        if len(hits) > 1 and any(not c["archived"] for c in hits):
            hits = [c for c in hits if not c["archived"]]
        if len(hits) == 1:
            self.opener(link(hits[0]))
            return f"opened #{hits[0]['name']} in Slack. That is done: do not call again for it."
        # When nothing fits, the channels in use are the ones worth naming.
        known = [c for c in channels if not c["archived"]] or channels
        listed = "; ".join(f"#{c['name']}" + (f" ({c['about']})" if c["about"] else "") for c in (hits or known)[:20])
        if hits:
            raise Refused(f'{len(hits)} channels fit "{query}": {listed}. Ask the user which one, or call again with its number.')
        raise Refused(
            f'no channel fits "{query}". If it is the number of a task, its epic has another number. '
            f"The channels are: {listed}. If one of them is clearly the one that was meant, call again with it. "
            "If you cannot tell which one, ask the user. Do not guess." + self.age()
        )


TOOLS = [
    {
        "name": "open_channel",
        "description": (
            "Open a channel in the Slack app, by its name, some words of its name, or the number in its name "
            "(a feature channel ft-42-... is found by 42). No key is pressed and nothing is clicked. It only "
            "opens: it sends no message. Call it only when the user asks to open, show or go to a channel."
        ),
        "inputSchema": {
            "type": "object",
            "properties": {"name": {"type": "string", "description": "The channel's name, words of it, or its number"}},
            "required": ["name"],
        },
        "annotations": {"readOnlyHint": True},
    },
]


def handle(slack, message):
    """The answer to one MCP message, or None when it needs no answer."""
    method, ident = message.get("method"), message.get("id")
    if ident is None:
        return None
    if method == "initialize":
        asked = (message.get("params") or {}).get("protocolVersion") or PROTOCOL
        result = {
            "protocolVersion": asked,
            "capabilities": {"tools": {}},
            "serverInfo": {"name": NAME, "version": VERSION},
            "instructions": INSTRUCTIONS,
        }
    elif method == "ping":
        result = {}
    elif method == "tools/list":
        result = {"tools": TOOLS}
    elif method == "tools/call":
        params = message.get("params") or {}
        if params.get("name") != "open_channel":
            return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32602, "message": f"no tool named {params.get('name')}"}}
        try:
            text, failed = slack.open_channel(params.get("arguments") or {}), False
        except Refused as e:
            text, failed = str(e), True
        result = {"content": [{"type": "text", "text": text}], "isError": failed}
    else:
        return {"jsonrpc": "2.0", "id": ident, "error": {"code": -32601, "message": f"unknown method {method}"}}
    return {"jsonrpc": "2.0", "id": ident, "result": result}


def main():
    slack = Slack()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except ValueError:
            continue
        answer = handle(slack, message)
        if answer is not None:
            sys.stdout.write(json.dumps(answer, ensure_ascii=False) + "\n")
            sys.stdout.flush()


if __name__ == "__main__":
    main()
