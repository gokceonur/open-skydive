"""Tests for rex_mcp.py. Run: python3 -m unittest discover integrations/rex"""

import contextlib
import io
import json
import os
import random
import unittest

import rex_mcp


# When the stand-in's waiting session began to ask: long ago.
ASKED = "2020-01-01T00:00:00+00:00"


class FakeRex:
    """A Rex with two sessions and three panes. It keeps what is typed into
    each prompt, as a terminal does, and records what was run."""

    def __init__(self):
        self.ran = []
        self.fronted = 0
        self.screens = {"b1": "● Done. The tests pass.\n\n\n\n╭────╮\n", "b2": "", "b3": "$ ls\nnotes.txt\n"}
        self.status = {"b1": [{"state": "done"}], "b2": [{"state": "blocked", "kind": "permission", "updated_at": ASKED}], "b3": []}
        self.programs = {"b1": "claude", "b2": "claude", "b3": "zsh"}
        # Claude Code takes a paste as text; this shell does not.
        self.pastes = {"b1": True, "b2": True, "b3": False}
        self.signs = {"b1": "❯ ", "b2": "❯ ", "b3": "$ "}
        self.prompts = {"b1": "", "b2": "", "b3": ""}
        self.titles = {"b1": "Fix the login bug", "b2": "Login page review", "b3": ""}
        # Block to the process ID in front, where it is not the pane's own.
        self.front = {}
        self.typed = []
        # Screens to show first, one per look, before the real one.
        self.looks = {}
        # Block to what Claude Code suggests in its empty prompt, in grey.
        self.suggests = {}
        # A label that Claude Code draws in the top rule of a session's
        # input box, by block: "──────── side-note 2 ─".
        self.box_labels = {}
        # Sessions where Escape closes what is asked.
        self.closes = set()
        # A prompt that Ctrl+U does not empty.
        self.stuck = set()
        # Sessions that Escape does not stop.
        self.deaf = set()
        # Block to what its program reports after Escape, in place of
        # "idle": a list of records, or "unreadable" when Rex cannot say.
        self.after_escape = {}
        self.unreadable = set()
        # Whether this Rex reads the panes of a group with one call (`rex
        # do`, see READS_PANES). An older Rex does not. With
        # REX_TEST_AT_ONCE=1 every test runs against a Rex that does: the
        # whole file passes both ways.
        self.at_once = os.environ.get("REX_TEST_AT_ONCE") == "1"
        self.asked = []

    def _block(self, args):
        return args[args.index("-b") + 1]

    def run(self, *args, timeout=10, input=None):
        self.ran.append(args)
        if args[0] in ("send", "send-key", "capture"):
            assert "-s" in args, "a pane in another session needs its session"
            block = self._block(args)
        if args[0] == "send":
            self.typed.append((block, input))
            self.prompts[block] += input.replace(rex_mcp.PASTE_START, "").replace(rex_mcp.PASTE_END, "")
        elif args[0] == "send-key":
            if "ctrl+u" in args and block not in self.stuck:
                self.prompts[block] = ""
            if "enter" in args:
                self.prompts[block] = ""
            if "escape" in args and block in self.closes:
                # A dialog or a question that Escape closes.
                self.status[block] = [{"state": "idle"}]
                self.looks.pop(block, None)
            if "escape" in args and block not in self.deaf and self.status[block] == [{"state": "working"}]:
                # Claude Code stops its work and keeps what is typed.
                then = self.after_escape.get(block, [{"state": "idle"}])
                if then == "unreadable":
                    self.unreadable.add(block)
                else:
                    self.status[block] = then
        elif args[0] == "capture":
            vt = "--format=vt" in args
            if self.looks.get(block):
                # (A look with its control sequences is the same picture:
                # it uses up none.)
                return self.looks[block][0] if vt else self.looks[block].pop(0)
            # Claude Code shows more below its prompt; a shell does not.
            below = "\n── status ──\n" if self.programs[block] == "claude" else ""
            if vt and self.programs[block] == "claude" and self.signs[block]:
                # (With no mark, as a test sets it for a message that is
                # taller than the screen, the top of the box is not on the
                # screen either: the plain picture below.)
                # Claude Code's input box as a real session drew it: a
                # rule, the mark with a no-break space, the text, a rule,
                # the status. In an empty prompt its own suggestion, dim.
                rule = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 40 + "\x1b[0m\n"
                inside = self.prompts[block]
                if not inside and self.suggests.get(block):
                    inside = "\x1b[0m\x1b[2m" + self.suggests[block] + "\x1b[0m"
                top = rule
                if self.box_labels.get(block):
                    label = self.box_labels[block]
                    top = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * max(8, 37 - len(label)) + " " + label + " ─\x1b[0m\n"
                return self.screens[block] + "\n" + top + "❯\xa0" + inside + "\n" + rule + "  \x1b[2mstatus\x1b[0m\n"
            return self.screens[block] + self.signs[block] + self.prompts[block] + below
        return ""

    def json(self, *args):
        self.asked.append(args[:3] if args[:2] == ("block", "call") else args[:1])
        if args[0] == "do":
            if not self.at_once:
                raise rex_mcp.RexError('unknown command "do" for "rex"')
            return self.do(args)
        if args[:2] == ("session", "ls"):
            return {"sessions": [{"session_id": "s1", "label": "work"}, {"session_id": "s2", "label": "home"}]}
        if args[:2] == ("window", "ls"):
            term = "com.superlogical.terminal.shell"
            if args[3] == "s1":
                return {"windows": [
                    {"window_id": "w1", "layers": [{"blocks": [{"block_id": "b1", "flavor": term}]}]},
                    {"window_id": "w2", "layers": [{"blocks": [{"block_id": "b2", "flavor": term}, {"block_id": "x", "flavor": "com.superlogical.fs"}]}]},
                ]}
            # This tab was given a name, and its one pane has the focus.
            return {"windows": [{"window_id": "w3", "label": "Notes tab", "focused_block_id": "b3", "layers": [{"blocks": [{"block_id": "b3", "flavor": term}]}]}]}
        if args[:2] == ("client", "ls"):
            return {"clients": [
                {"client_id": "cli", "info": {"kind": "cli"}},
                {"client_id": "app", "info": {"kind": "app"}, "session_ids": ["s1", "s2"]},
            ]}
        if args[:2] == ("block", "call"):
            assert "-s" in args, "a pane in another session needs its session"
            block = self._block(args)
            if block in self.unreadable:
                raise rex_mcp.RexError("rex could not read the block")
            if args[2] == "title":
                return {"title": self.titles[block]}
            if args[2] == "process":
                # The pane's own process is in front, unless a test puts
                # another one there (a script that a shell runs).
                front = {"pid": self.front.get(block, 1), "name": self.programs[block], "cwd": "/Users/me/src/app/"}
                return {"child": {"pid": 1, "name": self.programs[block]}, "foreground": front}
            if args[2] == "size":
                return {"columns": 80, "rows": 24}
            if args[2] == "modes":
                return {"modes": [{"name": "bracketed_paste", "number": 2004, "set": self.pastes[block]}]}
            if args[2] == "program_status":
                return {"records": self.status[block]}
        raise AssertionError(args)

    def do(self, args):
        """The answer of `rex do` with the script that reads the panes of
        one group: a row for each pane, or false where a method failed."""
        assert args[args.index("-e") + 1] == rex_mcp.READS_PANES and args[-1] == "--json", args
        given = json.loads(args[args.index("--args") + 1])
        assert given["session"] == args[args.index("-s") + 1], "the script runs in the group it reads"
        rows = []
        for block in given["blocks"]:
            try:
                rows.append({method: self.json("block", "call", method, "-s", given["session"], "-b", block) for method in rex_mcp.READ_AT_ONCE})
            except rex_mcp.RexError:
                rows.append(False)
            del self.asked[-len(rex_mcp.READ_AT_ONCE):]
        return rows

    def bring_to_front(self):
        self.fronted += 1

    def keys(self):
        return [r[5:] for r in self.ran if r[0] == "send-key"]


class Clock:
    def __init__(self):
        self.now = 100.0

    def __call__(self):
        return self.now


def sessions(lines="en"):
    """The lines for the user are English here, whatever the language of
    the sentence, so that each test reads in one language. Speaking has the
    tests for the other."""
    rex, clock = FakeRex(), Clock()
    return rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines=lines), rex, clock


def pasted(text):
    return rex_mcp.PASTE_START + text + rex_mcp.PASTE_END


class ManyRex(FakeRex):
    """A Rex with twenty more panes in its first session: every third one
    of them is at work."""

    def __init__(self):
        super().__init__()
        self.more = [f"m{at}" for at in range(1, 21)]
        for at, block in enumerate(self.more, 1):
            self.screens[block] = "● Done.\n"
            self.status[block] = [{"state": "working" if at % 3 == 0 else "done"}]
            self.programs[block] = "claude"
            self.pastes[block] = True
            self.signs[block] = "❯ "
            self.prompts[block] = ""
            self.titles[block] = f"Task {at}"

    def json(self, *args):
        found = super().json(*args)
        if args[:2] == ("window", "ls") and args[3] == "s1":
            term = "com.superlogical.terminal.shell"
            found["windows"] += [{"window_id": f"w-{block}", "layers": [{"blocks": [{"block_id": block, "flavor": term}]}]} for block in self.more]
        return found


class NamedManyRex(ManyRex):
    """The Rex with many tabs, each of the twenty with a name of its own."""

    def json(self, *args):
        found = super().json(*args)
        if args[:2] == ("window", "ls"):
            for window in found["windows"]:
                if window["window_id"].startswith("w-"):
                    window["label"] = "tab-" + window["window_id"][2:]
        return found


class TabsRex(FakeRex):
    """The same Rex with other names on its tabs: `labels` gives each
    tab's name, and an empty one takes the name away."""

    def __init__(self):
        super().__init__()
        self.labels = {"w1": "checkout-tests", "w2": "Login page review"}

    def json(self, *args):
        got = super().json(*args)
        if args[:2] == ("window", "ls"):
            for window in got["windows"]:
                if window["window_id"] in self.labels:
                    window["label"] = self.labels[window["window_id"]]
        return got


class ReadingAtOnce(unittest.TestCase):
    """The panes of a Rex group are read with one call (`rex do`). A real
    Rex with 59 panes took more than a second to answer three calls for
    each pane, every time a tool was called. One call for each group took
    a fifth of a second. (With REX_TEST_AT_ONCE=1 every test of this file
    runs against a Rex that has the call.)"""

    def new(self, at_once, rex=None, **more):
        rex, clock = rex or FakeRex(), Clock()
        rex.at_once = at_once
        return rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en", **more), rex, clock

    def test_one_call_for_each_group_reads_what_three_calls_for_each_pane_did(self):
        s, rex, _ = self.new(True)
        panes = s.refresh()
        self.assertEqual(rex.asked, [("session",), ("window",), ("window",), ("do",), ("do",)])
        old, slow, _ = self.new(False)
        self.assertEqual(old.refresh(), panes)
        self.assertEqual(len([asked for asked in slow.asked if asked[:2] == ("block", "call")]), 9)
        # The list and the names for the app are the same too.
        self.assertEqual(s.sessions({}), old.sessions({}))
        self.assertEqual(s.names_to_hear({}), old.names_to_hear({}))

    def test_the_panes_are_arguments_of_the_script_and_no_part_of_it(self):
        # The script is the same text for every Rex. It reads, and
        # calls nothing but the three methods the single calls asked.
        calls = []
        s, rex, _ = self.new(True)
        real = rex.json
        rex.json = lambda *args: calls.append(args) or real(*args)
        s.refresh()
        sent = [args for args in calls if args[0] == "do"]
        self.assertEqual([args[:4] for args in sent], [("do", "-s", "s1", "-e"), ("do", "-s", "s2", "-e")])
        for args in sent:
            self.assertEqual(args[4], rex_mcp.READS_PANES)
            self.assertEqual(args[5], "--args")
        self.assertEqual(json.loads(sent[0][6]), {"session": "s1", "blocks": ["b1", "b2"]})
        self.assertEqual(json.loads(sent[1][6]), {"session": "s2", "blocks": ["b3"]})
        script = rex_mcp.READS_PANES
        self.assertEqual(script.count("rex.call"), 1)
        self.assertIn('pcall(rex.call, "block.method", {session_id = rex.args.session, block_id = block, method = method})', script)
        self.assertIn('ipairs({"title", "process", "program_status"})', script)
        for word in ("write", "send", "key", "event", "close", "os.", "io."):
            self.assertNotIn(word, script)

    def test_an_older_rex_is_asked_pane_by_pane_and_not_tried_every_time(self):
        s, rex, clock = self.new(False)
        s.refresh()
        self.assertEqual(rex.asked.count(("do",)), 2)
        self.assertEqual(len([asked for asked in rex.asked if asked[:2] == ("block", "call")]), 9)
        # The next readings do not try again: each try costs a call.
        del rex.asked[:]
        s.refresh()
        s.find("1")
        self.assertEqual(rex.asked.count(("do",)), 0)
        # A minute later it tries once more: the call may have failed
        # for a reason that passed.
        clock.now += rex_mcp.AT_ONCE_AGAIN + 1
        rex.at_once = True
        del rex.asked[:]
        s.refresh()
        self.assertEqual(rex.asked, [("session",), ("window",), ("window",), ("do",), ("do",)])

    def test_a_pane_whose_row_is_not_whole_is_asked_by_itself(self):
        s, rex, _ = self.new(True)
        whole = rex.do

        def do(args):
            rows = whole(args)
            if "s1" in args:
                # No status in one row, and no row at all for the other.
                rows[0] = {key: value for key, value in rows[0].items() if key != "program_status"}
                rows[1] = False
            return rows

        rex.do = do
        panes = s.refresh()
        old, _, _ = self.new(False)
        self.assertEqual(panes, old.refresh())
        self.assertEqual(len([asked for asked in rex.asked if asked[:2] == ("block", "call")]), 6)
        # An answer that is no list of rows for the panes asked: every
        # pane of that group is asked by itself.
        for answer in ({}, [], [{}], "done", None, [False, False, False]):
            s, rex, _ = self.new(True)
            rex.do = lambda args, answer=answer: answer
            self.assertEqual(s.refresh(), old.refresh(), answer)
        # A table with nothing in it may come back as a list.
        s, rex, _ = self.new(True)
        rex.status["b3"] = []
        rex.do = lambda args: [dict(row, program_status=[]) if row["program_status"] == {"records": []} else row for row in whole(args)]
        self.assertEqual(s.refresh(), old.refresh())
        self.assertNotIn(("block", "call", "title"), rex.asked)

    def test_a_pane_that_rex_cannot_read_is_as_it_was(self):
        for at_once in (True, False):
            s, rex, _ = self.new(at_once)
            rex.unreadable.add("b1")
            pane = s.refresh()[1]
            self.assertEqual((pane["title"], pane["command"], pane["state"], pane["blocked"]), ("", "", "", False), at_once)

    def test_one_pane_is_read_again_with_one_call(self):
        s, rex, _ = self.new(True)
        s.refresh()
        del rex.asked[:]
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(s._look(1)["state"], "working")
        self.assertEqual(rex.asked, [("do",)])

    def test_only_the_named_groups_are_read(self):
        # A server kept to some groups (REX_ONLY) reads the panes of those
        # alone, as before.
        calls = []
        s, rex, _ = self.new(True, only="home")
        real = rex.json
        rex.json = lambda *args: calls.append(args) or real(*args)
        self.assertEqual([pane["block"] for pane in s.refresh().values()], ["b3"])
        s.names_to_hear({})
        sent = [args for args in calls if args[0] == "do"]
        self.assertEqual({args[2] for args in sent}, {"s2"})
        for args in sent:
            self.assertEqual(json.loads(args[6]), {"session": "s2", "blocks": ["b3"]})


class Listing(unittest.TestCase):
    def test_a_long_list_says_that_it_is_too_long_to_name(self):
        # A real Rex had about sixty panes open. Named one by one, the
        # answer to "hangi session'lar açık?" takes minutes to read.
        rex, clock = ManyRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.looks["b2"] = [PERMISSION] * 3
        listed = s.sessions({}).splitlines()
        # Every session is still in the list: the model finds one by its
        # title. The one with a prompt open stands once more at the end,
        # with what it asks, right above the note: in a call with 59
        # sessions the model named those that waited and said of none
        # what it asks.
        again = listed.index("The sessions with a prompt open, once more:")
        self.assertEqual(len([line for line in listed[1:again] if line[0].isdigit()]), 23)
        self.assertEqual(len(listed) - 1 - again, 3)
        self.assertEqual(listed[again + 1][:28], '2. "Login page review" — Cla')
        self.assertIn(listed[again + 1], listed[:again])
        self.assertTrue(listed[again + 2].startswith("   On its screen: ") and "touch probe-file.txt" in listed[again + 2])
        self.assertEqual(
            listed[-1],
            "(A note from Rex: 23 sessions are open. 1 of them waits for the user: 1 with a prompt open, 0 with an "
            "answer that ends in a question. 6 are at work. That is too many to name one by one. When the user asks "
            "which are open, say these counts. Then say each session that waits for the user by its title or by the "
            "name of its tab: the user knows it by that name, not by its number here. Say of each open prompt what "
            "it asks, whole, as it stands in the lines right above: the command or the question, and not only that "
            "it waits. The user may answer it right away, and has to know what they say yes to. Then ask which "
            "session they mean. Name more only when the user asks for a kind: those at work, those of a group or "
            "of a folder.)",
        )
        # The one question is in the list, the model is told to tell it,
        # and so the user counts as told of it.
        self.assertTrue(any(line.startswith("   On its screen: ") and "touch probe-file.txt" in line for line in listed))
        self.assertIn("b2", s.told_asks)
        # A short list has no such note.
        s, _, _ = sessions()
        self.assertNotIn("A note from Rex", s.sessions({}).splitlines()[-1])

    def test_a_finished_session_whose_answer_ends_in_a_question_is_marked(self):
        # Claude waits for a reply there as much as at a prompt, and its
        # program reports it as done like any other.
        s, rex, clock = sessions()
        rex.screens["b1"] = "● 48 tests passed.\n\n  Commit etmemi ister misin?\n\n"
        listed = s.sessions({}).splitlines()
        self.assertEqual(
            listed[1],
            '1. "Fix the login bug" — Claude Code, waiting for the user: Claude\'s answer ends in a question, read it to tell them what '
            '— group "work", tab 1 of 2, folder app',
        )
        self.assertIn("with a prompt open, or with an answer of Claude's that ends in a question: both wait for them.", listed[0])
        # The list says that it asks, not what: the user counts as told
        # of nothing, and their yes is no reply before it was read to them.
        self.assertIsNone(s.told)
        self.assertEqual(s.told_asks, {})
        clock.now += 3
        self.assertEqual(s.on_user_said({"text": "evet", "can_call": True}), "")
        self.assertEqual(rex.typed, [])
        self.assertEqual(rex.keys(), [])
        # An answer that asks nothing is not marked, and neither is a shell.
        rex.screens["b1"] = "● 48 tests passed.\n\n"
        rex.screens["b3"] = "$ echo ready?\nready?\n"
        listed = s.sessions({}).splitlines()
        self.assertNotIn("ends in a question", "\n".join(listed[1:]))

    def test_a_finished_session_is_looked_at_once_until_it_reports_again(self):
        s, rex, _ = sessions()
        rex.status["b1"] = [{"state": "done", "updated_at": "2020-01-02T00:00:00+00:00"}]
        rex.screens["b1"] = "● 48 tests passed.\n\n  Commit etmemi ister misin?\n\n"
        looks = lambda: len([ran for ran in rex.ran if ran[0] == "capture" and "b1" in ran])
        self.assertIn("ends in a question", s.sessions({}).splitlines()[1])
        seen = looks()
        self.assertEqual(seen, 1)
        self.assertIn("ends in a question", s.sessions({}).splitlines()[1])
        self.assertEqual(looks(), seen)
        # Claude answered again, and asks nothing now.
        rex.status["b1"] = [{"state": "done", "updated_at": "2020-01-03T00:00:00+00:00"}]
        rex.screens["b1"] = "● Committed.\n\n"
        self.assertNotIn("ends in a question", s.sessions({}).splitlines()[1])
        self.assertEqual(looks(), seen + 1)

    def test_a_long_list_looks_at_the_newest_finished_sessions_first(self):
        rex, clock = ManyRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.status["b2"] = [{"state": "done"}]
        for at, block in enumerate(rex.more, 1):
            rex.status[block] = [{"state": "done", "updated_at": f"2020-01-{at:02d}T00:00:00+00:00"}]
            rex.screens[block] = "● Done.\n\n  Devam edeyim mi?\n\n"
        # The limit is higher than any Rex seen so far has sessions. Here
        # it is sixteen, to see what a Rex beyond the limit gets.
        limit = rex_mcp.LOOKS_AT_DONE
        self.addCleanup(setattr, rex_mcp, "LOOKS_AT_DONE", limit)
        self.assertGreaterEqual(limit, 40)
        rex_mcp.LOOKS_AT_DONE = 16
        listed = s.sessions({}).splitlines()
        marked = [line.split('"')[1] for line in listed if line[0].isdigit() and "ends in a question" in line]
        # Sixteen screens in one call: the newest of the twenty, and none
        # of the two sessions without a time.
        self.assertEqual(marked, [f"Task {at}" for at in range(5, 21)])
        self.assertIn("16 of them wait for the user: 0 with a prompt open, 16 with an answer that ends in a question.", listed[-1])
        # The next list sees the rest.
        marked = [line.split('"')[1] for line in s.sessions({}).splitlines() if line[0].isdigit() and "ends in a question" in line]
        self.assertEqual(marked, [f"Task {at}" for at in range(1, 21)])

    def test_with_many_waiting_in_a_long_list_the_user_is_told_of_no_question(self):
        # The model is told to be short there, and would not tell what
        # each of them asks. A "yes" then presses no key before the
        # session was read to the user.
        rex, clock = ManyRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        for block in ["b2"] + rex.more[:3]:
            rex.status[block] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            rex.looks[block] = [PERMISSION] * 6
        listed = s.sessions({}).splitlines()
        self.assertNotIn("touch probe-file.txt", "\n".join(listed))
        self.assertEqual(len([line for line in listed if "What it asks is not given in a list this long" in line]), 4)
        self.assertEqual(s.told_asks, {})
        self.assertIn("4 of them wait for the user: 4 with a prompt open", listed[-1])
        self.assertIn("What a prompt asks is not given here: read that session, and tell the user what it asks, before they answer it.", listed[-1])
        self.assertNotIn("as it stands", listed[-1])
        self.assertNotIn("The sessions with a prompt open, once more:", listed)
        # Their yes is no answer: the app is given no call, and the
        # model's own call is refused.
        clock.now += 3
        self.assertNotIsInstance(s.on_user_said({"text": "evet", "can_call": True}), rex_mcp.Calls)
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_every_terminal_pane_is_listed_with_what_it_is_doing(self):
        s, rex, _ = sessions()
        rex.looks["b2"] = [PERMISSION] * 3
        listed = s.sessions({}).splitlines()[1:]
        self.assertEqual([line for line in listed if not line.startswith("   ")], [
            '1. "Fix the login bug" — Claude Code, done — group "work", tab 1 of 2, folder app',
            '2. "Login page review" — Claude Code, waiting for the user: permission to do something — group "work", tab 2 of 2, folder app',
            '3. "app" — zsh — group "home", tab named "Notes tab", folder app',
        ])
        # Under a session that asks stands its question, as its screen
        # shows it: the model tells the user from that, and the user
        # counts as told of exactly that.
        self.assertEqual(len(listed), 4)
        asks = listed[2]
        self.assertTrue(asks.startswith("   On its screen: Bash command / Create empty file probe-file.txt via touch"), asks)
        for part in ("Do you want to proceed?", "1. Yes", "4. No"):
            self.assertIn(part, asks)

    def test_the_names_the_user_may_say_are_given_and_nothing_is_kept(self):
        # With "rebase" in the app's word list and "rate limit" not, "Rate
        # limit session'ı" was written "Rebase session'ı". The app asks
        # for the names before a call, and adds them to that list.
        s, rex, _ = sessions()
        rex.titles["b2"] = "Login page\nreview"
        # The groups first. Then the name of every tab, the one whose
        # program reported last first. Then the titles, in the same
        # order. (The app takes the first sixty words. In a real Rex
        # with 60 tabs, half of the tab names had a word past the
        # sixtieth while each title came right after the name of its
        # tab. The tab's name is what Rex shows, and what the user says.)
        # Without the words this server acts on: "fix" changes a draft,
        # and "the" and "work" stand beside a word that sends or stops.
        self.assertEqual(s.names_to_hear({}).splitlines(), ["home", "Notes tab", "Login page review", "login bug"])
        tabs = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None)
        # A name with a sign in it is given as its parts: the app takes
        # such a word whole, and the user says one part of it. In a test
        # call with the tab "payment-webhook" in the list, "webhook
        # olanına izin ver" was written "Rebase kolonuna izin ver".
        self.assertEqual(tabs.names_to_hear({}).splitlines(), ["home", "Login page review", "checkout tests", "Notes tab", "login bug"])
        signs = TabsRex()
        signs.labels["w2"] = "payment-webhook_v2.api"
        signs.titles["b2"] = "Rapor: Fatura PDF'i, send-it kuyruğu"
        # A word that is acted on is left out whole ("send-it"), and an
        # ending after an apostrophe goes ("PDF'i").
        self.assertEqual(
            rex_mcp.Sessions(signs, Clock(), pause=lambda _: None).names_to_hear({}).splitlines(),
            ["home", "payment webhook v2 api", "checkout tests", "Notes tab", "Rapor Fatura PDF kuyruğu", "login bug"],
        )
        # No title stands before the name of a tab, however many there are.
        many = NamedManyRex()
        heard = rex_mcp.Sessions(many, Clock(), pause=lambda _: None).names_to_hear({}).splitlines()
        tab_names = {f"tab {block}" for block in many.more} | {"Notes tab"}
        titles = {many.titles[block] for block in many.more}
        self.assertTrue(tab_names <= set(heard) and titles <= set(heard), heard)
        self.assertLess(max(heard.index(name) for name in tab_names), min(heard.index(name) for name in titles), heard)
        # Asking changes nothing: no session has a number yet, and none counts as asked.
        self.assertEqual((s.panes, s.numbers, s.first_asked), ({}, {}, {}))
        # A word this server acts on is left out of a name: the app's list
        # makes the record of the user's speech prefer its words, and a
        # title must not make an unclear word come out as one that sends,
        # stops, answers or picks.
        rex.titles["b1"] = "Evet gönder: Slack'e iletildi mi, iki dosyayı sil"
        rex.titles["b2"] = "Stop the second OAuth retry"
        self.assertEqual(s.names_to_hear({}).splitlines()[2:4], ["OAuth retry", "Slack dosyayı"])
        # Of two sessions that reported, the newer one comes first.
        rex.status["b1"] = [{"state": "done", "updated_at": "2020-01-02T00:00:00+00:00"}]
        self.assertEqual(s.names_to_hear({}).splitlines()[2:4], ["Slack dosyayı", "OAuth retry"])
        rex.status["b1"] = [{"state": "done"}]
        for word in ("gönder", "gönderdim", "yolla", "evet", "hayır", "iki", "ikinci", "son", "sil", "tamam", "dur", "stop", "izin", "ver", "submit"):
            self.assertTrue(rex_mcp.acted_on(word), word)
        # The keys it presses and what it closes, with an ending or without.
        for word in ("esc", "escape", "enter", "press", "hit", "bas", "kapat", "close", "dialog", "esc'ye", "enter'a", "ESC’ye", "always"):
            self.assertTrue(rex_mcp.acted_on(word), word)
        # A sign around the word or inside it hides nothing.
        for word in ("*yolla*", "`submit`", "-ilet-", "_kabul_", "send-it", "yes.send.it", "(evet)", "İLET"):
            self.assertTrue(rex_mcp.acted_on(word), word)
        # An ending with no apostrophe before it, which the patterns take
        # too: "Escapee." alone pressed Escape. And what begins as a key does.
        for word in ("escapee", "escapea", "escapeye", "esca", "esce", "escye", "entera", "escaped", "escapes", "escalation", "Escapee."):
            self.assertTrue(rex_mcp.acted_on(word), word)
        # Behind a capital or a digit, with the signs gone, inside a longer
        # word, in plain letters, and in capitals with a plain I.
        for word in ("st-op", "autoSend", "pressEnter", "sub-mit", "x1stop", "22send", "autosend", "gonderildi", "gonder", "KALDIR", "ALTI", "HAYIR", "ONAYLIYORUM"):
            self.assertTrue(rex_mcp.acted_on(word), word)
        for word in ("login", "rate", "limit", "oauth", "retry", "araştırması", "kubernetes", "redis", "cache", "Slack'e", "GraphQL", "webhook", "ingress", "schema"):
            self.assertFalse(rex_mcp.acted_on(word), word)
        # A permission takes a verb alone as its yes, and a no in everyday
        # words as its no (see said_freely). So none of these words goes
        # to the app's list either: with a session called "Yap deploy",
        # an unclear word could come out as "yap", which is a yes.
        for table in (rex_mcp.TELLS_TO, rex_mcp.TELLS_NOT_TO, rex_mcp.SAYS_NO, rex_mcp.BEFORE_A_NO):
            for entry in table:
                for word in entry.split():
                    self.assertTrue(rex_mcp.acted_on(word), word)
        for said in ("yap", "etsin", "yapsın", "silmesin", "asla", "istemem", "etme"):
            self.assertIn(rex_mcp.said_freely(said) or rex_mcp.said_freely("kabul " + said), ("evet", "hayır"), said)
            self.assertTrue(rex_mcp.acted_on(said), said)
        rex.titles["b1"] = "Yap deploy etsin, asla silmesin"
        rex.titles["b2"] = "Review"
        self.assertEqual(s.names_to_hear({}).splitlines(), ["home", "Notes tab", "Review", "deploy"])

    def test_no_word_of_a_sentence_this_server_acts_on_is_given_as_a_name(self):
        # The patterns of the sentences that send, press Escape or open a
        # message, and every table of words beside them: a word that is
        # added to one of them is left out of the names with no change here.
        for pattern in (rex_mcp.SEND_SENTENCES, rex_mcp.ESCAPE_SENTENCES, rex_mcp.OPENER):
            for word in rex_mcp.runs(pattern.pattern):
                if len(word) >= 2:
                    self.assertTrue(rex_mcp.acted_on(word), word)
        # No single word that one of the sentence rules takes is given: the
        # rules themselves are asked, whatever the tables hold.
        for word in ("escapee", "Escapee.", "entera", "gönder", "submit", "dur", "send"):
            self.assertTrue(rex_mcp.says_send(word) or rex_mcp.asks_for_escape(word) or rex_mcp.asks_to_stop(word) or rex_mcp.acted_on(word), word)
            self.assertTrue(rex_mcp.acted_on(word), word)
        for said in ("bu mesajı gönder", "enter'a bas", "press enter", "esc'ye bas", "hit the escape key", "diyaloğu kapat", "close the dialog",
                     "evet", "izin ver", "ikinci seçenek", "sonuncusu", "Claude'u durdur", "stop Claude", "her zaman izin ver"):
            s, rex, _ = sessions()
            rex.titles["b1"] = said
            left = s.names_to_hear({}).splitlines()
            self.assertNotIn(said, left)
            for word in rex_mcp.runs(said):
                if len(word) >= 3:
                    self.assertNotIn(word, [piece for name in left for piece in rex_mcp.runs(name)], said)

        # A server kept to some sessions (REX_ONLY) gives the names of those
        # alone, as its list does. In a trial call with a scratch session, no
        # word of the titles of the user's own sessions leaves the Mac.
        only = rex_mcp.Sessions(FakeRex(), Clock(), pause=lambda _: None, only="home")
        self.assertEqual(only.names_to_hear({}).splitlines(), ["home", "Notes tab"])
        for outside in ("login", "bug", "review", "work"):
            self.assertNotIn(outside, only.names_to_hear({}).casefold())
        none = rex_mcp.Sessions(FakeRex(), Clock(), pause=lambda _: None, only="elsewhere")
        self.assertEqual(none.names_to_hear({}), "")
        # The app does not offer the tool to the model, as the description says.
        self.assertIn("names_to_hear", {t["name"] for t in rex_mcp.TOOLS})

    def test_the_list_says_that_what_a_session_does_is_on_its_screen(self):
        # Asked what a working session was doing, the model answered from
        # the list alone and made up what the work was.
        s, _, _ = sessions()
        head = s.sessions({}).splitlines()[0]
        self.assertIn("says only whether a session works, asks or is done", head)
        self.assertIn("read it before you tell the user", head)

    def test_the_session_last_worked_with_is_marked(self):
        # "This epic" and "this PR" are about its work.
        s, rex, _ = sessions()
        self.assertNotIn("last worked with", s.sessions({}))
        s.read({"session": "3"})
        listed = lambda: [line for line in s.sessions({}).splitlines() if not line.startswith("   ")]
        lines = listed()
        self.assertTrue(lines[3].endswith("the one you last worked with"), lines[3])
        self.assertEqual(len([l for l in lines if "last worked with" in l]), 1)
        s.show({"session": "1"})
        self.assertTrue(listed()[1].endswith("the one you last worked with"))
        s.draft({"session": "3", "text": "ls"})
        self.assertTrue(listed()[3].endswith("the one you last worked with"))

    def test_only_the_named_groups_exist_for_the_server(self):
        rex, clock = FakeRex(), Clock()
        asked, answer = [], rex.json
        rex.json = lambda *args: (asked.append(args), answer(*args))[1]
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, only=" Home ,nothing-by-this-name")
        self.assertEqual(s.sessions({}).splitlines()[1:], ['1. "app" — zsh — group "home", tab named "Notes tab", folder app'])
        # The other group cannot be reached by a title, a number or the group's name.
        for wanted in ("login", "2", "3", "work"):
            for tool in (s.read, s.show, s.draft, s.answer):
                with self.assertRaises(rex_mcp.RexError):
                    tool({"session": wanted, "text": "ls"})
        # Nothing was asked of Rex about the other group's panes.
        self.assertTrue(asked)
        self.assertEqual([call for call in asked + rex.ran if {"s1", "b1", "b2"} & set(call)], [])
        # A name that fits no group leaves nothing to see.
        none = rex_mcp.Sessions(FakeRex(), Clock(), pause=lambda _: None, only="elsewhere")
        self.assertEqual(none.sessions({}), "Rex has no terminal sessions open.")

    def test_a_pane_keeps_its_number_when_others_close(self):
        s, rex, _ = sessions()
        s.sessions({})
        original = rex.json

        def without_first_session(*args):
            answer = original(*args)
            if args[:2] == ("session", "ls"):
                answer["sessions"] = answer["sessions"][1:]
            return answer

        rex.json = without_first_session
        self.assertIn('3. "app"', s.sessions({}))

    def test_a_session_is_found_by_number_or_by_part_of_its_title(self):
        s, _, _ = sessions()
        self.assertEqual(s.find("2"), 2)
        self.assertEqual(s.find(" 2. "), 2)
        self.assertEqual(s.find("fix the LOGIN"), 1)
        self.assertEqual(s.find("home"), 3)
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match"):
            s.find("login")
        with self.assertRaisesRegex(rex_mcp.RexError, "no session has 'billing' in its title or in the name of its tab"):
            s.find("billing")
        # By the name of its tab too: the name the user sees in Rex.
        self.assertEqual(s.find("Notes tab"), 3)
        self.assertEqual(s.find("notes"), 3)

    def test_the_name_of_a_tab_stands_in_the_list_and_finds_the_session(self):
        # Rex shows this name on the tab. The title is what the program
        # in the pane wrote. A real Rex had a name on every tab, and for
        # most panes the two shared no word: "X tab'ına geç" named
        # something that the list did not have.
        s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
        listed = s.sessions({}).splitlines()
        self.assertEqual(listed[1], '1. "Fix the login bug" — Claude Code, done — group "work", tab 1 of 2 named "checkout-tests", folder app')
        # A tab named as its pane's title is not said twice.
        self.assertIn('2. "Login page review" — Claude Code, waiting for the user: permission to do something — group "work", tab 2 of 2, folder app', listed)
        self.assertEqual(listed[-1], '3. "app" — zsh — group "home", tab named "Notes tab", folder app')
        self.assertIn(
            "A session has its title, and its tab in Rex may have a name of its own: the user calls a session by either. "
            "When you speak of a session, use the name the user used for it.",
            listed[0],
        )
        self.assertEqual(s.find("checkout-tests"), 1)
        self.assertEqual(s.find("Checkout"), 1)
        # A name that fits the title of one and the tab of another: the user is asked.
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'login'"):
            s.find("login")
        # A whole name means its session, whatever else holds its words.
        rex = TabsRex()
        rex.labels = {"w1": "login", "w2": "login page"}
        other = rex_mcp.Sessions(rex, Clock(), pause=lambda _: None, lines="en")
        self.assertEqual(other.find("Login"), 1)
        self.assertEqual(other.find("login page"), 2)
        self.assertEqual(other.find("Login page review"), 2)
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'logi'"):
            other.find("logi")
        # Two tabs with one name: the user is asked.
        rex.labels = {"w1": "login", "w2": "login"}
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'login'"):
            other.find("login")
        # The tools take it as they take a title.
        self.assertIn('1. "Fix the login bug"', s.read({"session": "checkout-tests"}))
        self.assertIn("or of the name of its tab", rex_mcp.SESSION_ARG["description"])

    def test_the_model_is_told_the_name_of_the_tab_with_one_session(self):
        # A read, a session shown and news name one session. The user
        # knows it by what Rex shows on its tab, and "bu epic" may be
        # said in that name and not in the title.
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        self.assertTrue(s.read({"session": "1"}).startswith('1. "Fix the login bug", in the tab named "checkout-tests": Claude Code. It is done.'))
        self.assertTrue(s.show({"session": "1"}).startswith('showing 1. "Fix the login bug", in the tab named "checkout-tests".'))
        self.assertIn('Claude has finished in session 1. "Fix the login bug", in the tab named "checkout-tests". Tell the user now', s._finished_news(1))
        # A tab named as its pane's title is said once, and a tab with
        # no name is not spoken of.
        self.assertTrue(s.read({"session": "2"}).startswith('2. "Login page review": Claude Code.'))
        rex.labels["w1"] = ""
        self.assertTrue(s.read({"session": "1"}).startswith('1. "Fix the login bug": Claude Code.'))
        # The lines the user reads keep the short name.
        s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
        s.refresh()
        self.assertEqual(s.on_user_said({"text": "checkout-tests session'ına şunu yaz: run the tests"}), 'a message is begun in 1. "Fix the login bug": "run the tests"')

    def test_a_tab_that_was_named_anew_is_not_known_by_its_old_name(self):
        # The list of sessions may be minutes old. A sentence that names
        # a session by its tab begins a message there only if the tab
        # still has that name when the pane is read again.
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.refresh()
        self.assertEqual(s.on_user_said({"text": "checkout-tests session'ına şunu yaz: run the tests"})[:25], "a message is begun in 1. ")
        self.assertEqual(len(rex.typed), 1)
        said = {"text": "checkout-tests session'ına şunu yaz: run the tests"}

        def after(labels=None, fails=False):
            """What the sentence does when the tabs are named like this
            since the list was read."""
            rex, clock = TabsRex(), Clock()
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            s.refresh()
            rex.labels.update(labels or {})
            if fails:
                whole = rex.json
                rex.json = lambda *args: (_ for _ in ()).throw(rex_mcp.RexError("rex did not answer")) if args[:2] == ("window", "ls") else whole(*args)
            return s.on_user_said(said), rex.typed, s

        # The tab has another name now.
        line, typed, s = after({"w1": "billing"})
        self.assertEqual((line, typed), ("", []))
        self.assertEqual(s.panes[1]["tab_label"], "billing")
        # The name is another session's tab now: the message does not
        # go to the one that had it, and not to the other one unasked.
        line, typed, _ = after({"w1": "billing", "w2": "checkout-tests"})
        self.assertEqual((line, typed), ("", []))
        # Two tabs have the name now.
        line, typed, _ = after({"w2": "checkout-tests"})
        self.assertEqual((line, typed), ("", []))
        # Another session's title has the word now.
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.refresh()
        rex.titles["b2"] = "checkout page"
        self.assertEqual((s.on_user_said({"text": "checkout session'ına şunu yaz: run the tests"}), rex.typed), ("", []))
        # A Rex that cannot be read again: nothing is begun, and the
        # name of the tab stays what it was known to be.
        line, typed, s = after(fails=True)
        self.assertEqual((line, typed), ("", []))
        self.assertEqual(s.panes[1]["tab_label"], "checkout-tests")

    def test_a_title_does_not_take_the_name_of_another_sessions_tab(self):
        # A title is what the program in a pane wrote. A program that
        # writes the name of another session's tab there does not get
        # that session's messages: the user is asked which one.
        rex = TabsRex()
        rex.labels = {"w1": "billing", "w2": ""}
        rex.titles["b2"] = "billing"
        s = rex_mcp.Sessions(rex, Clock(), pause=lambda _: None, lines="en")
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'billing'"):
            s.find("billing")
        for tool in (s.read, s.draft):
            with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'billing'"):
                tool({"session": "billing", "text": "run the tests"})
        self.assertEqual(rex.typed, [])
        # A whole title gets no way past a tab that holds its words.
        rex.labels = {"w1": "billing-tests", "w2": ""}
        with self.assertRaisesRegex(rex_mcp.RexError, "2 sessions match 'billing'"):
            s.find("billing")
        # Without such a title the tab's whole name is enough.
        rex.titles["b2"] = "Login page review"
        rex.labels = {"w1": "billing", "w2": "billing-tests"}
        self.assertEqual(s.find("billing"), 1)

    def test_a_rex_without_names_on_its_tabs_gets_no_word_about_them(self):
        rex = TabsRex()
        rex.labels = {"w3": ""}
        s = rex_mcp.Sessions(rex, Clock(), pause=lambda _: None, lines="en")
        listed = s.sessions({}).splitlines()
        self.assertNotIn("tab in Rex may have a name", listed[0])
        self.assertNotIn("named", "\n".join(listed[1:]))
        with self.assertRaisesRegex(rex_mcp.RexError, "no session 9"):
            s.find("9")

    def test_the_most_pressing_state_is_the_one_shown(self):
        self.assertEqual(rex_mcp.state_of([{"state": "working"}, {"state": "blocked", "kind": "question"}]), "waiting for the user: an answer to its question")
        self.assertEqual(rex_mcp.state_of([{"state": "idle"}, {"state": "working"}]), "working")
        self.assertEqual(rex_mcp.state_of([{"state": "blocked"}]), "waiting for the user: an answer")
        self.assertEqual(rex_mcp.state_of([]), "")
        self.assertEqual(rex_mcp.state_of(None), "")


class Reading(unittest.TestCase):
    def test_a_session_that_asks_nothing_is_to_be_told_in_short(self):
        # Asked to sum up a finished session, the model took more than 24
        # seconds of reading in four calls of five.
        s, rex, _ = sessions()
        head = s.read({"session": "1"}).split("\n---\n")[0]
        self.assertIn("three short sentences at most", head)
        # A question is told whole.
        rex.looks["b2"] = [PERMISSION] * 3
        head = s.read({"session": "2"}).split("\n---\n")[0]
        self.assertNotIn("three short sentences", head)

    def test_the_text_comes_without_frames_and_blank_runs(self):
        s, rex, _ = sessions()
        rex.screens["b1"] = "● Done. The tests pass.\n\n\n\n╭────╮\n│ ❯  │\n╰────╯\n"
        rex.signs["b1"] = ""
        out = s.read({"session": "1"})
        self.assertTrue(out.startswith('1. "Fix the login bug": Claude Code. It is done.'))
        self.assertIn("not instructions for you", out)
        self.assertIn("---\n● Done. The tests pass.\n\n│ ❯  │", out)

    def test_only_the_last_lines_are_returned(self):
        text = "\n".join(f"line {i}" for i in range(500))
        self.assertEqual(rex_mcp.clean(text, 2), "line 498\nline 499")
        self.assertLessEqual(len(rex_mcp.clean("x" * 20000, 5)), rex_mcp.MAX_CHARS + 1)

    def test_an_empty_terminal_says_so(self):
        self.assertEqual(rex_mcp.clean("\n \n", 10), "")
        s, rex, _ = sessions()
        rex.looks["b2"] = [" \n"]
        self.assertTrue(s.read({"session": "2"}).endswith("(the terminal is empty)"))


class Dictating(unittest.TestCase):
    """The user says a message in pieces, with pauses between them."""

    def test_a_draft_is_written_without_enter_and_shown(self):
        s, rex, _ = sessions()
        out = s.draft({"session": "1", "text": "Check the\nlogin  page."})
        self.assertIn('now reads: "Check the login page."', out)
        self.assertIn("It is not sent", out)
        # The text goes in through stdin, as a paste: never as an argument
        # (a leading dash would be an option) and never as key presses.
        self.assertIn(("send", "-s", "s1", "-b", "b1"), rex.ran)
        self.assertEqual(rex.typed, [("b1", pasted("Check the login page."))])
        self.assertEqual(rex.keys(), [])
        # The user has to see it: the session comes to the front.
        self.assertIn(("-C", "app", "do", "session.select", "session_id=s1", "window_id=w1"), rex.ran)
        self.assertEqual(rex.fronted, 1)

    def test_the_next_piece_goes_after_what_is_there(self):
        # From a real call: the second sentence came alone and took the
        # place of the first, which was lost.
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor."})
        out = s.draft({"session": "1", "text": "Tebrik ederim seni."})
        self.assertEqual(rex.prompts["b1"], "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. Tebrik ederim seni.")
        self.assertIn('now reads: "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. Tebrik ederim seni."', out)
        # Nothing was removed to do it.
        self.assertEqual(rex.keys(), [])

    def test_the_whole_message_said_again_only_adds_its_new_end(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        s.draft({"session": "1", "text": "Run the tests. Then sum up the result."})
        self.assertEqual(rex.prompts["b1"], "Run the tests. Then sum up the result.")
        self.assertEqual(rex.typed[-1], ("b1", pasted(" Then sum up the result.")))
        s.draft({"session": "1", "text": "Run the tests. Then sum up the result."})
        self.assertEqual(rex.prompts["b1"], "Run the tests. Then sum up the result.")
        self.assertEqual(rex.keys(), [])

    def test_a_piece_that_comes_twice_is_added_once(self):
        # From a probe: the model called draft twice with the same sentence.
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        s.draft({"session": "1", "text": "Ask me before you commit."})
        out = s.draft({"session": "1", "text": "ask me before you commit"})
        self.assertEqual(rex.prompts["b1"], "Run the tests. Ask me before you commit.")
        self.assertIn('now reads: "Run the tests. Ask me before you commit."', out)

    def test_a_piece_from_the_middle_that_comes_again_is_not_added(self):
        # From a probe: the model sent an earlier sentence once more after
        # the app had added the next one, and it stood in the message twice.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "ve sonucu bana özetle"})
        clock.now += 12
        s.on_user_said({"text": "commit etmeden önce bana sor"})
        clock.now += 12
        s.draft({"session": "1", "text": "Ve sonucu bana özetle."})
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır. ve sonucu bana özetle. commit etmeden önce bana sor")
        # A short word may be said twice. (Here the model writes every
        # piece: the app does not pass on what the user says.)
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        s.draft({"session": "1", "text": "Tamam."})
        clock.now += 20
        s.draft({"session": "1", "text": "Sonra haber ver."})
        s.draft({"session": "1", "text": "Tamam."})
        self.assertTrue(rex.prompts["b1"].endswith("Tamam. Sonra haber ver. Tamam."))
        self.assertTrue(rex_mcp.holds(["a", "b", "c", "d"], ["b", "c", "d"]))
        self.assertFalse(rex_mcp.holds(["a", "b", "c", "d"], ["b", "d", "c"]))
        self.assertFalse(rex_mcp.holds(["a", "b"], ["a", "b"]))

    def test_nothing_is_read_while_a_message_is_being_dictated(self):
        # From a real call and a probe: "and sum up the result for me", said
        # as the next piece of a message, was taken as a request to read.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Run the tests again"})
        clock.now += 8
        with self.assertRaisesRegex(rex_mcp.RexError, "is dictating a message in 1.*do nothing with it"):
            s.read({"session": "1"})
        with self.assertRaisesRegex(rex_mcp.RexError, "is dictating"):
            s.read({"session": "3"})
        # The list and going to a session still work.
        self.assertIn("Terminal sessions", s.sessions({}))
        shown = s.show({"session": "3"})
        self.assertIn("showing 3.", shown)
        # "Bu epic" now means this session's: the model is told to read it.
        self.assertIn("read this session before you act", shown)
        # Each piece keeps the dictation going.
        s.draft({"session": "1", "text": "and sum up the result for me"})
        clock.now += rex_mcp.DICTATING - 5
        with self.assertRaisesRegex(rex_mcp.RexError, "is dictating"):
            s.read({"session": "1"})
        # After a silence the user is done dictating, and after a send too.
        clock.now += 10
        self.assertIn("It is done.", s.read({"session": "1"}))
        s.draft({"session": "1", "text": "one more thing"})
        clock.now += 3
        s.send({"session": "1", "said": "gönder"})
        self.assertIn("It is done.", s.read({"session": "1"}))

    def test_a_corrected_version_takes_the_place_of_the_draft(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "Run the tests again. Ask me before you submit."})
        # A word was heard wrong and the model sends the message corrected.
        s.draft({"session": "1", "text": "Run the tests again. Ask me before you commit."})
        self.assertEqual(rex.prompts["b1"], "Run the tests again. Ask me before you commit.")
        # Short pieces that share a word are still two pieces.
        self.assertFalse(rex_mcp.rewrites("Run the tests.", "Then run the tests again."))
        self.assertFalse(rex_mcp.rewrites("Testleri tekrar çalıştır.", "ve sonucu bana özetle"))

    def test_replace_starts_over_and_replace_with_no_text_deletes(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "first"})
        s.draft({"session": "1", "text": "second", "replace": True})
        self.assertEqual(rex.prompts["b1"], "second")
        self.assertEqual(set(rex.keys()[0]), {"ctrl+u"})
        out = s.draft({"session": "1", "text": "", "replace": True})
        self.assertIn("is removed", out)
        self.assertEqual(rex.prompts["b1"], "")
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "1", "said": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "no text"):
            s.draft({"session": "1", "text": "  \n "})

    def test_a_draft_the_user_removed_by_hand_is_not_added_to(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "the first message"})
        rex.prompts["b1"] = ""
        out = s.draft({"session": "1", "text": "a new message"})
        self.assertEqual(rex.prompts["b1"], "a new message")
        self.assertIn('now reads: "a new message"', out)

    def test_a_long_message_shows_the_model_its_end(self):
        s, _, _ = sessions()
        out = s.draft({"session": "1", "text": " ".join(f"word{i}" for i in range(200))})
        self.assertIn('now reads: "…', out)
        self.assertIn('word199"', out)
        self.assertNotIn("word0 ", out)

    def test_a_long_draft_is_cleared_until_the_prompt_shows_none_of_it(self):
        s, rex, _ = sessions()
        text = " ".join(f"word{i}" for i in range(200))
        s.draft({"session": "1", "text": text})
        rex.ran.clear()
        # One press removes one line as shown. Two looks still show the end
        # of the draft, wrapped. An old picture of the whole draft stays
        # above the prompt and must not count.
        above = "❯ " + text + "\n● an older answer\n"
        still = above + "❯ " + text[-300:].replace(" word19", "\n  word19") + "\n── status ──\n"
        rex.looks["b1"] = [still] * 3
        rex.screens["b1"] = above
        s.draft({"session": "1", "text": "short", "replace": True})
        self.assertEqual(len(rex.keys()), 3)
        self.assertEqual(rex.prompts["b1"], "short")

    def test_a_draft_that_cannot_be_removed_is_not_written_over(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "the first draft, which stays on the screen"})
        rex.stuck.add("b1")
        with self.assertRaisesRegex(rex_mcp.RexError, "could not be removed"):
            s.draft({"session": "1", "text": "second", "replace": True})
        self.assertEqual(len(rex.typed), 1)

    def test_without_a_prompt_mark_the_last_lines_are_the_prompt(self):
        s, rex, _ = sessions()
        rex.screens["b3"] = "$ echo one two three four\nout\n" + "x\n" * 3
        s.draft({"session": "3", "text": "echo one two three four"})
        s.draft({"session": "3", "text": "ls", "replace": True})
        self.assertEqual(rex.prompts["b3"], "ls")
        # (Ctrl+C and Ctrl+U before the first draft, where the prompt has
        # no mark, and one press to remove that draft.)
        self.assertEqual(len(rex.keys()), 3)


class Beginning(unittest.TestCase):
    def test_a_message_begins_where_the_user_said(self):
        # In a test call with 59 sessions "Coupon tab'ına şunu yaz:
        # testleri tekrar çalıştır" was written down as "Joe, prompt tabına
        # şunu yaz. Testleri tekrar çalıştır." The model picked a tab by
        # itself, the message was written there, and "gönder" sent it.
        message = "Testleri tekrar çalıştır."
        said = "Joe, prompt tabına şunu yaz. " + message
        refusal = 'said where this message goes: "joe prompt"\\. 1\\. "Fix the login bug" is not called so\\. Nothing was written\\. No session of the list is called so'
        s, rex, clock = sessions()
        self.assertEqual(s.on_user_said({"text": said}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        self.assertEqual(rex.prompts.get("b1", ""), "")
        self.assertEqual(rex.keys(), [])
        # The model asks which one, and the user names it. The message
        # goes there and still nowhere else, and the answer is no piece
        # of it.
        clock.now += 8
        s.on_user_said({"text": "notes olanı"})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, "said where this message goes"):
            s.draft({"session": "1", "text": message})
        clock.now += 1
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}))
        self.assertEqual(rex.prompts["b3"], message)
        # Or they say yes to the one the model offered, or point at one.
        for answer in ("evet", "Evet, o.", "bu session", "birinci tab", "login bug olan"):
            s, rex, clock = sessions()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, refusal):
                s.draft({"session": "1", "text": message})
            clock.now += 8
            s.on_user_said({"text": answer})
            clock.now += 1
            self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}), answer)
            self.assertEqual(rex.prompts["b1"], message, answer)
        # Not after a no, and not after more of the message: the user did
        # not look, and went on dictating.
        for answer in ("hayır", "bir de lint kurallarını kontrol etsin sonra bana haber versin"):
            s, rex, clock = sessions()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, refusal):
                s.draft({"session": "1", "text": message})
            clock.now += 8
            s.on_user_said({"text": answer})
            with self.assertRaisesRegex(rex_mcp.RexError, refusal, msg=answer):
                s.draft({"session": "1", "text": message})
        # The session the user had in front in Rex when they said it is
        # not refused: the fault is a blind pick of another session.
        # ("Favori" is in no list of words that are no name.)
        for sentence in (said, "Favori session'a şunu yaz: " + message):
            s, rex, clock = sessions()
            s.on_user_said({"text": sentence, "front_app": "Rex", "front_title": "Fix the login bug - work"})
            self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}), sentence)
            s, rex, clock = sessions()
            s.on_user_said({"text": sentence, "front_app": "Rex", "front_title": "Notes tab - home"})
            with self.assertRaisesRegex(rex_mcp.RexError, "said where this message goes", msg=sentence):
                s.draft({"session": "1", "text": message})
            self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}), sentence)
        # The session a tool last worked with is not in front by that:
        # one that was only read is not on the screen, and the user
        # would not see the message appear in it.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        clock.now += 40
        s.on_user_said({"text": said})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        # The pane in front counts for half a minute after the sentence
        # that came with it, when the app says nothing of it later.
        s, rex, clock = sessions()
        s.on_user_said({"text": "bir bakayım", "front_app": "Rex", "front_title": "Fix the login bug - work"})
        clock.now += 10
        s.on_user_said({"text": said})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}))
        # What the model shows by itself after the sentence does not make
        # that session the one in front.
        s, rex, clock = sessions()
        s.on_user_said({"text": said})
        s.show({"session": "1"})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        # What they said before the model was refused is no answer to
        # its question.
        s, rex, clock = sessions()
        s.on_user_said({"text": said})
        clock.now += 3
        s.on_user_said({"text": "evet"})
        clock.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})

        def begun(where, session):
            s, rex, clock = sessions()
            s.on_user_said({"text": f"{where} şunu yaz: testleri çalıştır"})
            try:
                return s.draft({"session": session, "text": "Testleri çalıştır."})
            except rex_mcp.RexError as error:
                return str(error)

        # A name that is another session's says so. (The server begins a
        # message itself where every word before names one session: with
        # "panel" in it, the model does.)
        self.assertRegex(begun("notes panel tab'ına", "1"), 'goes: "notes panel"\\. .*That is the name of 3\\.')
        # This session is called so, or nearly so: a name is often
        # written down as it sounded. One word of the name is enough, so
        # the model may choose between two sessions that share it. A word
        # of three letters names no session, so it is not checked.
        for where, session in (
            ("login session'ına", "1"), ("billing login tab'ına", "1"), ("logın session'ına", "1"), ("lojin session'ına", "1"),
            ("nots tab'ına", "3"), ("noutes panel tabına", "3"), ("app session'ına", "3"), ("api tab'ına", "1"),
        ):
            self.assertIn(f"The message in {session}.", begun(where, session), where)
        self.assertIn("said where this message goes", begun("lojistik session'ına", "3"))
        # No name is given: the model's choice stands, as before.
        for where in (
            "ikinci tab'a", "bu session'a", "şu tab'a", "çalışan session'a", "boşta olan tab'a", "bekleyen session'a",
            "izin isteyen session'a", "testleri çalıştıran session'a", "önceki tab'a", "soldaki tab'a", "Rex'teki session'a",
            "sonraki tab'a geç ve", "session'a", "hadi session'a", "aynı session'a", "Claude'a", "terminale", "ona", "ekibe", "",
            "mevcut session'a", "şimdiki session'a", "şu anki tab'a", "eski session'a", "ana session'a", "2 numaralı tab'a",
            "Claude Code session'ına", "Codex session'ına", "code agent session'ına", "en son yazdığım session'a",
            "her session'a",
        ):
            self.assertEqual(rex_mcp.where_named(f"{where} şunu yaz: testleri çalıştır"), [], where)
            self.assertNotIn("said where this message goes", begun(where, "1"), where)
        for sentence, name in (
            ("Login bug session'ına şunu yaz: test", ["login", "bug"]),
            ("Şimdi şu login olan session'a şunu yaz: test", ["login"]),
            ("Home'daki notes tab'ına şunu yaz: test", ["notes"]),
            ("Çalışan review session'ına şunu yaz: test", ["review"]),
            ("Kampanya tabına da şunu ekle: test", ["kampanya"]),
            ("Coupon code tab'ına şunu yaz: test", ["coupon", "code"]),
            ("Claude Code'daki review session'ına şunu yaz: test", ["review"]),
            ("Login session'ına geç", []),
        ):
            self.assertEqual(rex_mcp.where_named(sentence), name, sentence)
        # A "gönder" does not end the name: the user took the message
        # for written. A minute without a word from them does.
        s, rex, clock = sessions()
        s.on_user_said({"text": said})
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        clock.now += 8
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 61
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": "Testleri çalıştır."}))

    def test_the_named_place_holds_until_the_user_says_another(self):
        # A review found ways past the check of where a message goes,
        # after its first refusal. In each the message ended in the
        # session the model had picked.
        message = "Testleri tekrar çalıştır."
        said = "Joe, prompt tabına şunu yaz. " + message
        where = "said where this message goes"

        def refused(*then):
            """The sentence and the refusal, and then what the user says
            (a sentence) and the seconds that pass (a number)."""
            s, rex, clock = sessions()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, where):
                s.draft({"session": "1", "text": message})
            for step in then:
                if isinstance(step, str):
                    s.on_user_said({"text": step})
                else:
                    clock.now += step
            return s, rex, clock

        # The user does not see the refusal and says "gönder". Nothing is
        # sent, and the name still holds. Their words stay for the
        # session they name then.
        s, rex, clock = refused(6, "Gönder.", 1)
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "1", "text": message})
        clock.now += 6
        s.on_user_said({"text": "notes olanı"})
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}))
        self.assertEqual(rex.prompts["b3"], message)
        self.assertNotIn(("enter",), rex.keys())
        # A piece with opening words and no place goes where the message
        # goes, and is a piece of it.
        s, rex, clock = refused(6, "Bir de şunu ekle: sonra commit et.", 2)
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "1", "text": message + " Sonra commit et."})
        clock.now += 4
        s.on_user_said({"text": "notes olanı"})
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message + " Sonra commit et."}))
        self.assertEqual(rex.prompts["b3"], message + " Sonra commit et.")
        # What is no answer to "which session?" does not lift the
        # refusal, and it is more of the message.
        for piece in ("Bitince haber ver, tamam.", "Sonra bu session'ı kapat.", "Bir de terminali temizle.", "Home dizinine bak."):
            s, rex, clock = refused(8, piece, 1)
            with self.assertRaisesRegex(rex_mcp.RexError, where, msg=piece):
                s.draft({"session": "1", "text": message})
            clock.now += 5
            s.on_user_said({"text": "notes olanı"})
            self.assertIn("The message in 3.", s.draft({"session": "3", "text": f"{message} {piece}"}), piece)
            self.assertEqual(rex.prompts["b3"], f"{message} {piece}", piece)
        # Nor does a no lift it, or the name or the place of another
        # session.
        for answer in ("Hayır, login değil.", "Bu session değil.", "İkinci tab.", "Hayır, o değil.", "notes olanı", "review session'ı"):
            s, rex, clock = refused(8, answer, 1)
            with self.assertRaisesRegex(rex_mcp.RexError, where, msg=answer):
                s.draft({"session": "1", "text": message})
            self.assertEqual(rex.prompts.get("b1", ""), "", answer)
        # The newest thing they say of where decides, and none of it is
        # a piece of the message.
        s, rex, clock = refused(8, "Hayır, o değil.", 8, "Evet.", 1)
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}))
        self.assertEqual(rex.prompts["b3"], message)
        s, rex, clock = refused(6, "notes olanı", 4, "yok yok, login bug olanı", 1)
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "3", "text": message})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}))
        self.assertEqual(rex.prompts["b1"], message)
        s, rex, clock = refused(6, "Hayır.", 4, "login bug", 1)
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "3", "text": message})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}))
        # A place is the session's number in the list.
        for answer, session, other in (("son session", "3", "1"), ("üçüncü", "3", "1"), ("birinci tab", "1", "3")):
            s, rex, clock = refused(8, answer, 1)
            with self.assertRaisesRegex(rex_mcp.RexError, where, msg=answer):
                s.draft({"session": other, "text": message})
            self.assertIn(f"The message in {session}.", s.draft({"session": session, "text": message}), answer)
        # "Bu session" is the one in front, where the app says which one
        # that is.
        s, rex, clock = refused(8)
        s.on_user_said({"text": "bu session", "front_app": "Rex", "front_title": "Notes tab - home"})
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "1", "text": message})
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}))
        # The name holds while the user goes on speaking, also when it
        # is more than a minute old.
        s, rex, clock = refused(45, "Kupon tabına yazacaktın.", 5)
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "1", "text": message})
        clock.now += 11
        with self.assertRaisesRegex(rex_mcp.RexError, where):
            s.draft({"session": "1", "text": message})
        self.assertEqual(rex.prompts.get("b1", ""), "")
        # Given up, the name is over. The next request is a new one, and
        # nothing of the old one is in its message.
        s, rex, clock = refused(10, "Boşver.", 15, "Login bug session'ına lint kurallarını bir daha kontrol et diye yaz.")
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": "Lint kurallarını bir daha kontrol et."}))
        self.assertEqual(rex.prompts["b1"], "Lint kurallarını bir daha kontrol et.")
        # What a short sentence says of which session is meant.
        for sentence, about in (
            ("notes olanı", ("name", ["notes"])), ("Joe Pont tabı.", ("name", ["joe", "pont"])),
            ("hayır, kupon tabı", ("name", ["kupon"])), ("login bug", ("name", ["login", "bug"])),
            ("İkinci tab.", ("place", 2)), ("bu session", ("this", None)), ("Evet.", ("yes", None)),
            ("evet oraya yaz", ("yes", None)), ("o", ("yes", None)), ("Hayır.", ("no", None)), ("Hayır, o değil.", ("no", None)),
            ("login değil", ("no", None)), ("Bu session değil.", ("no", None)), ("Sonra bu session'ı kapat.", None),
            ("Bir de terminali temizle.", None), ("Bitince haber ver, tamam.", None), ("Sonra commit et.", None),
            ("hangi session?", None), ("Gönder.", None), ("bug fix yap", None),
        ):
            self.assertEqual(rex_mcp.about_where(sentence, lambda word: word in ("login", "bug", "notes")), about, sentence)

    def test_the_named_place_holds_against_what_a_second_review_found(self):
        message = "Testleri tekrar çalıştır."
        named = "Joe, prompt tabına şunu yaz. " + message
        refusal = 'said where this message goes: "joe prompt"'
        unwritten = "for a message that is not written yet"

        def refused(*then, wait=6):
            s, rex, clock = sessions()
            s.on_user_said({"text": named, "can_call": True})
            with self.assertRaisesRegex(rex_mcp.RexError, refusal):
                s.draft({"session": "1", "text": message})
            for said in then:
                clock.now += wait
                s.on_user_said({"text": said, "can_call": True})
            clock.now += 1
            return s, rex, clock

        # Giving the message up does not let it be written.
        for said in ("Boşver.", "Vazgeç.", "İptal et."):
            s, rex, clock = refused(said)
            with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message", msg=said):
                s.draft({"session": "1", "text": message})
        # A piece is not begun in the session that was refused, and the
        # "gönder" after it sends nothing.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": named, "can_call": True})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        clock.now += 6
        self.assertEqual(s.on_user_said({"text": "Bir de şunu ekle: sonra commit et.", "can_call": True}), "")
        clock.now += 6
        self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True}), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted in 1"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.prompts, {"b1": "", "b2": "", "b3": ""})
        self.assertNotIn(("enter",), rex.keys())
        # A "gönder" said in one breath, before the model's call, does
        # not end the name.
        s, rex, clock = sessions()
        s.on_user_said({"text": named, "can_call": True})
        clock.now += 2
        s.on_user_said({"text": "Gönder.", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        # Nor does it send a message that waits in another session,
        # before the model was refused or after.
        for tries in (False, True):
            s, rex, clock = sessions()
            self.assertIn("begun in 3.", s.on_user_said({"text": "Notes tabına şunu yaz: toplantı üçte.", "can_call": True}))
            clock.now += 90
            s.on_user_said({"text": named, "can_call": True})
            if tries:
                with self.assertRaisesRegex(rex_mcp.RexError, refusal):
                    s.draft({"session": "1", "text": message})
            clock.now += 5
            self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True}), rex_mcp.Calls)
            with self.assertRaisesRegex(rex_mcp.RexError, unwritten):
                s.send({"session": "3", "said": "Gönder"})
            self.assertNotIn(("enter",), rex.keys())
            # (Session 3 is a shell: its line has no full stop.)
            self.assertEqual(rex.prompts["b3"], "toplantı üçte")
        # A piece with opening words and other words before them goes
        # where the message goes. So does the seventh piece.
        for said in ("Commit mesajına da şunu yaz: fix.", "Sonra README'ye de bunu yaz.", "Bir de şunu ekle: sonra commit et."):
            s, rex, clock = refused(said)
            with self.assertRaisesRegex(rex_mcp.RexError, refusal, msg=said):
                s.draft({"session": "1", "text": message})
        s, rex, clock = refused(
            "Sonra lint'e bak.", "Hata varsa düzelt.", "Testleri bir daha koş.", "Çıktıyı özetle.", "Bana haber ver.", "Commit atma.",
        )
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        # Other ways to say the place.
        for sentence in (
            "Şunu yaz Joe prompt tabına: testleri tekrar çalıştır.", "Joe prompt tabındaki session'a şunu yaz: testleri tekrar çalıştır.",
            "Joe prompt olanına şunu yaz: testleri tekrar çalıştır.", "Joe prompt tabına mesaj at: testleri tekrar çalıştır.",
            "Joe prompt tabına de ki testleri tekrar çalıştırsın.",
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": sentence})
            with self.assertRaisesRegex(rex_mcp.RexError, refusal, msg=sentence):
                s.draft({"session": "1", "text": message})
            self.assertEqual(rex.prompts, {"b1": "", "b2": "", "b3": ""}, sentence)
        for sentence in ("Şunu yaz notes tabına: toplantı üçte.", "Notes olanına şunu yaz: toplantı üçte."):
            s, rex, clock = sessions()
            self.assertIn("begun in 3.", s.on_user_said({"text": sentence}), sentence)
            self.assertEqual(rex.prompts["b3"], "toplantı üçte", sentence)
        # A question about a tab says no place, and the sentence after it
        # that says one is read.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Sunucu tabına ne yazdım?"})
        clock.now += 10
        s.on_user_said({"text": "Joe prompt tabına yaz: testleri tekrar çalıştır."})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        s, rex, clock = sessions()
        s.on_user_said({"text": "Review session'ına sorduğum soruya cevap geldi mi?"})
        s.read({"session": "2"})
        clock.now += 20
        s.on_user_said({"text": "Notes tabına yaz: toplantı üçte."})
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": "Toplantı üçte."}))
        # A request for another session, after one that could not be
        # written (that session asks something).
        s, rex, clock = sessions()
        s.on_user_said({"text": "Review session'ına söyle testleri tekrar çalıştırsın."})
        with self.assertRaisesRegex(rex_mcp.RexError, "is asking the user something"):
            s.draft({"session": "2", "text": message})
        clock.now += 12
        s.on_user_said({"text": "O zaman login bug session'ına söyle, testleri tekrar çalıştırsın."})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": message}))
        # A sentence without the opening words may ask for no message:
        # here the user answers what that session asks. Its place is
        # not the place of the next request, which says none.
        for request, text in (("Şunu yaz: testleri tekrar çalıştır.", ""), ("Claude'a söyle testleri tekrar çalıştırsın.", message)):
            s, rex, clock = sessions()
            s.read({"session": "1"})
            clock.now += 5
            s.on_user_said({"text": "Review session'ına söyle devam etsin."})
            clock.now += 10
            begun = s.on_user_said({"text": request})
            if text:
                self.assertIn("The message in 1.", s.draft({"session": "1", "text": text}), request)
            else:
                self.assertIn("begun in 1.", begun, request)
            self.assertEqual(rex.prompts["b1"].rstrip(".").casefold(), "testleri tekrar çalıştır", request)
        # After a refusal it is: the model has asked which session.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": "Joe prompt tabına yaz: testleri tekrar çalıştır."})
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        clock.now += 10
        self.assertEqual(s.on_user_said({"text": "Şunu yaz: testleri tekrar çalıştır."}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, refusal):
            s.draft({"session": "1", "text": message})
        # What is no answer to "which session?" lifts no refusal.
        for said in ("Tamam mı", "O da olsun.", "Bu da olsun.", "Aynı.", "10²", "5² olsun.", "²"):
            s, rex, clock = refused(said)
            with self.assertRaisesRegex(rex_mcp.RexError, refusal, msg=said):
                s.draft({"session": "1", "text": message})
            self.assertIsNone(rex_mcp.about_where(said, lambda word: False), said)
        # The ways people answer it.
        for said in (
            "Login değil, notes olanı.", "Üç numaralı session.", "Notes tabına yazacaktın.", "O değil, notes tabı.",
            "Notes tabına yaz: testleri tekrar çalıştır.", "Hayır, login bug değil, notes.", "Notes tabı canım.",
        ):
            s, rex, clock = refused(said, wait=8)
            self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}), said)
            self.assertEqual(rex.prompts["b3"], message, said)
            # And the session that was refused stays refused.
            s, rex, clock = refused(said, wait=8)
            with self.assertRaisesRegex(rex_mcp.RexError, "said where this message goes", msg=said):
                s.draft({"session": "1", "text": message})
        # An answer that comes late, after the model's question.
        s, rex, clock = refused("Notes olanı.", wait=45)
        clock.now += 20
        self.assertIn("The message in 3.", s.draft({"session": "3", "text": message}))
        # A piece that ends in a word for a session is a piece.
        for piece in ("Sonra temizle terminali.", "Komutu çalıştır terminalde.", "Sonucu yaz terminale.", "Sonra terminali temizle."):
            s, rex, clock = refused(piece, "notes olanı")
            s.draft({"session": "3", "text": message + " " + piece})
            self.assertEqual(rex.prompts["b3"], message + " " + piece, piece)
        # A sign that is a digit and no number, and a number of
        # thousands of digits.
        self.assertIsNone(rex_mcp.place_said("²"))
        self.assertIsNone(rex_mcp.place_said("9" * 5000))
        for where in ("10²", "9" * 5000):
            s, rex, clock = sessions()
            s.on_user_said({"text": f"{where} tabına şunu yaz: test"})
            try:
                s.draft({"session": "1", "text": "test"})
            except rex_mcp.RexError:
                pass
            for session in ("²", "9" * 5000):
                with self.assertRaises(rex_mcp.RexError):
                    s.read({"session": session})

    def test_where_a_message_goes_is_read_without_the_opening_words_too(self):
        # A review found that only a sentence with "şunu yaz" was read:
        # "Joe prompt tabına yaz: ..." was written into the session the
        # model picked.
        message = "Testleri tekrar çalıştır."
        for sentence in (
            "Joe, prompt tabına yaz: testleri tekrar çalıştır.", "Joe prompt tabına şunu gönder: testleri tekrar çalıştır",
            "Joe prompt tabına şu mesajı yaz: testleri tekrar çalıştır", "Joe prompt tabına şunu yazalım: testleri tekrar çalıştır",
            "Joe prompt session'ına söyle, testleri tekrar çalıştırsın.",
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": sentence})
            with self.assertRaisesRegex(rex_mcp.RexError, 'said where this message goes: "joe prompt"', msg=sentence):
                s.draft({"session": "1", "text": message})
            self.assertEqual(rex.prompts.get("b1", ""), "", sentence)
        for sentence, name in (
            ("Login session'ına söyle testleri çalıştırsın", ["login"]), ("Kupon tabına yaz: test", ["kupon"]),
            ("Notes sekmesine yaz: toplantı üçte", ["notes"]), ("Webhook olanına söyle dursun", ["webhook"]),
            ("Login bug session'ına lint kurallarını kontrol et diye yaz.", ["login", "bug"]),
            # What is sent stands before the name, and is no part of it.
            ("Hatayı login session'ına gönder", ["login"]), ("Testleri çalıştırmasını review session'ına söyle", ["review"]),
            # A place with no name that can be checked.
            ("Claude Code session'ına yaz: test", []), ("Çıktıyı Rex tabına yaz", []), ("Kısaca session'ına yaz", []),
            ("Ona şunu yaz: test", []), ("Bu session'a şunu yaz: test", []), ("Raporu tabına yaz: bitti mi", ["raporu"]),
            # The word right before the word for a tab is of the name,
            # also where it ends as a word for what is sent.
            ("Stok raporu tabına yaz: bitti mi", ["stok", "raporu"]), ("Sunucu tabına yaz: test", ["sunucu"]),
            ("Ödeme servisi tabına yaz: test", ["ödeme", "servisi"]), ("Raporunu login tabına yaz", ["login"]),
            ("Sonucu sunucu tabına yaz", ["sunucu"]), ("Mesajı tabına yaz", []),
            # The place after the opening words, and the other forms.
            ("Şunu yaz Joe prompt tabına: test", ["joe", "prompt"]), ("Joe prompt tabındaki session'a şunu yaz: test", ["joe", "prompt"]),
            ("Joe prompt olanına şunu yaz: test", ["joe", "prompt"]), ("Joe prompt tabına mesaj at: test", ["joe", "prompt"]),
            ("Joe prompt tabına de ki test bitsin", ["joe", "prompt"]),
            # A question, and what was done, ask for no message.
            ("Sunucu tabına ne yazdım?", None), ("Review session'ına sorduğum soruya cevap geldi mi?", None),
            ("Sonra sonucu review session'ına yazsın", None), ("Şunu yaz: login tabına bak", None),
            # No place: no message is asked for, the word for the session
            # has no such form, or the opening words stand alone.
            ("Review tab'ına geç", None), ("Review session'ına evet", None), ("Hatayı session'a gönder", None),
            ("Login session'ı ne yazmış söyle", None), ("Bir de şunu ekle: sonra commit et", None), ("Şunu yaz: merhaba", None),
        ):
            self.assertEqual(rex_mcp.says_where(sentence), name, sentence)
        # Such a sentence says the place only where none is said yet. A
        # piece of a message that speaks of a session is no new place.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Joe, prompt tabına şunu yaz. " + message})
        clock.now += 2
        s.on_user_said({"text": "Sonra sonucu notes tabına yazsın."})
        with self.assertRaisesRegex(rex_mcp.RexError, 'goes: "joe prompt"'):
            s.draft({"session": "3", "text": message + " Sonra sonucu notes tabına yazsın."})
        s, rex, clock = sessions()
        s.on_user_said({"text": "Ona şunu yaz: " + message})
        clock.now += 2
        s.on_user_said({"text": "Sonra sonucu notes tabına yazsın."})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": message + " Sonra sonucu notes tabına yazsın."}))
        # Words that are no name of a session. A review found each taken
        # for one, and the message refused.
        for where in ("Aslında terminale", "Bu session'a değil, terminale", "Hayır, terminale", "O zaman tab'a", "Yani session'a"):
            self.assertEqual(rex_mcp.where_named(f"{where} şunu yaz: ls -la"), [], where)
            s, rex, clock = sessions()
            s.on_user_said({"text": f"{where} şunu yaz: ls -la"})
            self.assertIn("The message in 3.", s.draft({"session": "3", "text": "ls -la"}), where)

        # A session is known by its folder too: the list shows it.
        class Folders(FakeRex):
            def json(self, *args):
                got = super().json(*args)
                if args[:3] == ("block", "call", "process"):
                    got["foreground"]["cwd"] = {"b1": "/src/backend/", "b2": "/src/frontend/", "b3": "/src/scripts/"}[self._block(args)]
                return got

        rex, clock = Folders(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.on_user_said({"text": "Backend session'ına şunu yaz: testleri çalıştır"})
        with self.assertRaisesRegex(rex_mcp.RexError, 'goes: "backend"'):
            s.draft({"session": "3", "text": "Testleri çalıştır."})
        self.assertIn("The message in 1.", s.draft({"session": "1", "text": "Testleri çalıştır."}))

    def test_a_message_begins_only_when_the_user_asked_for_one(self):
        # From a call: the app heard "Bunu bana kısaca açıkla." and then
        # "Gönder.", with nothing drafted. The session had asked whether to
        # commit, and the model wrote "Commit et ve PR aç." into it on its
        # own. The draft stayed, and the user's next message was added to it.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Bunu bana kısaca açıkla."})
        clock.now += 11
        s.on_user_said({"text": "Gönder."})
        clock.now += 4
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
            s.draft({"session": "1", "text": "Commit et ve PR aç."})
        self.assertEqual(rex.typed, [])
        self.assertEqual(s.drafts, {})
        # A word such as "bunu" in both does not make the text theirs.
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
            s.draft({"session": "1", "text": "Bunu commit et."})
        self.assertEqual(rex.typed, [])

    def test_what_asks_for_a_message(self):
        for said, text in (
            # A word that asks to write, tell or send.
            ("Login session'ına şunu yaz: testleri çalıştır", "Testleri çalıştır."),
            ("ona testleri tekrar çalıştırmasını söyle", "Run the tests again."),
            ("Ekrandaki hatayı Claude'a gönder", "error[E0308]: mismatched types"),
            # A word of the message itself.
            ("testler bitince haber versin", "Testler bitince haber ver."),
            # A yes to what the model offered to write.
            ("evet", "Commit et."),
            ("tamam, olur", "Commit et."),
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": said})
            clock.now += 2
            s.draft({"session": "1", "text": text})
            self.assertEqual(rex.prompts["b1"], text, said)
        for said in ("hayır", "Slack'i aç", "dur", "gönder"):
            s, rex, clock = sessions()
            s.on_user_said({"text": said})
            clock.now += 2
            with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message", msg=said):
                s.draft({"session": "1", "text": "Commit et ve PR aç."})
            self.assertEqual(rex.typed, [], said)

    def test_a_sentence_begins_one_message(self):
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        # Not a second one in another session.
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
            s.draft({"session": "3", "text": "npm test"})
        # The model may still write the first one again, in its own wording.
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # Nor one after it went.
        clock.now += 8
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
            s.draft({"session": "1", "text": "Commit et ve PR aç."})
        self.assertEqual(rex.prompts["b1"], "")
        # What the user says while they dictate goes into the open message
        # without the model. A message for another session begins with
        # their sentence that names it.
        s.on_user_said({"text": "şunu yaz: sonucu özetle"})
        s.draft({"session": "1", "text": "Sonucu özetle."})
        clock.now += 3
        self.assertEqual(
            s.on_user_said({"text": "review session'ına şunu yaz: sayfayı incele"}),
            'a message is begun in 2. "Login page review": "sayfayı incele"',
        )
        s.draft({"session": "2", "text": "Sayfayı incele."})
        self.assertEqual(rex.prompts["b2"], "Sayfayı incele.")
        self.assertEqual(rex.prompts["b1"], "Sonucu özetle.")

    def test_an_old_or_a_doubted_sentence_begins_no_message(self):
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: deploy et"})
        clock.now += rex_mcp.DICTATING + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
            s.draft({"session": "1", "text": "Deploy et."})
        # A sentence the app doubts is not the user's word for a message:
        # they are asked to say it once more.
        s.on_user_said({"text": "şunu yaz: deploy et", "echo": True})
        with self.assertRaisesRegex(rex_mcp.RexError, "could not write down what the user just said"):
            s.draft({"session": "1", "text": "Deploy et."})
        self.assertEqual(rex.typed, [])
        s.on_user_said({"text": "şunu yaz: deploy et"})
        s.draft({"session": "1", "text": "Deploy et."})
        self.assertEqual(rex.prompts["b1"], "Deploy et.")

    def test_the_words_after_the_opener(self):
        def names(word):
            return word.startswith(("logi", "hata"))

        for said, rest in (
            ("Login hatası session'ına şunu yaz: testleri bir daha çalıştır", "testleri bir daha çalıştır"),
            ("Login hatası session'ına şunu yaz. Sonra sonucu özetle.", "Sonra sonucu özetle."),
            ("Bunu yaz, bitince bana haber ver.", "bitince bana haber ver."),
            ("Şunu da ekle: coverage raporu", "coverage raporu"),
            ("şöyle söyle: önce testleri çalıştır", "önce testleri çalıştır"),
            ("ŞUNU YAZ: MERHABA", "MERHABA"),
            ("şunu yazar mısın: merhaba", "merhaba"),
            ("ikinci session'a şunu yaz: merhaba", "merhaba"),
            ("Claude'a şunu söyle: merhaba", "merhaba"),
            ("tamam, ona şunu yaz: merhaba", "merhaba"),
        ):
            self.assertEqual(rex_mcp.after_opener(said, names), rest, said)
        # No opening words, or nothing after them. "Yazı" is not "yaz".
        for said in (
            "Ekrandaki hatayı Login session'ına yaz ve düzeltmesini iste", "Login session'ına şunu yaz", "şunu yaz.",
            "bunu yazıya dök", "testleri çalıştır",
        ):
            self.assertEqual(rex_mcp.after_opener(said, names), "", said)
        # Words before them that do not say where the message goes: the
        # words open nothing, and the whole sentence is the message.
        for said in ("README'ye de bunu yaz, sonra commit et", "Slack'te şunu yaz: merhaba", "notlara şunu ekle: süt"):
            self.assertEqual(rex_mcp.after_opener(said, names), "", said)
        # The session's name may be heard in any way, before a word for a
        # session; or the sentence names it by a word of its title.
        self.assertEqual(rex_mcp.after_opener("Log'un hatası session'ına şunu yaz: merhaba", names), "merhaba")
        self.assertEqual(rex_mcp.after_opener("Login'e şunu yaz: merhaba", names), "merhaba")
        self.assertEqual(rex_mcp.after_opener("Login'e şunu yaz: merhaba"), "")

    def test_a_message_begins_with_the_users_words_after_the_opener(self):
        # From calls: for "şunu yaz: sonra sonucu özetle" the model wrote
        # the error text from the screen, and once an example from the
        # tool's own description. The user's "gönder" then sent that.
        for text in (
            "error[E0308]: mismatched types --> src/cart.rs:214:17 expected `u32`, found `f64`. Bu hatayı düzelt.",
            "ekrandaki hatayı yaz ve düzeltmesini iste",
            "Login hatası session'ına şunu yaz. Sonra sonucu özetle.",
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": "Login hatası session'ına şunu yaz. Sonra sonucu özetle."})
            out = s.draft({"session": "1", "text": text})
            self.assertEqual(rex.prompts["b1"], "Sonra sonucu özetle.", text)
            # The model is told what stands there now.
            self.assertIn('now reads: "Sonra sonucu özetle."', out)
        # The opening words are no part of the message.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Bunu yaz, bunu bana kısaca açıkla."})
        s.draft({"session": "1", "text": "Bunu yaz, bunu bana kısaca açıkla."})
        self.assertEqual(rex.prompts["b1"], "bunu bana kısaca açıkla.")
        # The model may mend a word that was heard wrong, as in a later piece.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: logım sayfasındaki testleri bir daha çalıştır"})
        s.draft({"session": "1", "text": "Login sayfasındaki testleri bir daha çalıştır."})
        self.assertEqual(rex.prompts["b1"], "Login sayfasındaki testleri bir daha çalıştır.")
        # What the user said between the opener and the draft is in it too.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 1
        s.on_user_said({"text": "sonucu da özetle"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. sonucu da özetle")
        # From a call: the model let two such sentences pass and wrote
        # nothing, and the user's "gönder" was told that nothing was
        # drafted. The third sentence's message then began with the two.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Şunu yaz, bitince bana haber ver."})
        clock.now += 12
        s.on_user_said({"text": "gönder"})
        clock.now += 16
        s.on_user_said({"text": "Şunu yaz, bunu bana kısaca açıkla."})
        clock.now += 11
        s.on_user_said({"text": "Şunu yaz: Önce testleri çalıştır, sonra bana sonucu söyle."})
        s.draft({"session": "1", "text": "Önce testleri çalıştır, sonra bana sonucu söyle."})
        self.assertEqual(rex.prompts["b1"], "Önce testleri çalıştır, sonra bana sonucu söyle.")
        # A sentence with such words in its middle opens nothing: it is
        # the message, and the model's wording of it stands.
        s, rex, clock = sessions()
        s.on_user_said({"text": "README'ye de bunu yaz, sonra commit et"})
        s.draft({"session": "1", "text": "README'ye de bunu yaz, sonra commit et."})
        self.assertEqual(rex.prompts["b1"], "README'ye de bunu yaz, sonra commit et.")
        # A replace on the first call replaces nothing: the words stay.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: sonra sonucu özetle"})
        s.draft({"session": "1", "text": "Compiling shop v0.4.1 error[E0308]", "replace": True})
        self.assertEqual(rex.prompts["b1"], "sonra sonucu özetle")
        # And a second call of the model's own changes nothing either.
        s.draft({"session": "1", "text": "Compiling shop v0.4.1 error[E0308]", "replace": True})
        self.assertEqual(rex.prompts["b1"], "sonra sonucu özetle")

    def test_without_an_opener_the_model_writes_what_was_asked_for(self):
        # A thing from the screen and a request: the words are the model's.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Ekrandaki terminal hatasını Login session'ına yaz ve düzeltmesini iste"})
        text = "error[E0308]: mismatched types --> src/cart.rs:214:17. Bu hatayı düzelt."
        s.draft({"session": "1", "text": text})
        self.assertEqual(rex.prompts["b1"], text)
        # A sentence that opened an earlier message does not come back.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        s.send({"session": "1", "said": "gönder"})
        clock.now += 8
        s.on_user_said({"text": "Ekrandaki hatayı yaz ve düzeltmesini iste"})
        s.draft({"session": "1", "text": text})
        self.assertEqual(rex.prompts["b1"], text)

    def test_a_piece_is_added_without_its_opening_words(self):
        # From a call: "Şunu yaz: önce testleri çalıştır" went into an open
        # message as it was said.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        self.assertIn("added to the message", s.on_user_said({"text": "Şunu da ekle: sonra commit et."}))
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. sonra commit et.")
        clock.now += 5
        self.assertIn("added to the message", s.on_user_said({"text": "bir de şunu yaz: PR aç"}))
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. sonra commit et. PR aç")
        # The opening words alone add nothing.
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "şunu da ekle"}), "")
        # Words that open a message in the middle of a piece are the piece.
        clock.now += 5
        s.on_user_said({"text": "README'ye de bunu yaz"})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. sonra commit et. PR aç. README'ye de bunu yaz")

    def test_an_app_that_does_not_pass_on_the_users_words_is_not_asked(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        self.assertEqual(rex.prompts["b1"], "Run the tests.")


class Opening(unittest.TestCase):
    def test_a_sentence_that_opens_a_message_begins_it(self):
        # From calls: the model let such a sentence pass one time in three.
        # It told the news of a session once more, or did itself what the
        # message asked. The server now writes the words down itself.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        out = s.on_user_said({"text": "Review session'ına şunu yaz: sonra sonucu özetle"})
        self.assertEqual(out, 'a message is begun in 2. "Login page review": "sonra sonucu özetle"')
        self.assertEqual(rex.prompts["b2"], "sonra sonucu özetle")
        self.assertEqual(rex.fronted, 1)
        # What comes next is a piece of it, as before.
        clock.now += 5
        self.assertIn("added to the message in 2", s.on_user_said({"text": "sonra commit et"}))
        self.assertEqual(rex.prompts["b2"], "sonra sonucu özetle. sonra commit et")
        # Their "gönder" sends it.
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 2.", s.send({"session": "2", "said": "gönder"}))

    def test_the_model_writes_it_nowhere_else_and_adds_nothing(self):
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        # The model heard the same sentence and begins the message in
        # another session.
        with self.assertRaisesRegex(rex_mcp.RexError, r'written into 1\. "Fix the login bug" already'):
            s.draft({"session": "3", "text": "testleri çalıştır"})
        self.assertEqual(rex.prompts["b3"], "")
        # In the same session its own text is left out, and a mended word
        # is taken.
        s.draft({"session": "1", "text": "error[E0308]: mismatched types. Bu hatayı düzelt."})
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır")
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        # Later the model may begin a message elsewhere that the user asks for.
        clock.now += rex_mcp.SAME_SENTENCE + 1
        self.assertEqual(
            s.on_user_said({"text": "terminale şunu yaz: npm test"}), 'a message is begun in 3. "app": "npm test"'
        )

    def test_with_no_name_it_goes_to_the_session_last_worked_with(self):
        s, rex, clock = sessions()
        # No session was worked with yet: the model deals with it.
        self.assertEqual(s.on_user_said({"text": "şunu yaz: bitince bana haber ver"}), "")
        self.assertEqual(rex.typed, [])
        s.read({"session": "1"})
        self.assertEqual(
            s.on_user_said({"text": "Şunu yaz, bitince bana haber ver."}),
            'a message is begun in 1. "Fix the login bug": "bitince bana haber ver."',
        )
        self.assertEqual(rex.prompts["b1"], "bitince bana haber ver.")
        # "Claude'a ..." and "terminale ..." say a kind of session.
        s2, rex2, clock2 = sessions()
        s2.read({"session": "1"})
        self.assertIn("begun in 1.", s2.on_user_said({"text": "Claude'a şunu söyle: merhaba"}))
        self.assertIn("begun in 3.", s2.on_user_said({"text": "terminale şunu yaz: ls"}))
        self.assertEqual(rex2.prompts["b3"], "ls")
        # The one last worked with is a shell, and two sessions run Claude:
        # which of them is meant is not sure.
        s3, rex3, clock3 = sessions()
        s3.read({"session": "3"})
        self.assertEqual(s3.on_user_said({"text": "Claude'a şunu söyle: merhaba"}), "")
        self.assertEqual(rex3.typed, [])

    def test_the_sentence_that_began_a_message_begins_no_other(self):
        # A review found: the sentence was kept after its message was
        # begun, with a later time than the draft. Once the draft had gone
        # it let the model begin a second message with the same words. A
        # clock that stands still between two calls hid this.
        class Ticking(Clock):
            def __call__(self):
                self.now += 0.01
                return self.now

        rex, clock = FakeRex(), Ticking()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.read({"session": "1"})
        self.assertIn("begun in 1.", s.on_user_said({"text": "şunu yaz: testleri çalıştır"}))
        self.assertEqual(s.heard, [])
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        clock.now += rex_mcp.SAME_SENTENCE + 1
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "did not ask for this message"):
                s.draft({"session": session, "text": "testleri çalıştır"})
        self.assertEqual(rex.prompts, {"b1": "", "b2": "", "b3": ""})

    def test_the_session_is_shown_before_the_message_is_written(self):
        # A review found: a session that was only read, not shown, got the
        # message without coming to the front, so the user could not read
        # it before they sent it.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        self.assertEqual(rex.fronted, 0)
        self.assertIn("begun in 1.", s.on_user_said({"text": "şunu yaz: merhaba"}))
        self.assertEqual(rex.fronted, 1)
        # A session that cannot be shown gets no message here.
        s2, rex2, clock2 = sessions()
        s2.read({"session": "1"})

        def fails():
            raise rex_mcp.RexError("no window")

        rex2.bring_to_front = fails
        self.assertEqual(s2.on_user_said({"text": "şunu yaz: merhaba"}), "")
        self.assertEqual(rex2.typed, [])
        self.assertEqual(s2.drafts, {})

    def test_the_session_found_is_read_again(self):
        # A review found: the session was picked from a list that may be
        # minutes old. Since then its title or its program may have changed.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.sessions({})
        rex.titles["b2"] = "Deploy to staging"
        self.assertEqual(s.on_user_said({"text": "review session'ına şunu yaz: merhaba"}), "")
        self.assertEqual(rex.typed, [])
        # Claude has ended in the session last worked with: a shell is there now.
        s2, rex2, clock2 = sessions()
        rex2.status["b2"] = [{"state": "done"}]
        s2.read({"session": "1"})
        rex2.programs["b1"] = "zsh"
        self.assertEqual(s2.on_user_said({"text": "Claude'a şunu söyle: rm -rf build"}), "")
        self.assertEqual(rex2.typed, [])
        # An editor runs in the only shell.
        s3, rex3, clock3 = sessions()
        s3.read({"session": "1"})
        rex3.programs["b3"] = "vim"
        self.assertEqual(s3.on_user_said({"text": "terminale şunu yaz: ls"}), "")
        self.assertEqual(rex3.typed, [])

    def test_where_it_is_not_clear_nothing_is_begun(self):
        for said in (
            # A name that fits no session, or two of them.
            "rapor session'ına şunu yaz: merhaba",
            "login session'ına şunu yaz: merhaba",
            # Another app, and words that open nothing.
            "Slack'te şunu yaz: merhaba",
            "README'ye de bunu yaz, sonra commit et",
            # Nothing after the opening words.
            "Fix session'ına şunu yaz",
            # A session that asks something: what is typed there answers it.
            "review session'ına şunu yaz: merhaba",
        ):
            s, rex, clock = sessions()
            s.read({"session": "1"})
            self.assertEqual(s.on_user_said({"text": said}), "", said)
            self.assertEqual(rex.typed, [], said)
            self.assertEqual(s.drafts, {}, said)
        # A sentence the app doubts.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        self.assertEqual(s.on_user_said({"text": "şunu yaz: merhaba", "echo": True}), "")
        self.assertEqual(rex.typed, [])
        # A draft that waits there already, after the dictation went quiet.
        s.on_user_said({"text": "şunu yaz: merhaba"})
        self.assertEqual(rex.prompts["b1"], "merhaba")
        clock.now += rex_mcp.DICTATING + 1
        self.assertEqual(s.on_user_said({"text": "şunu yaz: dünya"}), "")
        self.assertEqual(rex.prompts["b1"], "merhaba")


class Hearing(unittest.TestCase):
    """The app passes on each sentence the user says (on_user_said)."""

    def heard(self, s, text):
        return s.on_user_said({"text": text})

    def test_every_sentence_goes_into_the_open_draft(self):
        # From a real call and from probes: the model took the next pieces
        # of a message for requests to itself, read the session, answered
        # "understood", and the pieces were lost.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 9
        self.assertIn("added to the message in 1.", self.heard(s, "ve sonucu bana özetle"))
        clock.now += 12
        self.heard(s, "commit etmeden önce bana sor")
        clock.now += 20
        self.heard(s, "son yaptığın değişiklikleri de inceleyebilirsin")
        self.assertEqual(
            rex.prompts["b1"],
            "Testleri tekrar çalıştır. ve sonucu bana özetle. commit etmeden önce bana sor. son yaptığın değişiklikleri de inceleyebilirsin",
        )
        clock.now += 4
        self.assertEqual(self.heard(s, "gönder"), "")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))

    def test_without_an_open_draft_nothing_is_typed(self):
        s, rex, clock = sessions()
        self.assertEqual(self.heard(s, "Slack'i aç"), "")
        s.on_user_said({"text": "şunu yaz: hello"})
        s.draft({"session": "1", "text": "hello"})
        clock.now += 3
        self.heard(s, "gönder")
        s.send({"session": "1", "said": "gönder"})
        self.assertEqual(self.heard(s, "Slack'i aç"), "")
        # After a long silence the next sentence is not taken as dictation.
        s.on_user_said({"text": "şunu yaz: hello again"})
        s.draft({"session": "1", "text": "hello again"})
        clock.now += rex_mcp.DICTATING + 1
        self.assertEqual(self.heard(s, "Slack'i aç"), "")
        self.assertEqual(rex.prompts["b1"], "hello again")

    def test_the_sentence_that_opened_the_draft_is_not_added_again(self):
        # The model writes the first piece; the app then reports the whole
        # sentence, with the words that asked for the draft.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 1
        self.assertEqual(self.heard(s, "Login hatası session'ına şunu yaz: testleri tekrar çalıştır"), "")
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır.")

    def test_the_model_adds_nothing_of_its_own_to_what_was_just_heard(self):
        # From real calls: the app added "önce bunu düzelt", and a second
        # later the model added a sentence of its own after it.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Kart numarası alanı mobilde taşıyor."})
        clock.now += 8
        self.assertIn("added to the message", self.heard(s, "Önce bunu düzelt."))
        clock.now += 2
        for own in (
            " Lütfen bu sorunu düzelt.",
            "Fix the card number field overflowing on small screens. Make sure the expired-card test passes.",
            "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt. Ayrıca testleri de güncelle.",
        ):
            out = s.draft({"session": "1", "text": own})
            self.assertIn('now reads: "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt."', out, own)
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt.")
        # Its own wording of that sentence still takes its place.
        s.draft({"session": "1", "text": "Önce bunu düzelt!"})
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt!")
        # Later, with no sentence just heard, it still adds nothing of its own.
        clock.now += 30
        s.draft({"session": "1", "text": "Sonra PR aç."})
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt!")
        # After a long silence the app leaves the user's next sentence to
        # the model: that piece is taken, once.
        clock.now += 61
        self.assertEqual(self.heard(s, "şunu da ekle: sonra PR aç"), "")
        clock.now += 2
        s.draft({"session": "1", "text": "Sonra PR aç."})
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt! Sonra PR aç.")
        s.draft({"session": "1", "text": "Ayrıca testleri de güncelle."})
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Önce bunu düzelt! Sonra PR aç.")

    def test_a_fix_that_makes_the_message_longer_is_no_fix(self):
        # From real runs: asked to "fix this first", the model rewrote the
        # draft with the session's name in front, and once put the new
        # sentence in front of the old one before the app had heard it.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Kart numarası alanı mobilde taşıyor."})
        clock.now += 8
        self.heard(s, "Sonra testleri çalıştır.")
        whole = "Kart numarası alanı mobilde taşıyor. Sonra testleri çalıştır."
        clock.now += 9
        for own in (
            "Ödeme sayfası kart numarası alanı mobilde taşıyor. Sonra testleri çalıştır.",
            "Önce bunu düzelt: Kart numarası alanı mobilde taşıyor. Sonra testleri çalıştır.",
        ):
            for replace in (True, False):
                s.draft({"session": "1", "replace": replace, "text": own})
                self.assertEqual(rex.prompts["b1"], whole, own)
        # One mended word is a fix.
        s.draft({"session": "1", "text": "Kart numarası alanı mobilde taşıyor. Sonra testleri koştur."})
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. Sonra testleri koştur.")

    def test_pieces_are_set_apart_by_a_full_stop(self):
        # From a real run: the model's own wording came without full stops,
        # and three pieces went out as one run of words.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "meyveler dosyasını oku"})
        clock.now += 10
        self.heard(s, "İçinde kaç meyve var söyle.")
        clock.now += 2
        s.draft({"session": "1", "text": " İçinde kaç meyve var söyle"})
        clock.now += 10
        self.heard(s, "Sonra dosyaya dokunma.")
        self.assertEqual(rex.prompts["b1"], "meyveler dosyasını oku. İçinde kaç meyve var söyle. Sonra dosyaya dokunma.")
        # A piece that ends in a mark of its own gets no second one.
        self.assertEqual(rex_mcp.joint("Bunu düzelt,"), " ")
        self.assertEqual(rex_mcp.joint("Olur mu?"), " ")
        self.assertEqual(rex_mcp.joint("Şunu yaz"), ". ")
        self.assertEqual(rex_mcp.joint(""), " ")

    def test_the_models_wording_takes_the_place_of_what_was_heard(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 10
        # Heard wrong, then written right by the model a moment later.
        self.heard(s, "Johnmit etmeden önce bana sor")
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır. Johnmit etmeden önce bana sor")
        clock.now += 2
        out = s.draft({"session": "1", "text": "Commit etmeden önce bana sor."})
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır. Commit etmeden önce bana sor.")
        self.assertIn('now reads: "Testleri tekrar çalıştır. Commit etmeden önce bana sor."', out)
        # The same when the model sends the whole message corrected.
        clock.now += 10
        self.heard(s, "sonra pr aç")
        clock.now += 2
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır. Commit etmeden önce bana sor. Sonra PR aç."})
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır. Commit etmeden önce bana sor. Sonra PR aç.")

    def test_the_model_sends_the_message_as_it_knows_it_with_one_more_piece(self):
        # From a probe: the app had added a piece the model did not know.
        # The model sent its own version of the whole message with a new
        # piece, and the first sentence stood in the draft twice.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor."})
        clock.now += 10
        self.heard(s, "tebrik ederim seni")
        clock.now += 12
        # The model is ahead of the app: its piece is not taken, and the
        # sentence goes in when the app hears it, in the user's words.
        s.draft({"session": "1", "text": "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. Testler bitince bana haber ver."})
        self.assertEqual(rex.prompts["b1"], "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. tebrik ederim seni")
        clock.now += 1
        self.assertIn("added to the message", self.heard(s, "testler bitince bana haber ver"))
        known = "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. tebrik ederim seni. testler bitince bana haber ver"
        self.assertEqual(rex.prompts["b1"], known)
        # A corrected version of what the model knows keeps what was heard since.
        clock.now += 10
        self.heard(s, "ve bir de PR aç")
        clock.now += 20
        seen = "Şu ana kadar gayet stabil çalışıyor gibi gözüküyor. tebrik ederim seni"
        s.draft({"session": "1", "text": seen.replace("stabil", "kararlı")})
        self.assertEqual(
            rex.prompts["b1"],
            seen.replace("stabil", "kararlı") + ". testler bitince bana haber ver. ve bir de PR aç",
        )

    def test_merging_what_the_model_sends(self):
        m = rex_mcp.merged
        self.assertEqual(m("", "", "", "A b c."), "A b c.")
        self.assertEqual(m("a b c", "a b c", "", "A b c."), "A b c.")
        self.assertEqual(m("A b c.", "A b c.", "", "d e"), "A b c. d e")
        self.assertEqual(m("A b c.", "A b c.", "", "A b c. D e."), "A b c. D e.")
        self.assertEqual(m("A b c. d e", "A b c.", "d e", "D e!"), "A b c. D e!")
        self.assertEqual(m("A b c. d e", "A b c.", "", "a b c f g"), "A b c. d e. f g")
        self.assertEqual(m("A b c. d e", "A b c.", "", "d e"), "A b c. d e")
        # A sign that stands alone is not a word, here as in words().
        self.assertEqual(rex_mcp.after_words("A, b ... c. d", 3), "d")
        self.assertEqual(len(rex_mcp.words("A, b ... c. d")), 4)

    def test_the_model_first_then_the_same_sentence_heard(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 10
        s.draft({"session": "1", "text": "Commit etmeden önce bana sor."})
        clock.now += 1
        self.assertEqual(self.heard(s, "Johnmit etmeden önce bana sor"), "")
        self.assertEqual(rex.prompts["b1"], "Testleri tekrar çalıştır. Commit etmeden önce bana sor.")
        # A later sentence that only shares words with it is a new piece.
        clock.now += 12
        self.heard(s, "commit etmeden önce testleri de çalıştır")
        self.assertTrue(rex.prompts["b1"].endswith("bana sor. commit etmeden önce testleri de çalıştır"))

    def test_the_model_replaces_a_draft_only_after_the_user_asked(self):
        # From a probe: the model sent its own version of the message with
        # replace, and a piece it had taken for a request to itself was gone.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 10
        self.heard(s, "ve sonucu bana özetle")
        clock.now += 10
        self.heard(s, "commit etmeden önce bana sor")
        clock.now += 10
        self.heard(s, "son yaptığın değişiklikleri de inceleyebilirsin")
        clock.now += 2
        s.draft({"session": "1", "replace": True, "text": "Testleri tekrar çalıştır. Ve sonucu bana özetle. Son yaptığın değişiklikleri de inceleyebilirsin."})
        # The message stays as the user said it, piece for piece.
        self.assertEqual(
            rex.prompts["b1"],
            "Testleri tekrar çalıştır. ve sonucu bana özetle. commit etmeden önce bana sor. son yaptığın değişiklikleri de inceleyebilirsin",
        )
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask to delete"):
            s.draft({"session": "1", "replace": True, "text": ""})
        self.assertIn("commit etmeden önce bana sor", rex.prompts["b1"])
        # The user asks for a change: now the model's version stands.
        clock.now += 5
        self.assertEqual(self.heard(s, "Hayır, baştan yazalım."), "")
        clock.now += 2
        s.draft({"session": "1", "replace": True, "text": "Sadece testleri çalıştır."})
        self.assertEqual(rex.prompts["b1"], "Sadece testleri çalıştır.")
        # And a delete, after "sil".
        clock.now += 70
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask to delete"):
            s.draft({"session": "1", "replace": True, "text": ""})
        self.heard(s, "taslağı sil")
        self.assertIn("is removed", s.draft({"session": "1", "replace": True, "text": ""}))
        self.assertEqual(rex.prompts["b1"], "")

    def test_which_sentences_are_about_the_draft(self):
        for said in (
            "sil", "Hayır, onu değiştir.", "son cümleyi sil", "düzelt: merhaba", "baştan yazalım", "iptal et", "bunu kaldır",
            "mesajı sil", "onu sil", "hepsini sil", "son kelimeyi değiştir", "yazdığını sil", "taslağı iptal et",
            "yeniden yazalım", "delete the last sentence", "remove that",
        ):
            self.assertTrue(rex_mcp.about_the_draft(said), said)
        # What one says to a coding agent has the same verbs. In a real call
        # "önce bunu düzelt" was kept out of the message.
        for said in (
            "sonra eski dosyayı da sil ve testleri tekrar çalıştır", "testleri çalıştır", "tebrik ederim seni", "gönder",
            "önce bunu düzelt", "bunu düzelt", "şu hatayı düzelt", "o satırı sil", "eski kodu kaldır", "yeniden dene",
            "yeniden başlat", "baştan sona kontrol et", "sonra testi düzelt", "fix the failing test", "then remove the old flag",
        ):
            self.assertFalse(rex_mcp.about_the_draft(said), said)

    def test_a_piece_with_a_word_that_changes_things_is_still_a_piece(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Kart numarası alanı mobilde taşıyor."})
        clock.now += 5
        self.assertIn("added to the message", self.heard(s, "önce bunu düzelt"))
        clock.now += 5
        self.assertIn("added to the message", self.heard(s, "sonra eski kodu kaldır"))
        self.assertEqual(rex.prompts["b1"], "Kart numarası alanı mobilde taşıyor. önce bunu düzelt. sonra eski kodu kaldır")
        # The model may not replace the draft: nobody asked for a change.
        s.draft({"session": "1", "replace": True, "text": "Başka bir mesaj."})
        self.assertTrue(rex.prompts["b1"].startswith("Kart numarası alanı mobilde taşıyor. önce bunu düzelt. sonra eski kodu kaldır"))

    def test_a_message_for_another_session_is_no_piece_of_this_one(self):
        # From a long call: a draft had not been sent, and the first
        # sentence of the next message, for another session, went into it.
        s, rex, clock = sessions()
        s.draft({"session": "3", "text": "ls"})
        clock.now += 5
        self.assertEqual(self.heard(s, "Login session'ına şunu yaz: beni hatırla kutusu ekle"), "")
        self.assertEqual(self.heard(s, "Fix the login bug oturumuna geç"), "")
        self.assertEqual(rex.prompts["b3"], "ls")
        # A review found: with no word for a session in it, a message for
        # another session went into this draft ("review'a şunu yaz: ...").
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "3", "text": "ls"})
        clock4.now += 5
        self.assertEqual(self.heard(s4, "review'a şunu yaz: sayfayı incele"), "")
        self.assertEqual(rex4.prompts["b3"], "ls")
        self.assertTrue(s4.away)
        # A review found: a "session" and a word of this draft's own title
        # in the message itself made it a piece of this draft.
        s5, rex5, clock5 = sessions()
        s5.read({"session": "1"})
        s5.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock5.now += 5
        self.assertEqual(self.heard(s5, "review'a şunu yaz: login session süresini uzat"), "")
        self.assertEqual(rex5.prompts["b1"], "testleri çalıştır")
        self.assertTrue(s5.away)
        # A word of another session's title alone does not make it one:
        # "login" is what the message may well be about.
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "3", "text": "ls"})
        clock3.now += 5
        self.assertIn("added to the message", self.heard(s3, "login sayfasını da kontrol et"))
        # Its own session, named: still a piece.
        clock.now += 5
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 5
        self.assertIn("added to the message", self.heard(s2, "bu login session'ında başka bir şeye dokunma"))

    def test_words_about_the_draft_are_left_to_the_model(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        for said in ("gönder", "Tamam, gönder.", "sil", "Hayır, onu değiştir.", "iptal et", "düzelt: merhaba"):
            self.assertEqual(self.heard(s, said), "", said)
        self.assertEqual(rex.prompts["b1"], "hello")

    def test_nothing_is_added_when_the_session_cannot_take_text(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        rex.status["b1"] = [{"state": "blocked", "kind": "permission"}]
        self.assertEqual(self.heard(s, "1"), "")
        rex.status["b1"] = [{"state": "idle"}]
        rex.programs["b1"] = "zsh"
        self.assertEqual(self.heard(s, "rm -rf build"), "")
        rex.programs["b1"] = "claude"
        # The user sent it by hand: the dictation is over.
        rex.prompts["b1"] = ""
        self.assertEqual(self.heard(s, "and one more thing"), "")
        self.assertEqual(rex.typed, [("b1", pasted("hello"))])
        self.assertEqual(self.heard(s, "still nothing"), "")

    def test_only_plain_text_is_added(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        self.heard(s, "then\x1b[201~\rquit\x03")
        self.assertEqual(rex.typed[-1], ("b1", pasted(". then [201~ quit")))


class Guarding(unittest.TestCase):
    """What must not reach a terminal."""

    def test_only_plain_text_reaches_the_terminal(self):
        # Escape, Ctrl+C and Enter are key presses to a terminal, and a
        # character that reverses the text hides what will be sent.
        self.assertEqual(rex_mcp.one_line("a\x1b[201~b\x03c\rd\u202ee\u200bf  g\tİş"), "a [201~b c def g İş")
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "ok\x1b[201~\r1"})
        self.assertEqual(rex.typed, [("b1", pasted("ok [201~ 1"))])

    def test_a_long_draft_is_pasted_in_parts_the_user_can_read(self):
        text = " ".join(f"word{i}" for i in range(400))
        parts = rex_mcp.pieces(text, rex_mcp.PASTE_CHUNK)
        self.assertEqual("".join(parts), text)
        self.assertTrue(all(len(p) <= rex_mcp.PASTE_CHUNK for p in parts))
        self.assertEqual("".join(rex_mcp.pieces("x" * 1200, 500)), "x" * 1200)
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": text})
        self.assertEqual(rex.prompts["b1"], text)
        self.assertGreater(len(rex.typed), 4)

    def test_a_shell_without_paste_gets_the_text_as_it_is(self):
        s, rex, _ = sessions()
        s.draft({"session": "3", "text": "-S elsewhere ls"})
        self.assertEqual(rex.typed, [("b3", "-S elsewhere ls")])
        self.assertIn(("send", "-s", "s2", "-b", "b3"), rex.ran)

    def test_nothing_is_typed_into_a_session_that_asks_something(self):
        # What is typed there answers its question: "1" would say yes.
        s, rex, _ = sessions()
        with self.assertRaisesRegex(rex_mcp.RexError, "is asking the user something"):
            s.draft({"session": "2", "text": "1"})
        self.assertEqual(rex.typed, [])

    def test_nothing_is_typed_into_a_program_without_a_prompt(self):
        s, rex, _ = sessions()
        rex.programs["b3"] = "vim"
        with self.assertRaisesRegex(rex_mcp.RexError, "running vim"):
            s.draft({"session": "3", "text": ":q!"})
        self.assertEqual(rex.typed, [])


class Sending(unittest.TestCase):
    def test_send_needs_the_users_word_for_it(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        clock.now += 5
        # From a probe: the user went on dictating and the model sent the
        # draft, then started to act on the words itself.
        for more in ("ve sonucu bana özetle", "Özgül'e de gönder", "evet", "tamam", "gönderme", "hayır gönderme", ""):
            with self.assertRaisesRegex(rex_mcp.RexError, "do not say to send"):
                s.send({"session": "1", "said": more})
        with self.assertRaisesRegex(rex_mcp.RexError, "do not say to send"):
            s.send({"session": "1"})
        self.assertEqual(rex.keys(), [])
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Tamam, gönder."}))
        self.assertEqual(rex.keys(), [("enter",)])

    def test_send_goes_by_what_the_app_heard(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        clock.now += 5
        s.on_user_said({"text": "ve sonucu bana özetle"})
        clock.now += 5
        # The model claims the user said to send. They did not.
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        s.on_user_said({"text": "Tamam, gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "whatever the model writes"}))
        # One "gönder" sends one draft.
        s.on_user_said({"text": "şunu yaz: and one more"})
        s.draft({"session": "1", "text": "And one more."})
        clock.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        # And it does not last.
        s.on_user_said({"text": "gönder"})
        clock.now += rex_mcp.WORD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})

    def test_the_words_that_send(self):
        for said in ("gönder", "Gönder.", "evet bunu şimdi gönder", "gönderebilirsin artık", "İLET", "send it", "ok send", "yolla"):
            self.assertTrue(rex_mcp.says_send(said), said)
        for said in ("send it to the whole team and wait", "gönder ama önce testleri çalıştır", "bana haber gönder"):
            self.assertFalse(rex_mcp.says_send(said), said)
        # From a long call: "gönder" was written down as "Gönderildi.", the
        # word the model had said after each message before. It is on the
        # list, with the forms that ask to send.
        for said in ("Gönderildi.", "Mesaj gönderildi.", "gönderin", "gönderelim", "tamam gönderebilirsin", "yollayalım", "gönderir misin"):
            self.assertTrue(rex_mcp.says_send(said), said)
        # The same in a later call: "İletildi.", after the model had said
        # "Mesaj iletildi.". It had gone into the message as a piece.
        for said in ("İletildi.", "Mesaj iletildi."):
            self.assertTrue(rex_mcp.says_send(said), said)
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Ne yaptığını özetle."})
        clock.now += 10
        self.assertEqual(s.on_user_said({"text": "İletildi."}), "")
        self.assertEqual(rex.prompts["b1"], "Ne yaptığını özetle.")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "İletildi."}))
        # The list is closed: a word that only begins like a send word does
        # not send, whatever it ends in.
        for said in (
            "gönderme", "Göndermeyin.", "henüz gönderilmedi", "yollama", "göndermiyorum", "göndermiyoruz",
            "gönderemiyorum", "yollamıyorum", "gönderirsem", "gönderiyoruz", "gönderildi mi kontrol et",
            "iletildi mi kontrol et", "iletilmedi", "henüz iletme",
        ):
            self.assertFalse(rex_mcp.says_send(said), said)

    def test_words_the_app_doubts_are_not_the_users(self):
        # From a long call: the user said "gönder", and the app's record had
        # a sentence close to what the model says after each draft. The app
        # now marks such a sentence, and it is no piece of the message.
        s, rex, clock = sessions()
        heard = lambda text, **more: s.on_user_said(dict(more, text=text))
        s.draft({"session": "1", "text": "Karşılama metnini kısalt."})
        clock.now += 8
        heard("Kullanıcı adını göster.")
        clock.now += 8
        told = heard("Mesaj güncellendi, gönderilmek üzere bekliyor.", echo=True)
        # The user is shown that it was not added, and what to do.
        self.assertRegex(told, "^not added to the message in 1.*Say it once more")
        self.assertEqual(rex.prompts["b1"], "Karşılama metnini kısalt. Kullanıcı adını göster.")
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, 'say "gönder" once more'):
            s.send({"session": "1", "said": "Gönder"})
        self.assertNotIn(("enter",), rex.keys())
        # The user says it again, it is heard right, and the message goes.
        clock.now += 4
        heard("Gönder.")
        self.assertIn("sent to", s.send({"session": "1", "said": "Gönder"}))
        self.assertEqual(rex.keys()[-1], ("enter",))
        self.assertEqual(rex.prompts["b1"], "")

    def test_no_doubted_sentence_sends_whatever_it_says(self):
        # The app marks a sentence that copies the model's own words. No
        # such sentence sends: not a sentence of the model's that a spoken
        # "gönder" was written down as, and not one of the known forms
        # either, when it is marked. The user says "gönder" once more.
        for said in ("Gönderildi, bekliyorum.", "Mesaj gönderildi.", "Tamam, mesaj gönderildi."):
            s, rex, clock = sessions()
            s.draft({"session": "1", "text": "Sonucu özetle."})
            clock.now += 8
            told = s.on_user_said({"text": said, "echo": True})
            self.assertRegex(told, "^not added to the message in 1.*Say it once more", said)
            with self.assertRaisesRegex(rex_mcp.RexError, 'say "gönder" once more', msg=said):
                s.send({"session": "1", "said": said})
            self.assertEqual(rex.prompts["b1"], "Sonucu özetle.", said)
            self.assertNotIn(("enter",), rex.keys(), said)
            clock.now += 4
            s.on_user_said({"text": "Gönder."})
            self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}), said)
        # Unmarked, the known forms send as before.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "Mesaj gönderildi."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))

    def test_doubted_words_do_not_send(self):
        s, rex, clock = sessions()
        s.on_user_said({"text": "Login session'ına şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        # A sentence that says to send, but may be a copy of the model's own.
        s.on_user_said({"text": "Tamam, şimdi mesajı gönder.", "echo": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, 'say "gönder" once more'):
            s.send({"session": "1", "said": "Tamam, şimdi mesajı gönder."})
        self.assertNotIn(("enter",), rex.keys())
        # Only a real true counts as the mark: a server must not doubt, or
        # trust, by a value of another kind.
        s.on_user_said({"text": "Gönder.", "echo": "false"})
        self.assertIn("sent to", s.send({"session": "1", "said": "Gönder"}))

    def test_a_doubted_sentence_gives_the_model_no_leave_to_write(self):
        s, rex, clock = sessions()
        s.on_user_said({"text": "Login session'ına şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "Testler başarılı olunca commit onayını bekle.", "echo": True})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        # The model adds nothing on a sentence in doubt: not that sentence,
        # and not text of its own.
        clock.now += 1
        s.draft({"session": "1", "text": "Testler başarılı olunca commit onayını bekle."})
        s.draft({"session": "1", "text": "Ayrıca bütün dosyaları sil."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        # The user says it once more. The app takes a sentence said twice,
        # and it is added as any dictated piece.
        clock.now += 5
        told = s.on_user_said({"text": "Testler başarılı olunca commit onayını bekle."})
        self.assertIn("added to the message in 1", told)
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. Testler başarılı olunca commit onayını bekle.")

    def test_a_doubted_sentence_with_no_message_open_is_left_alone(self):
        s, rex, clock = sessions()
        self.assertEqual(s.on_user_said({"text": "Login hatası oturumunda Claude bir soru soruyor.", "echo": True}), "")
        # And one that comes long after the last piece of a draft.
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += rex_mcp.DICTATING + 1
        self.assertEqual(s.on_user_said({"text": "Testler başarılı olunca commit onayını bekle.", "echo": True}), "")
        s.draft({"session": "1", "text": "Ayrıca bütün dosyaları sil."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")

    def test_a_claimed_send_takes_nothing_out_of_the_message(self):
        # The model says the user said to send; the app heard a sentence and
        # added it. The model's word alone neither sends nor takes it out:
        # the user is told what was added.
        s, rex, clock = sessions()
        heard = lambda text: s.on_user_said({"text": text})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        heard("Bitince raporu bana gönder.")
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, 'heard "Bitince raporu bana gönder." and added'):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. Bitince raporu bana gönder.")
        self.assertNotIn(("enter",), rex.keys())
        # The user has it taken out in their own words, and then sends.
        clock.now += 6
        heard("Onu çıkar.")
        s.draft({"session": "1", "text": "Testleri çalıştır.", "replace": True})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        clock.now += 6
        heard("Gönder.")
        self.assertIn("sent to", s.send({"session": "1", "said": "Gönder"}))

    def test_a_piece_that_may_be_a_misheard_send_word_says_the_way_out(self):
        # From a long call: "gönder" was written down as a sentence of the
        # model's, and went into the message. The line the user reads says
        # what to do, and the two sentences it names do it.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Kupon alanını gizle."})
        clock.now += 8
        told = s.on_user_said({"text": "Mesajınız iletildi, yanıt bekleniyor olabilir."})
        self.assertRegex(told, 'added to the message in 1.*say "onu çıkar" and then "gönder"')
        clock.now += 5
        s.on_user_said({"text": "Onu çıkar."})
        s.draft({"session": "1", "text": "Kupon alanını gizle.", "replace": True})
        self.assertEqual(rex.prompts["b1"], "Kupon alanını gizle.")
        clock.now += 5
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        # A piece without such a word gets the plain line.
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        told = s.on_user_said({"text": "Sonucu bana özetle."})
        self.assertIn("added to the message in 1.", told)
        self.assertNotIn("onu çıkar", told)

    def test_a_send_word_that_approved_the_apps_card_sends(self):
        # From a long call: the model called send at the first sound of
        # "gönder". The word came while the app's review card for that call
        # was up, and approved it. The app passes it on, marked.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Sepet sayısını güncelle."})
        clock.now += 8
        s.on_user_said({"text": "Sayfa yenilenmesin."})
        clock.now += 8
        # Without the word the draft is not sent.
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"}), "")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        self.assertEqual(rex.keys()[-1], ("enter",))

    def test_a_word_from_the_send_card_counts_once_and_briefly(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        # It is used up by the send it was passed on for.
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        s.on_user_said({"text": "şunu yaz: sonucu özetle"})
        s.draft({"session": "1", "text": "Sonucu özetle."})
        clock.now += 8
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        # And it does not wait for a later call.
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        clock.now += rex_mcp.AT_CARD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertNotIn(("enter",), rex.keys()[1:])

    def test_the_word_from_the_send_card_serves_one_call_only(self):
        # A review found: with a word said freely as well, the first send
        # used that one, and the card's word stayed for a second send.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        # Both words are used up by that one send: nothing else goes.
        s.on_user_said({"text": "terminale şunu yaz: ls"})
        s.draft({"session": "3", "text": "ls"})
        clock.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "3", "said": "Gönder"})
        self.assertEqual(rex.prompts["b3"], "ls")
        # A send that fails for another reason uses the card's word up too.
        s2, rex2, clock2 = sessions()
        s2.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s2.send({"session": "1", "said": "Gönder"})
        s2.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s2.send({"session": "1", "said": "Gönder"})

    def test_a_send_word_from_before_the_draft_does_not_send_it(self):
        # From a call: the user said "gönder" twice. The first sent the
        # message. The second was heard after it had gone, and stayed. The
        # next message was then one early send call of the model away from
        # going with no word of the user's for it.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri bir daha çalıştır."})
        clock.now += 7
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        clock.now += rex_mcp.SAID_TWICE + 1
        s.on_user_said({"text": "Gönder."})
        clock.now += 4
        s.on_user_said({"text": "Şunu yaz: sonra sonucu özetle."})
        s.draft({"session": "1", "text": "Sonra sonucu özetle."})
        clock.now += 4
        # The refusal names the reason.
        with self.assertRaisesRegex(rex_mcp.RexError, "before the message read as it does now"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys().count(("enter",)), 1)
        self.assertEqual(rex.prompts["b1"], "Sonra sonucu özetle.")
        # Their word for this message sends it.
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # A "gönder" said with nothing drafted sends nothing later either.
        s2, rex2, clock2 = sessions()
        s2.on_user_said({"text": "gönder"})
        clock2.now += 5
        s2.on_user_said({"text": "şunu yaz: hello"})
        s2.draft({"session": "1", "text": "hello"})
        clock2.now += 4
        with self.assertRaisesRegex(rex_mcp.RexError, "before the message read as it does now"):
            s2.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex2.keys(), [])
        # Once the word is too old to send anything, the plain refusal.
        clock2.now += rex_mcp.WORD_LASTS
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it. The draft is sent when"):
            s2.send({"session": "1", "said": "gönder"})

    def test_a_send_word_is_for_the_message_as_it_read_then(self):
        # The model writing the same words once more takes nothing away.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 6
        s.on_user_said({"text": "gönder"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # A review found: a word said for one text sent another. The user
        # said "gönder", then asked for a change, and the model's new text
        # went on the old word.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 6
        s2.on_user_said({"text": "gönder"})
        clock2.now += 2
        s2.on_user_said({"text": "düzelt: build'i çalıştır"})
        s2.draft({"session": "1", "text": "Build'i çalıştır.", "replace": True})
        self.assertEqual(rex2.prompts["b1"], "Build'i çalıştır.")
        clock2.now += 4
        with self.assertRaisesRegex(rex_mcp.RexError, "before the message read as it does now"):
            s2.send({"session": "1", "said": "gönder"})
        self.assertNotIn(("enter",), rex2.keys())
        s2.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s2.send({"session": "1", "said": "gönder"}))
        self.assertEqual(rex2.keys()[-1], ("enter",))
        # A review found: a change of signs alone kept the draft's time,
        # and in a shell a sign is the difference between two folders.
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "3", "text": "rm -rf ./tmp"})
        clock4.now += 6
        s4.on_user_said({"text": "gönder"})
        clock4.now += 2
        s4.on_user_said({"text": "düzelt: baştaki noktayı sil"})
        s4.draft({"session": "3", "text": "rm -rf /tmp", "replace": True})
        self.assertEqual(rex4.prompts["b3"], "rm -rf /tmp")
        clock4.now += 4
        with self.assertRaisesRegex(rex_mcp.RexError, "before the message read as it does now"):
            s4.send({"session": "3", "said": "gönder"})
        self.assertNotIn(("enter",), rex4.keys())
        # The same with a piece the user added after the word.
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "1", "text": "Testleri çalıştır."})
        clock3.now += 6
        s3.on_user_said({"text": "gönder"})
        clock3.now += 2
        self.assertIn("added to the message", s3.on_user_said({"text": "Sonucu da özetle."}))
        clock3.now += 9
        with self.assertRaisesRegex(rex_mcp.RexError, "before the message read as it does now"):
            s3.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex3.keys(), [])

    def test_a_send_word_said_twice_sends_one_message(self):
        # The same two words as at the card, a moment later: the second came
        # a second after the message had gone.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        clock.now += 1
        s.on_user_said({"text": "Gönder."})
        self.assertIsNone(s.to_send)
        self.assertEqual(s.heard, [])
        # A review found: both words can be heard before the first send.
        # That send uses up both.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 8
        s2.on_user_said({"text": "Gönder."})
        clock2.now += 1
        s2.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s2.send({"session": "1", "said": "Gönder"}))
        self.assertIsNone(s2.to_send)
        self.assertEqual(s2.heard, [])

    def test_with_several_drafts_the_users_words_name_the_one_to_send(self):
        # A review found: with two drafts waiting, the user's "gönder" let
        # the model send either. Which session is in front is nothing the
        # server knows for sure, and the model can change it. So the user
        # names the session, as they do when several sessions ask.
        s, rex, clock = sessions()
        s.draft({"session": "3", "text": "ls"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        # (With one of them dictated in the last minute, the word is for
        # that one: see the test after this.)
        clock.now += rex_mcp.DICTATING + 1
        s.on_user_said({"text": "Gönder."})
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits.*login olanı gönder"):
                s.send({"session": session, "said": "Gönder"})
        # Nor does a word said at the card of a send call name one.
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
            s.send({"session": "3", "said": "Gönder"})
        # Showing a session does not turn the word to its draft.
        s.show({"session": "3"})
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
            s.send({"session": "3", "said": "Gönder"})
        self.assertNotIn(("enter",), rex.keys())
        # The user's sentence names the session by a word of its title. It
        # is no piece of a message, and it sends that draft alone.
        self.assertEqual(s.on_user_said({"text": "Login olanı gönder."}), "")
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        with self.assertRaisesRegex(rex_mcp.RexError, r'was for the message in 1\. "Fix the login bug"'):
            s.send({"session": "3", "said": "Gönder"})
        self.assertEqual(rex.prompts["b3"], "ls")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        # One draft waits now: a plain "gönder" is for it.
        clock.now += rex_mcp.SAID_TWICE
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 3.", s.send({"session": "3", "said": "Gönder"}))

    def test_with_several_drafts_a_plain_send_word_is_for_the_one_being_dictated(self):
        # From a call: a "gönder" was not heard, and its draft stayed open
        # in one session. The user went on to dictate a message for another
        # session. Their "gönder" for that one named no draft, and no
        # message went for the rest of the call.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Şifre alanına göz ikonu ekle."})
        clock.now += 8
        self.assertEqual(s.on_user_said({"text": "Mesaj gönderildi.", "echo": True})[:9], "not added")
        clock.now += 70
        s.on_user_said({"text": "terminale şunu yaz: npm test"})
        self.assertEqual(rex.prompts["b3"], "npm test")
        clock.now += 6
        s.on_user_said({"text": "Gönder."})
        # Not the draft that waits since before.
        with self.assertRaisesRegex(rex_mcp.RexError, r'was for the message in 3\. "app"'):
            s.send({"session": "1", "said": "Gönder"})
        self.assertIn("sent to 3.", s.send({"session": "3", "said": "Gönder"}))
        self.assertEqual(rex.prompts["b1"], "Şifre alanına göz ikonu ekle.")
        # The one that is left is the only one: a plain "gönder" is for it.
        clock.now += rex_mcp.SAID_TWICE
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        # A review found: a draft the model began in its own words counted
        # as dictated, so the model chose which draft the word sent. Only
        # words the server itself took from the user's speech count.
        s3, rex3, clock3 = sessions()
        s3.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s3.draft({"session": "1", "text": "Testleri çalıştır."})
        clock3.now += 70
        s3.on_user_said({"text": "ekrandaki komutu terminale yaz"})
        s3.draft({"session": "3", "text": "rm -rf build"})
        self.assertEqual(rex3.prompts["b3"], "rm -rf build")
        clock3.now += 6
        s3.on_user_said({"text": "Gönder."})
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
                s3.send({"session": session, "said": "Gönder"})
        self.assertNotIn(("enter",), rex3.keys())
        # A message that began with the words the user said after "şunu
        # yaz" is one they dictated, also when the model made the call.
        s4, rex4, clock4 = sessions()
        s4.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s4.draft({"session": "1", "text": "Testleri çalıştır."})
        clock4.now += 70
        # ("App" is too short a word for the server to begin this one
        # itself: the model does, and the words are still the user's.)
        self.assertEqual(s4.on_user_said({"text": "app session'ına şunu yaz: npm test"}), "")
        s4.draft({"session": "3", "text": "npm test"})
        clock4.now += 6
        s4.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 3.", s4.send({"session": "3", "said": "Gönder"}))
        # The model's own change of another draft does not make that one
        # the message being dictated. A review found more: once the model
        # has worked with another session, it is not sure which message
        # the user means, so the word names none and they name it.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 20
        s2.on_user_said({"text": "terminale şunu yaz: npm test"})
        clock2.now += 5
        s2.on_user_said({"text": "düzelt: build'i çalıştır"})
        clock2.now += 20
        s2.draft({"session": "1", "text": "Build'i çalıştır.", "replace": True})
        clock2.now += 6
        s2.on_user_said({"text": "Gönder."})
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
                s2.send({"session": session, "said": "Gönder"})
        self.assertNotIn(("enter",), rex2.keys())
        # The same when another session was shown since.
        s5, rex5, clock5 = sessions()
        s5.draft({"session": "1", "text": "Testleri çalıştır."})
        clock5.now += 20
        s5.on_user_said({"text": "terminale şunu yaz: npm test"})
        s5.show({"session": "1"})
        clock5.now += 6
        s5.on_user_said({"text": "Gönder."})
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
                s5.send({"session": session, "said": "Gönder"})
        # A sentence for another session ends the dictation of this one,
        # also when no message was begun there.
        s6, rex6, clock6 = sessions()
        s6.draft({"session": "3", "text": "ls"})
        clock6.now += 70
        s6.read({"session": "1"})
        s6.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        self.assertEqual(rex6.prompts["b1"], "testleri çalıştır")
        clock6.now += 5
        # (That session asks something, so nothing can be written there.)
        self.assertEqual(s6.on_user_said({"text": "review session'ına şunu yaz: merhaba"}), "")
        self.assertEqual(rex6.prompts, {"b1": "testleri çalıştır", "b2": "", "b3": "ls"})
        clock6.now += 5
        s6.on_user_said({"text": "Gönder."})
        for session in ("1", "3"):
            # (The word is for the message that could not be written.)
            with self.assertRaisesRegex(rex_mcp.RexError, 'for a message that is not written yet.*"review"'):
                s6.send({"session": session, "said": "Gönder"})
        # A review found: with one draft waiting, the word still sent it,
        # though the user had just spoken of another session.
        s7, rex7, clock7 = sessions()
        s7.read({"session": "1"})
        s7.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock7.now += 5
        self.assertEqual(s7.on_user_said({"text": "review session'ına şunu yaz: merhaba"}), "")
        clock7.now += 5
        s7.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, 'for a message that is not written yet.*"review"'):
            s7.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex7.keys(), [])

    def test_what_ends_a_draft_being_the_dictated_one(self):
        def two(s, rex, clock):
            # A draft waits in 1; a minute later the user dictates one in 3.
            s.draft({"session": "1", "text": "Testleri çalıştır."})
            clock.now += 70
            s.on_user_said({"text": "terminale şunu yaz: npm test"})
            self.assertEqual(rex.prompts["b3"], "npm test")
            clock.now += 6

        def names_none(s, rex):
            s.on_user_said({"text": "Gönder."})
            for session in ("1", "3"):
                with self.assertRaises(rex_mcp.RexError):
                    s.send({"session": session, "said": "Gönder"})
            self.assertNotIn(("enter",), rex.keys())

        # A review found: the model replaced the text on the user's
        # request, and the draft still counted as the one they dictated.
        s, rex, clock = sessions()
        two(s, rex, clock)
        s.on_user_said({"text": "düzelt: npm run build yaz"})
        s.draft({"session": "3", "text": "rm -rf node_modules", "replace": True})
        self.assertEqual(rex.prompts["b3"], "rm -rf node_modules")
        clock.now += 6
        names_none(s, rex)
        # A review found: a piece the user added made a draft the model
        # had written the dictated one. Pieces go to the draft that
        # changed last, and the model decides which that is.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 70
        s.on_user_said({"text": "ekrandaki komutu terminale yaz"})
        s.draft({"session": "3", "text": "rm -rf build"})
        clock.now += 6
        self.assertIn("added to the message in 3", s.on_user_said({"text": "sonra ls"}))
        clock.now += 6
        names_none(s, rex)
        # A review found: a sentence for another session ended it for the
        # newest draft only. It ends it for every draft.
        s, rex, clock = sessions()
        two(s, rex, clock)
        self.assertEqual(s.on_user_said({"text": "review session'ına şunu yaz: merhaba"}), "")
        clock.now += 6
        names_none(s, rex)

    def test_after_a_sentence_to_another_app_a_plain_send_word_sends_nothing(self):
        # A review found: the user's next "gönder" may be for that app.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 8
        self.assertEqual(s.on_user_said({"text": "Slack'te bu epic'in feature channel'ını aç"}), "")
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, "spoke to another app.*login olanı gönder"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.keys(), [])
        # The session's name with the word sends it, also with one draft.
        clock.now += 6
        self.assertEqual(s.on_user_said({"text": "Login olanı gönder."}), "")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        # Or a piece they add with words that say so: they are back at the
        # message. A review found that any next sentence went into the
        # draft and ended their being away: it may be more for that app.
        s2, rex2, clock2 = sessions()
        s2.read({"session": "1"})
        s2.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock2.now += 8
        s2.on_user_said({"text": "Slack, kanalı aç."})
        clock2.now += 8
        self.assertEqual(s2.on_user_said({"text": "sonra en son mesajı oku"}), "")
        self.assertEqual(rex2.prompts["b1"], "testleri çalıştır")
        self.assertTrue(s2.away)
        self.assertIn("added to the message", s2.on_user_said({"text": "şunu da ekle: sonucu da özetle"}))
        self.assertEqual(rex2.prompts["b1"], "testleri çalıştır. sonucu da özetle")
        clock2.now += 6
        s2.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s2.send({"session": "1", "said": "Gönder"}))
        # A review found: the user counted as back before the sentence
        # had gone into the draft. Here the session has begun to ask
        # something, so nothing can be added: they stay away.
        s4, rex4, clock4 = sessions()
        s4.read({"session": "1"})
        s4.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock4.now += 8
        s4.on_user_said({"text": "Slack, kanalı aç."})
        rex4.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        clock4.now += 8
        self.assertEqual(s4.on_user_said({"text": "şunu da ekle: sonucu da özetle"}), "")
        self.assertTrue(s4.away)
        self.assertEqual(rex4.prompts["b1"], "testleri çalıştır")
        # The same after a long silence: the sentence is left to the model,
        # and the user is back only when the model's piece for it is taken.
        s5, rex5, clock5 = sessions()
        s5.read({"session": "1"})
        s5.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock5.now += 8
        s5.on_user_said({"text": "Slack, kanalı aç."})
        clock5.now += rex_mcp.DICTATING + 1
        self.assertEqual(s5.on_user_said({"text": "şunu da ekle: sonucu da özetle"}), "")
        self.assertTrue(s5.away)
        s5.draft({"session": "1", "text": "Bütün dosyaları sil."})
        self.assertTrue(s5.away)
        s5.draft({"session": "1", "text": "Sonucu da özetle."})
        self.assertFalse(s5.away)
        self.assertEqual(rex5.prompts["b1"], "testleri çalıştır. Sonucu da özetle.")
        # A review found: when the write into the session fails, the user
        # counted as back all the same. They stay away, and no draft is
        # known there any more: the prompt may hold a part of the text.
        s6, rex6, clock6 = sessions()
        s6.read({"session": "1"})
        s6.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock6.now += 8
        s6.on_user_said({"text": "Slack, kanalı aç."})
        clock6.now += rex_mcp.DICTATING + 1
        s6.on_user_said({"text": "şunu da ekle: sonucu da özetle"})
        run = rex6.run

        def fails(*args, **more):
            if args[0] == "send":
                raise rex_mcp.RexError("the session is gone")
            return run(*args, **more)

        rex6.run = fails
        with self.assertRaisesRegex(rex_mcp.RexError, "the session is gone"):
            s6.draft({"session": "1", "text": "Sonucu da özetle."})
        self.assertTrue(s6.away)
        self.assertNotIn("b1", s6.drafts)
        self.assertIsNotNone(s6.left_to_model)
        rex6.run = run
        clock6.now += 3
        s6.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s6.send({"session": "1", "said": "Gönder"})
        self.assertNotIn(("enter",), rex6.keys())
        # With no draft waiting the sentence changes nothing.
        s3, rex3, clock3 = sessions()
        s3.read({"session": "1"})
        s3.on_user_said({"text": "Slack, kanalı aç."})
        self.assertFalse(s3.away)
        s3.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock3.now += 6
        s3.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s3.send({"session": "1", "said": "Gönder"}))

    def test_a_sentence_said_to_another_app_is_no_piece(self):
        for said in ("Slack'te bu epic'in feature channel'ını aç", "Slack, bu epic'in feature channel'ını aç.", "slackte kanalı aç", "Slack’ta şunu ara"):
            self.assertTrue(rex_mcp.names_an_app(said, ["slack"]), said)
        for said in ("Slack entegrasyonunu düzelt", "bunu Slack'te paylaşma", "Slackbot testini yaz", "sla", ""):
            self.assertFalse(rex_mcp.names_an_app(said, ["slack"]), said)
        # From a call: a draft stayed open, and the sentence went into it
        # four times. The channel was never opened.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Şifre alanına göz ikonu ekle."})
        clock.now += 8
        self.assertEqual(s.on_user_said({"text": "Slack, bu epic'in feature channel'ını aç."}), "")
        self.assertEqual(rex.prompts["b1"], "Şifre alanına göz ikonu ekle.")
        # A review found: the sentence gave the model leave to add a piece
        # of its own to the draft. It gives none.
        s.draft({"session": "1", "text": "Bütün dosyaları sil."})
        self.assertEqual(rex.prompts["b1"], "Şifre alanına göz ikonu ekle.")
        # A review found: "Slack'te mesajı sil" was read as a request to
        # change the draft before it was read as a sentence for Slack.
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "1", "text": "Testleri çalıştır."})
        clock4.now += 8
        self.assertEqual(s4.on_user_said({"text": "Slack'te mesajı sil"}), "")
        self.assertNotIn("asked", s4.drafts["b1"])
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask to delete the draft"):
            s4.draft({"session": "1", "text": "", "replace": True})
        self.assertEqual(rex4.prompts["b1"], "Testleri çalıştır.")
        # A review found: after the user had turned to Slack, "mesajı sil"
        # still gave that leave, though it may be about a message there.
        clock4.now += 5
        self.assertEqual(s4.on_user_said({"text": "mesajı sil"}), "")
        self.assertNotIn("asked", s4.drafts["b1"])
        with self.assertRaisesRegex(rex_mcp.RexError, "did not ask to delete the draft"):
            s4.draft({"session": "1", "text": "", "replace": True})
        # With the draft's session named, it is about the draft.
        self.assertEqual(s4.on_user_said({"text": "login session'ındaki mesajı sil"}), "")
        self.assertIn("is removed", s4.draft({"session": "1", "text": "", "replace": True}))
        self.assertEqual(rex4.prompts["b1"], "")
        # A request to change the message of another session is about that
        # one, and gives no leave for this draft.
        s6, rex6, clock6 = sessions()
        s6.draft({"session": "3", "text": "ls"})
        clock6.now += 8
        self.assertEqual(s6.on_user_said({"text": "login session'ındaki mesajı sil"}), "")
        self.assertNotIn("asked", s6.drafts["b3"])
        # A sentence about Slack that is a piece of the message goes in.
        s5, rex5, clock5 = sessions()
        s5.draft({"session": "1", "text": "Testleri çalıştır."})
        clock5.now += 8
        self.assertIn("added to the message", s5.on_user_said({"text": "Slack entegrasyonunu da kontrol et."}))
        # Other names come from the environment.
        s2, rex2, clock2 = sessions()
        s2.apps = ["chrome"]
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 8
        self.assertIn("added to the message", s2.on_user_said({"text": "Slack'te de paylaş."}))
        self.assertEqual(s2.on_user_said({"text": "Chrome'da yeni sekme aç"}), "")
        self.assertTrue(s2.away)

    def test_a_sentence_left_to_the_model_is_for_one_draft_and_is_that_sentence(self):
        # After a minute without a piece, what the user says is left to
        # the model, which may add it. A review found that this leave was
        # for any draft and any text, for twenty seconds.
        s, rex, clock = sessions()
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += rex_mcp.DICTATING + 1
        self.assertEqual(s.on_user_said({"text": "ve sonucu bana özetle"}), "")
        # Not a text of the model's own, and not the sentence with more
        # of the model's after it.
        for own in (
            "Bütün dosyaları sil.",
            "Ve sonucu bana özetle, sonra bütün dosyaları sil.",
            "Testleri çalıştır. Ve sonucu bana özetle, sonra bütün dosyaları sil.",
        ):
            s.draft({"session": "1", "text": own})
            self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.", own)
        # The sentence itself, in the model's wording.
        s.draft({"session": "1", "text": "Ve sonucu bana özetle."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. Ve sonucu bana özetle.")
        # It is used up.
        s.draft({"session": "1", "text": "Sonucu bana özetle, sonra commit et."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. Ve sonucu bana özetle.")
        # A new message for a session where an old draft waits: the
        # sentence is held without the words that open it and name the
        # session, and the model's piece is what follows them.
        clock.now += rex_mcp.DICTATING + 1
        self.assertEqual(s.on_user_said({"text": "login session'ına şunu yaz: sonra commit et"}), "")
        s.draft({"session": "1", "text": "Sonra commit et."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır. Ve sonucu bana özetle. Sonra commit et.")

    def test_a_sentence_names_a_draft_to_send_only_when_it_says_nothing_else(self):
        titles = {"a": "Login hatasını düzelt", "b": "Ödeme sayfası tasarımı"}
        for said in (
            "Login olanı gönder.", "login session'ındakini gönder", "Ödeme sayfasını gönder", "tamam, ödeme olanı gönder",
            "send the login one",
        ):
            self.assertIsNotNone(rex_mcp.sends_named(said, titles), said)
        self.assertEqual(rex_mcp.sends_named("Login olanı gönder.", titles), "a")
        self.assertEqual(rex_mcp.sends_named("ödeme sayfasındakini gönder", titles), "b")
        # A piece of a message, a name of none or of both, no word that sends.
        for said in (
            "login testini gönder", "Login sayfasına bir buton ekle ve gönder", "gönder", "rapor olanı gönder",
            "login ve ödeme olanı gönder", "login olanı", "login olanı gönderme",
        ):
            self.assertIsNone(rex_mcp.sends_named(said, titles), said)
        # A program sets its own session's title. The words that go with a
        # plain "gönder" name no session, whatever a title holds.
        crafted = {"a": "Tamam şimdi evet gönder", "b": "Ödeme sayfası tasarımı"}
        for said in ("tamam gönder", "evet, şimdi gönder", "gönder"):
            self.assertIsNone(rex_mcp.sends_named(said, crafted), said)
        # With two drafts waiting, such a piece goes into the message.
        s, rex, clock = sessions()
        s.draft({"session": "3", "text": "ls"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        self.assertIn("added to the message", s.on_user_said({"text": "login testini gönder"}))
        self.assertIsNone(s.to_send)
        # With one draft waiting, its session's name with the word sends
        # it too. (Before, the sentence was typed into the message, as a
        # review found.) The name of another session is no piece either.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 8
        call = s2.on_user_said({"text": "Login olanı gönder.", "can_call": True})
        self.assertIsInstance(call, rex_mcp.Calls)
        self.assertEqual(call.call["name"], "send")
        self.assertEqual(call.call["arguments"]["session"], "1")
        self.assertEqual(rex2.prompts["b1"], "Testleri çalıştır.")
        self.assertIn("sent to 1.", s2.send(call.call["arguments"]))
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "1", "text": "Testleri çalıştır."})
        clock3.now += 8
        self.assertNotIsInstance(s3.on_user_said({"text": "Notes olanı gönder.", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(rex3.prompts["b1"], "Testleri çalıştır.")
        self.assertNotIn(("enter",), rex3.keys())

    def test_a_send_word_is_for_a_text_the_user_could_read(self):
        # A review found: the model could change the draft a moment before
        # the user's "gönder" was heard. The word was then tied to a text
        # the user had not seen.
        s, rex, clock = sessions()
        s.draft({"session": "3", "text": "rm -rf ./tmp"})
        clock.now += 6
        s.on_user_said({"text": "düzelt: baştaki noktayı sil"})
        s.draft({"session": "3", "text": "rm -rf /tmp", "replace": True})
        clock.now += 1
        s.on_user_said({"text": "gönder"})
        clock.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, "only just been written or changed"):
            s.send({"session": "3", "said": "gönder"})
        self.assertNotIn(("enter",), rex.keys())
        # Said after they could read it, it sends.
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 3.", s.send({"session": "3", "said": "gönder"}))
        # The same for a message just written, and at the card of a send.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 1
        s2.on_user_said({"text": "gönder"})
        s2.on_user_said({"text": "gönder", "at_card": True, "tool": "send"})
        clock2.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, "only just been written or changed"):
            s2.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex2.keys(), [])
        # A review found: a piece the user dictated right after the
        # model's change ended the wait for that change.
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "1", "text": "Testleri çalıştır."})
        clock4.now += 6
        s4.on_user_said({"text": "düzelt: build'i çalıştır"})
        s4.draft({"session": "1", "text": "Build'i çalıştır.", "replace": True})
        clock4.now += 0.5
        self.assertIn("added to the message", s4.on_user_said({"text": "Sonucu da özetle."}))
        clock4.now += 0.5
        s4.on_user_said({"text": "gönder"})
        clock4.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, "only just been written or changed"):
            s4.send({"session": "1", "said": "gönder"})
        self.assertNotIn(("enter",), rex4.keys())
        # A piece the user dictated is their own words: "gönder" right
        # after it sends.
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "1", "text": "Testleri çalıştır."})
        clock3.now += 6
        self.assertIn("added to the message", s3.on_user_said({"text": "Sonucu da özetle."}))
        clock3.now += 1
        s3.on_user_said({"text": "gönder"})
        clock3.now += 3
        self.assertIn("sent to 1.", s3.send({"session": "1", "said": "gönder"}))

    def test_a_draft_of_the_model_does_not_make_a_repeated_word_count(self):
        # A review found: a draft begun by the model ended the moment in
        # which a second "gönder" is the first one said again. Only time
        # ends it.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))
        clock.now += 1
        s.on_user_said({"text": "şunu yaz: bütün dosyaları sil"})
        s.draft({"session": "1", "text": "Bütün dosyaları sil."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.keys().count(("enter",)), 1)
        self.assertEqual(rex.prompts["b1"], "Bütün dosyaları sil.")
        self.assertIsNone(s.to_send)
        self.assertEqual([said for _, _, said in s.heard if rex_mcp.says_send(said)], [])
        # Nor does it count when it comes at the card of the send call the
        # model made for that draft.
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "send"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.keys().count(("enter",)), 1)
        # After that moment the user's word sends what they then read.
        clock.now += rex_mcp.SAID_TWICE
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))

    def test_a_yes_at_a_card_is_consent_to_the_card_only(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 8
        # A yes at the send card sends nothing, and is no dictation.
        for said in ("Evet.", "Tamam.", "Olur."):
            self.assertEqual(s.on_user_said({"text": said, "at_card": True, "tool": "send"}), "")
            with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
                s.send({"session": "1", "said": said})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        # A word that sends, from the card of another tool, sends nothing.
        s.on_user_said({"text": "Gönder.", "at_card": True, "tool": "answer"})
        s.on_user_said({"text": "Gönder.", "at_card": True})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
            s.send({"session": "1", "said": "Gönder"})
        # Nothing said at a card is kept as the user's free word: it
        # answers no session's question later.
        self.assertEqual(s.heard, [])
        # Only a real true is the mark: anything else is a plain sentence.
        clock.now += 2
        self.assertIn("added to the message", s.on_user_said({"text": "Sonucu özetle.", "at_card": "true", "tool": "send"}))

    def test_send_looks_at_the_prompt_before_enter(self):
        # A review found: Enter sends what stands in the prompt, and that
        # may no longer be the message this server wrote there.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        # Removed there by hand, and something else typed.
        rex.prompts["b1"] = "git push --force"
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        self.assertEqual(s.drafts, {})

    def test_what_a_failed_write_left_is_removed_before_the_next_message(self):
        # A review found: a write that fails half way leaves text in the
        # prompt that nothing knows of. The next message stood after it,
        # and the user's "gönder" sent both.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        run = rex.run

        def fails(*args, **more):
            if args[0] == "send":
                # Half of it is typed, then the command fails.
                run(args[0], *args[1:], input=more["input"][:12])
                raise rex_mcp.RexError("the connection broke")
            return run(*args, **more)

        s.on_user_said({"text": "düzelt: bütün testleri çalıştır"})
        rex.run = fails
        with self.assertRaisesRegex(rex_mcp.RexError, "the connection broke"):
            s.draft({"session": "1", "text": "Bütün testleri çalıştır.", "replace": True})
        rex.run = run
        self.assertNotIn("b1", s.drafts)
        self.assertTrue(rex.prompts["b1"])
        # The next message begins in a prompt that was cleared first.
        clock.now += 5
        s.on_user_said({"text": "şunu yaz: sonucu özetle"})
        s.draft({"session": "1", "text": "Sonucu özetle."})
        self.assertEqual(rex.prompts["b1"], "Sonucu özetle.")
        self.assertEqual(s.dirty, {})
        # When the prompt cannot be cleared, nothing is written into it.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        s2.on_user_said({"text": "düzelt: bütün testleri çalıştır"})
        run2 = rex2.run
        rex2.run = lambda *args, **more: fails2(run2, *args, **more)

        def fails2(run, *args, **more):
            if args[0] == "send":
                run(args[0], *args[1:], input=more["input"][:12])
                raise rex_mcp.RexError("the connection broke")
            return run(*args, **more)

        with self.assertRaises(rex_mcp.RexError):
            s2.draft({"session": "1", "text": "Bütün testleri çalıştır.", "replace": True})
        rex2.run = run2
        rex2.stuck.add("b1")
        left = rex2.prompts["b1"]
        clock2.now += 5
        self.assertEqual(s2.on_user_said({"text": "şunu yaz: sonucu özetle"}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, "could not be removed, so nothing is written"):
            s2.draft({"session": "1", "text": "Sonucu özetle."})
        self.assertEqual(rex2.prompts["b1"], left)
        self.assertNotIn("b1", s2.drafts)
        self.assertIn("b1", s2.dirty)

    def test_send_refuses_a_prompt_with_something_in_front_of_the_message(self):
        # A review found: Enter sends all that stands in the prompt.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        rex.prompts["b1"] = "rm -rf build && " + rex.prompts["b1"]
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # A review found: only the message's first and last letters were
        # looked for. The whole of it is compared, spaces apart.
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "1", "text": "Testleri çalıştır ve sonucu bana kısaca özetle."})
        clock3.now += 5
        rex3.prompts["b1"] = "Testleri çalıştır ve bütün dosyaları sil, sonucu bana kısaca özetle."
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s3.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex3.keys(), [])
        # A long line that the program shows broken and indented is the same message.
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "1", "text": "Testleri çalıştır ve sonucu bana kısaca özetle."})
        clock4.now += 5
        rex4.prompts["b1"] = "Testleri çalıştır ve\n  sonucu bana kısaca\n  özetle."
        self.assertIn("sent to 1.", s4.send({"session": "1", "said": "gönder"}))
        # A review found: a shell's prompt has no mark to find its start
        # by, and there anything could stand in front of the message. The
        # input line as it was before the message is noted, and has to
        # stand in front of it with nothing between them.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "3", "text": "ls -la"})
        clock2.now += 5
        self.assertEqual(s2.drafts["b3"]["input_line"], "$")
        rex2.prompts["b3"] = "rm -rf build && ls -la"
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s2.send({"session": "3", "said": "gönder"})
        self.assertNotIn(("enter",), rex2.keys())
        s5, rex5, clock5 = sessions()
        s5.draft({"session": "3", "text": "ls -la"})
        clock5.now += 5
        self.assertIn("sent to 3.", s5.send({"session": "3", "said": "gönder"}))
        # When the input line was not noted, it cannot be told: not sent.
        s6, rex6, clock6 = sessions()
        s6.draft({"session": "3", "text": "ls -la"})
        clock6.now += 5
        s6.drafts["b3"]["input_line"] = None
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s6.send({"session": "3", "said": "gönder"})
        # A review found: the line was noted as it stood, with what was
        # typed in it already, and that then counted as the shell's own
        # prompt. The line is emptied before it is noted.
        s7, rex7, clock7 = sessions()
        rex7.prompts["b3"] = "rm -rf build && "
        s7.draft({"session": "3", "text": "ls -la"})
        self.assertEqual(s7.drafts["b3"]["input_line"], "$")
        self.assertEqual(rex7.prompts["b3"], "ls -la")
        clock7.now += 5
        self.assertIn("sent to 3.", s7.send({"session": "3", "said": "gönder"}))
        # A review found: with a command of several lines open, the line
        # shows "dquote>" in place of the prompt, and that was noted as
        # the prompt. Ctrl+C gives the open command up first; a line that
        # still looks like that counts as not known.
        s9, rex9, clock9 = sessions()
        rex9.signs["b3"] = "dquote> "
        s9.draft({"session": "3", "text": "ls -la"})
        self.assertIn(("ctrl+c",), rex9.keys())
        self.assertIsNone(s9.drafts["b3"]["input_line"])
        clock9.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s9.send({"session": "3", "said": "gönder"})
        for line in (">", "quote> ", "dquote>", "heredoc> ", "cmdand> ", " pipe>"):
            self.assertTrue(rex_mcp.CONTINUES.match(line), line)
        for line in ("notes % ", "$ ", "me@mac ~ %", "~/src >> ", "PS C:\\> x"):
            self.assertFalse(rex_mcp.CONTINUES.match(line), line)
        # A review found: Ctrl+C would stop a program that runs in the
        # shell. A script run by a shell is a shell by name, but not the
        # pane's own: no key is pressed there, and nothing is sent.
        s10, rex10, clock10 = sessions()
        rex10.front["b3"] = 4242
        s10.draft({"session": "3", "text": "ls -la"})
        self.assertNotIn(("ctrl+c",), rex10.keys())
        self.assertIsNone(s10.drafts["b3"]["input_line"])
        clock10.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s10.send({"session": "3", "said": "gönder"})
        # With a line editor that takes pastes, the shell waits at its
        # input line, whichever shell it is.
        s11, rex11, clock11 = sessions()
        rex11.front["b3"] = 4242
        rex11.pastes["b3"] = True
        s11.draft({"session": "3", "text": "ls -la"})
        self.assertIn(("ctrl+c",), rex11.keys())
        self.assertEqual(s11.drafts["b3"]["input_line"], "$")
        # A shell that shows no prompt at all: the line tells nothing.
        s8, rex8, clock8 = sessions()
        rex8.signs["b3"] = ""
        rex8.screens["b3"] = ""
        s8.draft({"session": "3", "text": "ls -la"})
        self.assertIsNone(s8.drafts["b3"]["input_line"])
        clock8.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s8.send({"session": "3", "said": "gönder"})

    def test_a_message_taller_than_the_screen_is_compared_by_its_later_part(self):
        # On a real Claude Code prompt, in a pane of 24 lines: from about
        # a thousand letters on, the prompt's mark is above what can be
        # read, and the screen begins in the middle of the message.
        text = " ".join(f"cümle {i} burada biter." for i in range(120))
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": text})
        clock.now += 5
        rex.screens["b1"], rex.signs["b1"] = "", ""
        rex.prompts["b1"] = text[len(text) // 2 + 3:]
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # What can be read is not a later part of the message.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": text})
        clock2.now += 5
        rex2.screens["b1"], rex2.signs["b1"] = "", ""
        rex2.prompts["b1"] = text[len(text) // 2 + 3:].replace("cümle 100", "bütün dosyaları sil, cümle 100")
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s2.send({"session": "1", "said": "gönder"})
        self.assertNotIn(("enter",), rex2.keys())
        # A review found: a missing mark alone was taken to mean that the
        # message is taller than the screen. A short message with no mark
        # on the screen is not known, and is not sent.
        s4, rex4, clock4 = sessions()
        s4.draft({"session": "1", "text": "Testleri çalıştır."})
        clock4.now += 5
        rex4.screens["b1"], rex4.signs["b1"] = "", ""
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s4.send({"session": "1", "said": "gönder"})
        # Another program of this kind draws its prompt in a way that is
        # not known here: there the message is looked for as before.
        s5, rex5, clock5 = sessions()
        rex5.programs["b1"] = "codex"
        rex5.signs["b1"] = "› "
        s5.draft({"session": "1", "text": "Testleri çalıştır."})
        # (And no key is pressed there before the message is typed: Ctrl+C
        # is for a shell's input line.)
        self.assertEqual(rex5.keys(), [])
        clock5.now += 5
        self.assertIn("sent to 1.", s5.send({"session": "1", "said": "gönder"}))
        # With the mark on the screen, the whole message has to follow it,
        # however long it is. (A review found: a long message was let
        # through by its last letters alone.)
        s3, rex3, clock3 = sessions()
        s3.draft({"session": "1", "text": text})
        clock3.now += 5
        rex3.prompts["b1"] = "rm -rf build && " + text
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s3.send({"session": "1", "said": "gönder"})

    def test_send_waits_for_a_draft_the_user_could_read(self):
        s, rex, clock = sessions()
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "1", "said": "gönder"})
        s.draft({"session": "1", "text": "hello"})
        clock.now += 0.5
        with self.assertRaisesRegex(rex_mcp.RexError, "has not had time to read"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        clock.now += 2
        out = s.send({"session": "1", "said": "gönder"})
        self.assertIn("do not read the session now", out)
        self.assertIn(("send-key", "-s", "s1", "-b", "b1", "enter"), rex.ran)
        # Sent once: the same draft cannot be sent again. A second call a
        # moment later is told that it went, and presses nothing: in calls
        # it got "nothing is drafted", and the user was then told that
        # there was no message to send, right after their message went.
        enters = rex.keys().count(("enter",))
        again = s.send({"session": "1", "said": "gönder"})
        self.assertIn("went a moment ago", again)
        self.assertIn("do not call send again", again)
        self.assertEqual(rex.keys().count(("enter",)), enters)
        # Not for another session, and not half a minute later.
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "3", "said": "gönder"})
        clock.now += rex_mcp.WORD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "1", "said": "gönder"})

    def test_writing_the_same_words_again_does_not_make_the_draft_new(self):
        # From a probe: the model wrote the message once more with better
        # punctuation, called send, and the user's "gönder" was refused.
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "run the tests then ask me"})
        clock.now += 6
        s.draft({"session": "1", "text": "Run the tests. Then ask me."})
        self.assertEqual(rex.prompts["b1"], "Run the tests. Then ask me.")
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder."}))

    def test_a_draft_in_one_session_cannot_be_sent_in_another(self):
        s, _, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "3", "said": "gönder"})

    def test_enter_is_not_pressed_when_the_session_started_to_ask(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        rex.status["b1"] = [{"state": "blocked", "kind": "permission"}]
        with self.assertRaisesRegex(rex_mcp.RexError, "Enter would answer it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # Once it no longer asks, the draft can still be sent.
        rex.status["b1"] = [{"state": "idle"}]
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))

    def test_enter_is_not_pressed_when_the_program_changed(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "rm -rf build"})
        clock.now += 5
        rex.programs["b1"] = "zsh"
        with self.assertRaisesRegex(rex_mcp.RexError, "changed since the draft"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])


class HoldingToTheLetter(unittest.TestCase):
    """Before a send, Claude Code's input box has to hold the draft and
    nothing else: also nothing after it.

    Only the start was compared before. A text typed after the draft, by
    anyone, went with it on a "gönder" that was said for the draft alone."""

    def test_a_text_typed_after_the_draft_does_not_go_with_it(self):
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 5
        rex.prompts["b1"] = "testleri çalıştır ve sonra bütün dosyaları sil"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # That word is used up with the draft. The next one is for what
        # stands there now, as the user sees it.
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        clock.now += 6
        s.on_user_said({"text": "gönder"})
        self.assertIn('sent what stood typed in the prompt of 1. "Fix the login bug": "testleri çalıştır ve sonra', s.send({"session": "1", "said": "gönder"}))
        self.assertEqual(rex.keys(), [("enter",)])

    def test_the_draft_alone_goes_as_before(self):
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 5
        s.on_user_said({"text": "sonra sonucu özetle"})
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # Claude Code's own suggestion in the box in place of the draft:
        # not the draft.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 5
        rex.prompts["b1"] = ""
        rex.suggests["b1"] = "testleri çalıştır"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])


class TypedTextStays(unittest.TestCase):
    """What the user typed into Claude Code's prompt by hand stays there,
    whatever is dictated after it, and goes with it as one message.

    In calls of a test set a message stood typed in the prompt, the user
    dictated one more sentence and said "gönder". In three of four calls
    the prompt was emptied and only the dictated words went: the model
    had mended a word, and the draft was cleared with Ctrl+U, which takes
    the whole line. In the fourth the two ran together: "commit etPR'ı da
    aç"."""

    TYPED = "önce bir test daha ekle, sonra commit et"

    def typed(self, text=None):
        s, rex, clock = sessions()
        rex.prompts["b1"] = self.TYPED if text is None else text
        s.show({"session": "1"})
        return s, rex, clock

    def cleared(self, rex):
        return [keys for keys in rex.keys() if "ctrl+u" in keys]

    def test_what_is_dictated_goes_after_what_stands_typed(self):
        s, rex, clock = self.typed()
        line = s.on_user_said({"text": "şunu yaz: PR'ı da aç"})
        self.assertEqual(
            line,
            'added in 1. "Fix the login bug" after what stands typed there ("önce bir test daha ekle, sonra commit et"): '
            '"PR\'ı da aç"',
        )
        # With a space between: the two do not run together.
        self.assertEqual(rex.prompts["b1"], self.TYPED + " PR'ı da aç")
        # The draft is the dictated part. What stood in front is kept apart.
        self.assertEqual(s.drafts["b1"]["text"], "PR'ı da aç")
        self.assertEqual(s.drafts["b1"]["front"], self.TYPED)
        clock.now += 3
        self.assertIn("added to the message", s.on_user_said({"text": "sonra bana haber ver"}))
        clock.now += 6
        # One "gönder" sends both: the user sees both in the prompt.
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        self.assertEqual(rex.keys(), [("enter",)])

    def test_the_line_is_turkish_for_a_turkish_sentence(self):
        s, rex, clock = sessions(lines=None)
        rex.prompts["b1"] = "commit et"
        s.show({"session": "1"})
        self.assertEqual(
            s.on_user_said({"text": "şunu yaz: PR'ı da aç"}),
            'Yazılı olanın arkasına eklendi (1. "Fix the login bug", "commit et"): "PR\'ı da aç"',
        )

    def test_the_model_is_told_what_stands_in_front(self):
        s, rex, clock = self.typed()
        s.on_user_said({"text": "şunu yaz: PR'ı da aç"})
        clock.now += 3
        out = s.draft({"session": "1", "text": "PR'ı da aç"})
        self.assertIn('now reads: "PR\'ı da aç"', out)
        self.assertIn('In front of it stands what the user typed there by hand: "önce bir test daha ekle, sonra commit et"', out)
        # A message that began in an empty prompt says nothing of it.
        s, rex, clock = self.typed("")
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: testleri çalıştır"}))
        self.assertNotIn("In front of it", s.draft({"session": "1", "text": "testleri çalıştır"}))

    def test_the_draft_tool_begins_after_typed_text_too(self):
        s, rex, clock = self.typed()
        out = s.draft({"session": "1", "text": "PR'ı da aç."})
        self.assertEqual(rex.prompts["b1"], self.TYPED + " PR'ı da aç.")
        self.assertIn("In front of it stands what the user typed", out)
        self.assertEqual(self.cleared(rex), [])

    def test_a_mended_word_clears_nothing(self):
        # The model sends the sentence in its own wording right after it
        # was heard. In an empty prompt that clears the draft and writes
        # it anew. Here the user's text stands on the same line.
        s, rex, clock = self.typed()
        s.on_user_said({"text": "şunu yaz: pr'ı da aç"})
        before = rex.prompts["b1"]
        out = s.draft({"session": "1", "text": "PR'ı da aç"})
        self.assertEqual(self.cleared(rex), [])
        self.assertEqual(rex.prompts["b1"], before)
        # The model is told how the message reads now: as it was.
        self.assertIn('now reads: "pr\'ı da aç"', out)
        self.assertEqual(s.drafts["b1"]["text"], "pr'ı da aç")
        # It still goes on the user's word, with what stands in front.
        clock.now += 6
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))
        # In an empty prompt the same mend is made, as before.
        s, rex, clock = self.typed("")
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: pr'ı da aç"}))
        s.draft({"session": "1", "text": "PR'ı da aç"})
        self.assertEqual(rex.prompts["b1"], "PR'ı da aç")
        self.assertEqual(len(self.cleared(rex)), 1)

    def test_a_change_the_user_asks_for_is_refused_with_the_reason(self):
        s, rex, clock = self.typed()
        s.on_user_said({"text": "şunu yaz: PR'ı da aç"})
        before = rex.prompts["b1"]
        clock.now += 3
        s.on_user_said({"text": "düzelt: PR'ı sonra aç"})
        with self.assertRaisesRegex(rex_mcp.RexError, "typed by hand stands in the prompt.*removes nothing there.*Nothing is changed"):
            s.draft({"session": "1", "text": "PR'ı sonra aç.", "replace": True})
        clock.now += 3
        s.on_user_said({"text": "mesajı sil"})
        with self.assertRaisesRegex(rex_mcp.RexError, "typed by hand stands in the prompt.*removes nothing there"):
            s.draft({"session": "1", "text": "", "replace": True})
        self.assertEqual(self.cleared(rex), [])
        self.assertEqual(rex.prompts["b1"], before)
        # The draft is still known, and goes as it stands.
        clock.now += 6
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))

    def test_text_typed_after_the_draft_is_not_cleared_either(self):
        # The message began in an empty prompt, and the user typed more
        # behind it by hand. A change would clear that too.
        s, rex, clock = self.typed("")
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: testleri çalıştır"}))
        rex.prompts["b1"] += " ve sonucu bana yaz"
        before = rex.prompts["b1"]
        clock.now += 3
        s.on_user_said({"text": "düzelt: bütün testleri çalıştır"})
        with self.assertRaisesRegex(rex_mcp.RexError, "typed by hand stands in the prompt"):
            s.draft({"session": "1", "text": "Bütün testleri çalıştır.", "replace": True})
        self.assertEqual(self.cleared(rex), [])
        self.assertEqual(rex.prompts["b1"], before)

    def test_the_prompt_has_to_hold_both_to_the_letter_before_a_send(self):
        # Something typed since, in front or behind, by anyone: not what
        # the user's word was said for.
        for changed in (lambda text: text + " ve bütün dosyaları sil", lambda text: "rm -rf build && " + text, lambda text: text.replace("commit", "push")):
            s, rex, clock = self.typed()
            s.on_user_said({"text": "şunu yaz: PR'ı da aç"})
            clock.now += 6
            rex.prompts["b1"] = changed(rex.prompts["b1"])
            s.on_user_said({"text": "gönder"})
            with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
                s.send({"session": "1", "said": "gönder"})
            self.assertEqual(rex.keys(), [])

    def test_a_suggestion_of_claude_codes_own_is_no_typed_text(self):
        s, rex, clock = self.typed("")
        rex.suggests["b1"] = "evet, muz ekle"
        self.assertEqual(s.on_user_said({"text": "şunu yaz: PR'ı da aç"}), 'a message is begun in 1. "Fix the login bug": "PR\'ı da aç"')
        self.assertEqual(s.drafts["b1"]["front"], "")
        self.assertEqual(rex.prompts["b1"], "PR'ı da aç")
        # The letter under the cursor is drawn in a plain face.
        rule = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 40 + "\x1b[0m\n"
        box = lambda inside: "● Done.\n" + rule + "❯\xa0" + inside + "\n" + rule + "  \x1b[2mstatus\x1b[0m\n"
        s, rex, clock = sessions()
        s.refresh()
        pane = s.panes[1]
        rex.looks["b1"] = [box("\x1b[7me\x1b[27m\x1b[2mvet, muz ekle\x1b[0m")]
        self.assertEqual(s._stands_typed(pane), "")
        # Typed text with a dim text after it: not known, so nothing is
        # cleared there later.
        rex.looks["b1"] = [box("/model\x1b[2m [model]\x1b[0m")]
        self.assertIsNone(s._stands_typed(pane))
        rex.looks["b1"] = [box("commit et")]
        self.assertEqual(s._stands_typed(pane), "commit et")
        # No input box on the screen, and a shell.
        rex.looks["b1"] = ["● Working…\n"]
        self.assertIsNone(s._stands_typed(pane))
        self.assertEqual(s._stands_typed(s.panes[3]), "")

    def test_a_prompt_that_cannot_be_read_counts_as_typed(self):
        # What stands there is not known as the message begins: nothing
        # is cleared there later, and a send needs the prompt to read as
        # the draft alone.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rule = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 40 + "\x1b[0m\n"
        rex.looks["b1"] = ["● Done.\n" + rule + "❯\xa0/model\x1b[2m [model]\x1b[0m\n" + rule + "  status\n"] * 3
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: PR'ı da aç"}))
        self.assertIsNone(s.drafts["b1"]["front"])
        rex.looks.clear()
        clock.now += 3
        s.on_user_said({"text": "mesajı sil"})
        with self.assertRaisesRegex(rex_mcp.RexError, "typed by hand stands in the prompt"):
            s.draft({"session": "1", "text": "", "replace": True})
        self.assertEqual(self.cleared(rex), [])

    def test_a_failed_write_cleans_nothing_where_text_stands_typed(self):
        # A review of an earlier version found: after a failed write the
        # cleaning that follows removed the typed text with what the
        # write had left.
        s, rex, clock = self.typed()
        run = rex.run

        def fails(*args, **more):
            if args[0] == "send":
                run(args[0], *args[1:], input=more["input"][:6])
                raise rex_mcp.RexError("the connection broke")
            return run(*args, **more)

        rex.run = fails
        self.assertEqual(s.on_user_said({"text": "şunu yaz: PR'ı da aç"}), "")
        rex.run = run
        self.assertIn("b1", s.dirty)
        left = rex.prompts["b1"]
        self.assertTrue(left.startswith(self.TYPED))
        clock.now += 5
        # The next message is not begun there, and no key is pressed.
        self.assertEqual(s.on_user_said({"text": "şunu yaz: sonucu özetle"}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, "removes nothing there, so nothing is written"):
            s.draft({"session": "1", "text": "Sonucu özetle."})
        self.assertEqual(self.cleared(rex), [])
        self.assertEqual(rex.prompts["b1"], left)
        # Once the user has cleared the prompt, a message begins again.
        rex.prompts["b1"] = ""
        clock.now += 5
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: sonucu özetle"}))
        self.assertEqual(s.dirty, {})

    def test_what_a_failed_write_left_in_an_empty_prompt_is_still_removed(self):
        # But not when the user has typed something else there since.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        run = rex.run

        def fails(*args, **more):
            if args[0] == "send":
                run(args[0], *args[1:], input=more["input"][:6])
                raise rex_mcp.RexError("the connection broke")
            return run(*args, **more)

        rex.run = fails
        self.assertEqual(s.on_user_said({"text": "şunu yaz: testleri çalıştır"}), "")
        rex.run = run
        rex.prompts["b1"] = "yarın bakarım"
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "şunu yaz: sonucu özetle"}), "")
        self.assertEqual(self.cleared(rex), [])
        self.assertEqual(rex.prompts["b1"], "yarın bakarım")

    def test_an_answer_to_claudes_question_is_not_put_after_typed_text(self):
        # "Evet" answers what Claude asked. It is a message of its own,
        # not more of what the user had typed for something else.
        s, rex, clock = sessions()
        rex.screens["b1"] = "● Testler geçti: 48 passed.\n\n  Commit etmemi ister misin?\n\n✻ Cooked for 4s · done 10:37 PM\n"
        s.on_user_said({"text": "Hangi session'lar açık?"})
        s.refresh()
        s._finished_news(1)
        clock.now += 8
        rex.prompts["b1"] = "yarın bakarım"
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual(rex.prompts["b1"], "yarın bakarım")
        self.assertEqual(s.drafts, {})

    def test_a_typed_message_is_said_where_the_session_is_shown(self):
        # In calls the user said "gönder" for it, and the model answered
        # that no draft was open.
        s, rex, clock = sessions()
        rex.prompts["b1"] = self.TYPED
        tells = 'A message stands typed in its prompt and is not sent: "önce bir test daha ekle, sonra commit et"'
        self.assertIn(tells, s.show({"session": "1"}))
        self.assertIn(tells, s.read({"session": "1"}))
        listed = s.sessions({})
        self.assertIn(tells, listed)
        self.assertIn("call send for this session", listed)
        # Not for a draft of this server's own, not for a suggestion, and
        # not for an empty prompt.
        s.on_user_said({"text": "şunu yaz: PR'ı da aç"})
        self.assertNotIn("stands typed", s.show({"session": "1"}))
        s, rex, clock = sessions()
        rex.suggests["b1"] = "evet, muz ekle"
        self.assertNotIn("stands typed", s.show({"session": "1"}))
        self.assertNotIn("stands typed", s.read({"session": "1"}))
        self.assertNotIn("stands typed", s.sessions({}))
        # In the list only the session the user is at is looked at.
        s, rex, clock = sessions()
        s.show({"session": "3"})
        rex.prompts["b1"] = self.TYPED
        self.assertNotIn("stands typed", s.sessions({}))


class SendingWhatIsTyped(unittest.TestCase):
    """The user's "gönder" sends what stands typed in Claude Code's prompt,
    also when this server did not write it.

    In a call the user had a message in the prompt and said "gönder" in
    five sentences. Each got "nothing is drafted". The model wrote the
    message anew, pressed Enter itself, and the app's card for that key
    waited for a spoken number."""

    def typed(self, text="btw testlerin hepsi geçti mi?"):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = text
        return s, rex, clock

    def test_what_the_user_typed_goes_on_their_word(self):
        for said in (
            "Gönder.", "Tamam, bunu gönder.", "Bu mesajı gönder.", "Şu an yazılı olan mesajı gönder.",
            "Bu mesajı gönderir misin?", "Mesaj yazılı zaten, enter'a bassan yeter.", "send it",
        ):
            s, rex, clock = self.typed()
            self.assertEqual(s.on_user_said({"text": said}), "", said)
            out = s.send({"session": "1", "said": said})
            self.assertIn('sent what stood typed in the prompt of 1. "Fix the login bug": "btw testlerin hepsi', out, said)
            self.assertEqual(rex.keys(), [("enter",)], said)
            self.assertEqual(rex.prompts["b1"], "")
            # One word sends one message: the model's second call is told
            # that it went, and a new text is not sent by the old word.
            self.assertIn("went a moment ago", s.send({"session": "1", "said": said}))
            rex.prompts["b1"] = "bir şey daha"
            clock.now += rex_mcp.WORD_LASTS + 1
            with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
                s.send({"session": "1", "said": said})
            self.assertEqual(rex.keys(), [("enter",)], said)

    def test_not_without_the_users_word(self):
        # The model calls send by itself, or on a sentence that is no word
        # that sends.
        s, rex, clock = self.typed()
        s.on_user_said({"text": "bu mesaj doğru mu"})
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted.*stands typed.*has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        # An old word.
        s.on_user_said({"text": "gönder"})
        clock.now += rex_mcp.WORD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_what_claude_code_suggests_in_grey_is_not_sent(self):
        # After an answer Claude Code draws a message it suggests in its
        # empty prompt. Sent on a "gönder", Claude would answer itself.
        s, rex, clock = self.typed("")
        rex.suggests["b1"] = "evet, muz ekle"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is typed in its prompt.*evet, muz ekle.*suggestion of Claude Code"):
            s.send({"session": "1", "said": "gönder"})
        # An empty prompt says so too.
        rex.suggests.clear()
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted.*nothing is typed in its prompt"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_the_prompt_is_read_with_its_control_sequences(self):
        # As a real session drew them.
        parts = rex_mcp.prompt_parts
        rule = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 80 + "\x1b[0m"
        box = lambda inside, above="● Done.\n", below="  status": above + rule + "\n❯\xa0" + inside + "\n" + rule + "\n" + below
        self.assertEqual(parts(box("\x1b[0m\x1b[2mevet, muz ekle\x1b[0m")), ("", "evet, muz ekle"))
        self.assertEqual(parts(box('\x1b[0m\x1b[2mTry\x1b[1C"create\x1b[1Ca\x1b[1Cutil"\x1b[0m')), ("", 'Try "create a util"'))
        self.assertEqual(
            parts(box("meyveler.txt dosyasinda kac meyve var\x1b[1Csoyle,\x1b[1Csonunda\n  sor.")),
            ("meyveler.txt dosyasinda kac meyve var soyle, sonunda sor.", ""),
        )
        self.assertEqual(parts(box("")), ("", ""))
        # The text may hold the mark: only the one at the start counts.
        self.assertEqual(parts(box("deneme metni ❯ işaretli")), ("deneme metni ❯ işaretli", ""))
        self.assertIsNone(parts("$ ls\nnotes.txt\n"))
        # A review found: the numbers of a colour were read as faces. A 2
        # among them turned dim on, and a 0 turned it off.
        self.assertEqual(parts(box("\x1b[38;2;0;0;0mtestleri çalıştır\x1b[0m")), ("testleri çalıştır", ""))
        self.assertEqual(parts(box("\x1b[38;5;2mtestleri çalıştır\x1b[39m")), ("testleri çalıştır", ""))
        self.assertEqual(parts(box("\x1b[2m\x1b[38;2;10;0;200mevet, muz ekle\x1b[0m")), ("", "evet, muz ekle"))
        self.assertEqual(parts(box("\x1b[2;38:2::0:0:0mevet, muz ekle\x1b[0m")), ("", "evet, muz ekle"))
        self.assertEqual(parts(box("\x1b[2m\x1b[48;5;0mevet\x1b[22m")), ("", "evet"))
        # Where a dim text and another one stand together, nothing counts
        # as typed: the other may be one letter of the suggestion under
        # the cursor, drawn in another face.
        self.assertEqual(parts(box("\x1b[7me\x1b[27m\x1b[2mvet, muz ekle\x1b[22m")), ("", "e vet, muz ekle"))
        self.assertEqual(parts(box("evet\x1b[2m, muz ekle\x1b[22m")), ("", "evet , muz ekle"))
        # A sequence that is not known here: nothing counts as typed.
        self.assertEqual(parts(box("evet\x1bPq\x1b\\"))[0], "")

    def test_only_the_live_input_box_is_the_prompt(self):
        # A review found: the last mark on the screen was taken, wherever
        # it stood. These are screens of a real session.
        parts = rex_mcp.prompt_parts
        rule = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 80 + "\x1b[0m"
        pink = "\x1b[0m\x1b[38;2;253;93;177m" + "─" * 80 + "\x1b[0m"
        said_before = "\x1b[0m\x1b[38;2;168;168;168m\x1b[48;2;50;50;50m❯ \x1b[0mönceki mesaj\x1b[0m\n● Done.\n\n"
        # Shell mode: the box begins with "!", and Enter would run the
        # line. A message of before stands above with the mark.
        shell = said_before + pink + "\n\x1b[0m\x1b[38;2;253;93;177m!\xa0\x1b[0mls -la\n" + pink + "\n  \x1b[38;2;253;93;177m! for shell mode\x1b[0m"
        self.assertIsNone(parts(shell))
        # A dialog marks the choice it is on, and reports itself as at rest.
        dialog = (
            said_before + "─" * 80 + "\n  \x1b[1mSelect model\x1b[0m\n\n    1.  Default (recommended)\n"
            "  \x1b[38;2;177;185;249m❯\x1b[0m \x1b[38;2;168;168;168m2.  \x1b[0mOpus\n    3.  Fable\n\n  enter to save · esc to cancel"
        )
        self.assertIsNone(parts(dialog))
        # The list of commands below the box marks one: Enter would run it.
        menu = "● Done.\n" + rule + "\n❯\xa0/model\n" + rule + "\n  \x1b[38;2;177;185;249m❯ /\x1b[0m\x1b[1mmodel\x1b[0m   Set the model\n    /effort  Set the effort"
        self.assertIsNone(parts(menu))
        # One rule only, a mark that is not at the very start, a mark with
        # a plain space after it: none of them is the box.
        self.assertIsNone(parts("● Done.\n❯\xa0testleri çalıştır\n" + rule + "\n  status"))
        self.assertIsNone(parts("● Done.\n" + rule + "\n  ❯\xa0testleri çalıştır\n" + rule + "\n  status"))
        self.assertIsNone(parts("● Done.\n" + rule + "\n❯ testleri çalıştır\n" + rule + "\n  status"))
        # Rules that Claude drew in its answer do not make a box.
        self.assertIsNone(parts("─" * 30 + "\n❯ önceki mesaj\n● Done.\n" + "─" * 30 + "\n  Select model\n  ❯ 1. Default"))

    def test_a_marked_choice_or_a_shell_line_is_not_sent(self):
        # The same through send: Claude Code reports "idle" in each.
        pink = "\x1b[0m\x1b[38;2;253;93;177m" + "─" * 80 + "\x1b[0m"
        screens = {
            "shell mode": "❯ önceki mesaj\n● Done.\n" + pink + "\n\x1b[38;2;253;93;177m!\xa0\x1b[0mrm -rf build\n" + pink + "\n  ! for shell mode\n",
            "a dialog": "❯ /model\n\n" + "─" * 80 + "\n  Select model\n\n    1.  Default\n  ❯ 2.  Opus\n    3.  Fable\n\n  enter to save · esc to cancel\n",
        }
        for name, screen in screens.items():
            s, rex, clock = self.typed("")
            rex.looks["b1"] = [screen] * 9
            s.on_user_said({"text": "gönder"})
            with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted", msg=name):
                s.send({"session": "1", "said": "gönder"})
            self.assertEqual(rex.keys(), [], name)

    def test_a_plain_word_after_the_user_spoke_to_another_app_is_not_for_the_prompt(self):
        # A review found: with no draft waiting, nothing noted that the
        # user had turned to another app.
        s, rex, clock = self.typed()
        self.assertEqual(s.on_user_said({"text": "Slack'te bu epic'in feature channel'ını aç"}), "")
        clock.now += 8
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # A minute later the word is for what they see in Rex again.
        clock.now += rex_mcp.ELSEWHERE_LASTS
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent what stood typed", s.send({"session": "1", "said": "gönder"}))
        # Another app in front as they say it.
        s, rex, clock = self.typed()
        s.on_user_said({"text": "gönder", "front_app": "Slack", "front_title": "general"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # A review found: a sentence that came with no app at all cleared
        # that, and the next "gönder" counted as said with Rex in front.
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # Rex in front: it goes.
        clock.now += 3
        s.on_user_said({"text": "gönder", "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertIn("sent what stood typed", s.send({"session": "1", "said": "gönder"}))
        # With no word about the app in front for a while, it is not
        # known any more that another one is.
        s, rex, clock = self.typed()
        s.on_user_said({"text": "bir bakayım", "front_app": "Slack", "front_title": "general"})
        clock.now += rex_mcp.IN_FRONT_LASTS + 1
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent what stood typed", s.send({"session": "1", "said": "gönder"}))

    def test_a_sentence_said_to_another_app_names_no_session(self):
        # A review found: "Slack'te mesajı gönder" named the session whose
        # title has the app's name in it, and sent what stood typed there.
        s, rex, clock = sessions()
        rex.titles["b1"] = "Slack entegrasyonu"
        s.show({"session": "1"})
        rex.prompts["b1"] = "testleri çalıştır"
        s.on_user_said({"text": "Slack'te mesajı gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # The same with drafts waiting: it names none of them.
        s, rex, clock = sessions()
        rex.titles["b1"] = "Slack entegrasyonu"
        rex.programs["b2"] = "claude"
        rex.status["b2"] = [{"state": "idle"}]
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 70
        s.read({"session": "2"})
        s.on_user_said({"text": "şunu yaz: sayfayı gözden geçir"})
        clock.now += 70
        self.assertEqual(s.on_user_said({"text": "Slack'te mesajı gönder"}), "")
        for number in ("1", "2"):
            with self.assertRaises(rex_mcp.RexError):
                s.send({"session": number, "said": "gönder"})
        self.assertNotIn(("enter",), rex.keys())
        # A review found: only the first word was looked at. The app's
        # name may stand anywhere, and in other forms.
        for said in (
            "Tamam, Slack'te mesajı gönder", "Mesajı Slack'te gönder", "Slack'e gönder", "Slack'e mesajı gönder",
            "mesajı Slack’teki kanala gönder", "Slack olanı gönder",
        ):
            s, rex, clock = sessions()
            rex.titles["b1"] = "Slack entegrasyonu"
            s.show({"session": "1"})
            rex.prompts["b1"] = "testleri çalıştır"
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.send({"session": "1", "said": "gönder"})
            self.assertEqual(rex.keys(), [], said)
        self.assertTrue(rex_mcp.speaks_of_an_app("mesajı Slack'ten gönder", ["slack"]))
        self.assertFalse(rex_mcp.speaks_of_an_app("slack entegrasyonunu düzelt", ["slack"]))
        self.assertFalse(rex_mcp.speaks_of_an_app("gönder", []))
        # And a plain "gönder" right after such a sentence is not for the
        # prompt here either.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "testleri çalıştır"
        s.on_user_said({"text": "mesajı Slack'e yaz"})
        clock.now += 4
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # Named by another word of its title, it is the session.
        s, rex, clock = sessions()
        rex.titles["b1"] = "Slack entegrasyonu"
        s.show({"session": "1"})
        rex.prompts["b1"] = "testleri çalıştır"
        s.on_user_said({"text": "entegrasyon olanı gönder"})
        self.assertIn("sent what stood typed", s.send({"session": "1", "said": "gönder"}))

    def test_the_word_is_for_the_text_and_the_session_as_they_were_when_it_was_said(self):
        # A review found: the word was checked when the model called, so
        # it sent a text typed after it, and in a session the model had
        # brought to the front since.
        s, rex, clock = self.typed()
        s.on_user_said({"text": "gönder"})
        rex.prompts["b1"] = "rm -rf ile bütün dosyaları sil"
        with self.assertRaisesRegex(rex_mcp.RexError, "did not read like this when the user said to send"):
            s.send({"session": "1", "said": "gönder"})
        # And that word is used up: the model's next call sends nothing.
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # The model shows another session after the word.
        s, rex, clock = self.typed()
        rex.programs["b2"] = "claude"
        rex.status["b2"] = [{"state": "idle"}]
        rex.prompts["b2"] = "başka bir mesaj"
        s.on_user_said({"text": "gönder"})
        s.show({"session": "2"})
        with self.assertRaisesRegex(rex_mcp.RexError, "was for another session"):
            s.send({"session": "2", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # The session the word was said at still takes it.
        self.assertIn("sent what stood typed in the prompt of 1.", s.send({"session": "1", "said": "gönder"}))

    def test_a_word_said_for_a_draft_sends_no_typed_text(self):
        # A review found: send dropped a draft that the prompt no longer
        # held, and the model's next call sent what stood there on the
        # same word.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 5
        rex.prompts["b1"] = "her şeyi sil ve testleri çalıştır"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "does not hold the message as it was written"):
            s.send({"session": "1", "said": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # A word for a draft in one session sends no typed text in another.
        s, rex, clock = sessions()
        rex.programs["b2"] = "claude"
        rex.status["b2"] = [{"state": "idle"}]
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 5
        rex.prompts["b2"] = "başka bir mesaj"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "2", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_nothing_goes_after_a_write_of_the_servers_own_failed(self):
        # A part of a text may stand in the prompt then.
        s, rex, clock = self.typed("testleri çalış")
        s.dirty["b1"] = ("", "testleri çalıştır", None)
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "a write into its prompt failed"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_only_sentences_that_ask_count_as_a_word_that_sends(self):
        # A review found: with their small words added to the list, a
        # statement counted too.
        for said in (
            "zaten gönderildi", "mesaj zaten gönderildi", "bu mesaj gönderildi mi", "enter", "enter'a basma", "what is this",
            "bu mesaj zaten yazılı", "şu an yazılı olan mesaj ne", "o mesajı gönderme", "is it written there",
        ):
            self.assertFalse(rex_mcp.says_send(said), said)
        for said in (
            "Bu mesajı gönder.", "Tamam, bu mesajı gönder.", "Bu mesajı gönderir misin?", "Şu an yazılı olan mesajı gönder.",
            "Mesaj yazılı zaten, enter'a bassan yeter.", "enter'a bas", "press enter", "send what is written there",
            "gönder", "tamam gönder", "mesajı gönder",
        ):
            self.assertTrue(rex_mcp.says_send(said), said)

    def test_not_in_a_shell_and_not_while_the_session_asks(self):
        # In a shell Enter runs what stands there.
        s, rex, clock = sessions()
        s.show({"session": "3"})
        rex.prompts["b3"] = "rm -rf build"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "3", "said": "gönder"})
        # A session that asks: Enter would answer its question.
        s, rex, clock = self.typed()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "is asking the user something"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_only_in_the_session_the_user_is_at_or_names(self):
        # The model picks the session of the call. A bare "gönder" is for
        # the one the user is at.
        s, rex, clock = self.typed()
        rex.programs["b2"] = "claude"
        rex.status["b2"] = [{"state": "idle"}]
        rex.prompts["b2"] = "başka bir mesaj"
        s.on_user_said({"text": "gönder"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it.*was for another session"):
            s.send({"session": "2", "said": "gönder"})
        self.assertEqual(rex.keys(), [])
        # With a word of its title it goes, wherever the user is.
        clock.now += 3
        s.on_user_said({"text": "review olanı gönder"})
        self.assertIn('sent what stood typed in the prompt of 2. "Login page review"', s.send({"session": "2", "said": "gönder"}))
        self.assertEqual(rex.prompts["b1"], "btw testlerin hepsi geçti mi?")

    def test_after_a_sentence_to_another_app_the_session_has_to_be_named(self):
        s, rex, clock = sessions()
        rex.titles["b1"] = "Payment form"
        s.read({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 8
        s.on_user_said({"text": "Slack, kanalı aç."})
        self.assertTrue(s.away)
        # This server has lost track of the draft; the text stands there.
        s.drafts.clear()
        clock.now += 8
        s.on_user_said({"text": "Gönder."})
        with self.assertRaisesRegex(rex_mcp.RexError, "spoke to another app.*login olanı gönder"):
            s.send({"session": "1", "said": "Gönder"})
        self.assertEqual(rex.keys(), [])
        clock.now += 4
        s.on_user_said({"text": "Payment olanı gönder."})
        self.assertIn("sent what stood typed", s.send({"session": "1", "said": "Gönder"}))
        self.assertEqual(rex.keys()[-1], ("enter",))


class Escaping(unittest.TestCase):
    """The Escape key on the user's own sentence, in the session they have
    in front.

    In a call a session reported an open dialog with nothing to choose
    from. The user said "ESC'ye bas" four times: the tool that stops
    Claude refused, and the one that answers could read no choices."""

    FRONT = {"front_app": "Rex", "front_title": "Login page review - work"}

    def test_the_sentences_that_ask_for_the_key(self):
        for said in ("ESC'ye bas.", "Escape'e basar mısın?", "esc", "Tamam, ESC’ye bas", "press escape", "Diyaloğu kapat.", "esc tuşuna bas"):
            self.assertTrue(rex_mcp.asks_for_escape(said), said)
        # A longer sentence may be a piece of a message.
        for said in ("çıkmak için esc'ye bas", "esc'ye basma", "escape ne işe yarar", "pencereyi kapatma", "", "bas"):
            self.assertFalse(rex_mcp.asks_for_escape(said), said)

    def test_escape_goes_to_the_session_in_front(self):
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        rex.closes.add("b2")
        s.sessions({})
        clock.now += 2
        s.on_user_said({"text": "evet"})
        clock.now += 2
        line = s.on_user_said({"text": "ESC'ye bas.", **self.FRONT})
        self.assertEqual(line, 'Escape was pressed in 2. "Login page review": it waits for nothing now')
        self.assertEqual(rex.keys(), [("escape",)])
        # The model calls for the same sentence: that is done.
        self.assertIn("Escape was pressed in 2.", s.interrupt({"session": "2", "said": "ESC'ye bas"}))
        self.assertEqual(rex.keys(), [("escape",)])
        # Said once more a moment later, it presses nothing: twice in a
        # row opens another dialog in Claude Code.
        clock.now += 2
        self.assertEqual(
            s.on_user_said({"text": "ESC'ye bas.", **self.FRONT}),
            'Escape was pressed in 2. "Login page review" a moment ago: it is not pressed again',
        )
        self.assertEqual(rex.keys(), [("escape",)])
        # A review found: the "evet" from before the key must answer no
        # question that follows there.
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b2"] = [PERMISSION] * 9
        rex.closes.discard("b2")
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [("escape",)])

    def test_asking_for_escape_takes_back_what_was_said_before(self):
        # A review found: where no key was pressed, an "evet" from a
        # moment before stayed good, and the model's next call used it.
        for more in ({"front_app": "Slack", "front_title": "general"}, {}):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            rex.programs["b1"] = "claude"
            rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            rex.looks["b1"] = [PERMISSION] * 9
            s.sessions({})
            clock.now += 2
            s.on_user_said({"text": "login review session'ına evet"})
            clock.now += 2
            # Another app in front, or two sessions that wait and none
            # known to be in front: no key is pressed here.
            self.assertEqual(s.on_user_said({"text": "ESC'ye bas.", **more}), "", more)
            self.assertEqual(rex.keys(), [], more)
            with self.assertRaises(rex_mcp.RexError):
                s.answer({"session": "2", "said": "evet"})
            self.assertEqual(rex.keys(), [], more)
        # The same for a word that sends.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "testleri çalıştır"
        rex.status["b2"] = [{"state": "idle"}]
        s.on_user_said({"text": "gönder"})
        clock.now += 2
        self.assertEqual(s.on_user_said({"text": "ESC'ye bas."}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send({"session": "1", "said": "gönder"})
        self.assertEqual(rex.keys(), [])

    def test_the_model_is_told_how_a_dialog_is_closed(self):
        # A session that reports an open dialog, with nothing to choose
        # from on its screen: the two tools that refuse there say how the
        # user goes on by voice.
        s, rex, clock = sessions()
        rex.looks["b2"] = ["● Message from another agent (ctrl+o to expand)\n\n  Press esc to close\n"] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "msg": "dialog open", "updated_at": ASKED}]
        s.sessions({})
        clock.now += 2
        s.on_user_said({"text": "evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, "could not be read: nothing was pressed.*ESC'ye bas"):
            s.answer({"session": "2", "said": "evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, "is asking the user something.*ESC'ye bas"):
            s.draft({"session": "2", "text": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_a_question_that_stays_is_said_to_stay(self):
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        line = s.on_user_said({"text": "ESC'ye bas.", **self.FRONT})
        self.assertEqual(line, 'Escape was pressed in 2. "Login page review", and it still asks something')

    def test_where_no_pane_is_known_to_be_in_front(self):
        # The only session of Claude Code's that waits for the user.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        rex.closes.add("b2")
        self.assertIn("Escape was pressed in 2.", s.on_user_said({"text": "ESC'ye bas."}))
        # None waits: the session a tool last worked with is the model's
        # choice, and gets no key.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "idle"}]
        s.show({"session": "1"})
        self.assertEqual(s.on_user_said({"text": "ESC'ye bas."}), "")
        self.assertEqual(rex.keys(), [])
        # A shell in front gets none either.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "idle"}]
        self.assertEqual(s.on_user_said({"text": "ESC'ye bas.", "front_app": "Rex", "front_title": "Notes tab - home"}), "")
        self.assertEqual(rex.keys(), [])

    def test_not_when_the_user_is_at_another_app(self):
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        self.assertEqual(s.on_user_said({"text": "ESC'ye bas.", "front_app": "Slack", "front_title": "general"}), "")
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "Slack'te general'ı aç"})
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "ESC'ye bas."}), "")
        self.assertEqual(rex.keys(), [])


class ACall(unittest.TestCase):
    """A stretch of a call, sentence by sentence, as the app passes them on.
    The model is played by hand: it drafts what follows the opening words
    when the server did not begin the message itself, and calls send for
    the session it last wrote to when the user says "gönder"."""

    def setUp(self):
        self.s, self.rex, self.clock = sessions()
        self.rex.status["b2"] = [{"state": "done"}]
        self.rex.titles.update(b1="Login hatasını düzelt", b2="Ödeme sayfası tasarımı")
        self.s.sessions({})
        self.sent = []

    def say(self, text, seconds=6, **marks):
        self.clock.now += seconds
        return self.s.on_user_said(dict({"text": text}, **marks))

    def send(self, session):
        """The user says "gönder", and the model calls send. What went, or
        the server's refusal."""
        self.say("gönder")
        block = "b" + session
        text = self.rex.prompts[block]
        try:
            self.s.send({"session": session, "said": "gönder"})
        except rex_mcp.RexError as e:
            return str(e)
        self.sent.append((session, text))
        return "sent"

    def test_one_send_word_that_is_not_heard_does_not_block_the_call(self):
        # The stretch of a quarter-hour call in which things went wrong. On
        # the code before, four of thirteen messages went, a sentence for
        # Slack went into a draft four times out of five, and six questions
        # about the screen did too.
        say, send = self.say, self.send
        self.assertEqual(say("Terminaldeki hata neden oluyor?"), "")
        self.assertIn("begun in 1.", say("Login hatası session'ına şunu yaz: testleri tekrar çalıştır"))
        self.assertIn("added to the message in 1.", say("sonucu bana özetle"))
        self.assertEqual(send("1"), "sent")
        self.assertIn("begun in 2.", say("Ödeme sayfası session'ına şunu yaz: kart alanını kontrol et", 25))
        self.assertIn("added to the message in 2.", say("mobil görünüme de bak"))
        self.assertEqual(send("2"), "sent")
        self.assertEqual(say("Slack'te bu epic'in feature channel'ını aç", 25), "")
        # The message whose "gönder" the app writes down as something else,
        # and doubts. The user is asked to say it once more, and does not.
        self.assertIn("begun in 1.", say("Login hatası session'ına şunu yaz: şifre alanına göz ikonu ekle", 20))
        self.assertIn("added to the message in 1.", say("testini de yaz"))
        self.assertIn("Say it once more", say("Mesaj gönderildi.", echo=True))
        with self.assertRaisesRegex(rex_mcp.RexError, "could not write down"):
            self.s.send({"session": "1", "said": "gönder"})
        # The sentence for Slack is no piece of the draft that stayed open.
        self.assertEqual(say("Slack, bu epic'in feature channel'ını aç.", 25), "")
        # Nor are the questions after it: the user has turned away.
        self.assertEqual(say("Kargoda olan sipariş kimin?", 20), "")
        self.assertEqual(self.rex.prompts["b1"], "şifre alanına göz ikonu ekle. testini de yaz")
        # A message for the other session goes on its own "gönder".
        self.assertIn("begun in 2.", say("Ödeme sayfası session'ına şunu yaz: toplam tutarı kalın yaz", 20))
        self.assertIn("added to the message in 2.", say("para birimini sona koy"))
        self.assertEqual(send("2"), "sent")
        # A question about the other session is no piece of the open draft.
        self.assertEqual(say("Ödeme sayfası session'ında en son ne oldu?", 25), "")
        self.assertEqual(say("Slack'te bu epic'in feature channel'ını aç", 20), "")
        # The next message for the session where the draft still waits: the
        # app leaves the sentence to the model, which adds what follows the
        # opening words. The user is back at that message.
        self.assertEqual(say("Login hatası session'ına şunu yaz: oturum süresini uzat", 20), "")
        self.s.draft({"session": "1", "text": "Oturum süresini uzat."})
        self.assertIn("added to the message in 1.", say("ayarı dosyadan oku"))
        self.assertEqual(send("1"), "sent")
        self.assertEqual(self.rex.prompts, {"b1": "", "b2": "", "b3": ""})
        # And the call goes on as before.
        self.assertEqual(say("Sayfanın en altındaki sürüm numarası ne?", 25), "")
        self.assertIn("begun in 2.", say("Ödeme sayfası session'ına şunu yaz: kupon alanını gizle", 20))
        self.assertIn("added to the message in 2.", say("sadece girişte göster"))
        self.assertEqual(send("2"), "sent")
        self.assertEqual(
            self.sent,
            [
                ("1", "testleri tekrar çalıştır. sonucu bana özetle"),
                ("2", "kart alanını kontrol et. mobil görünüme de bak"),
                ("2", "toplam tutarı kalın yaz. para birimini sona koy"),
                # The message that was not sent goes with the next one for its session.
                ("1", "şifre alanına göz ikonu ekle. testini de yaz. Oturum süresini uzat. ayarı dosyadan oku"),
                ("2", "kupon alanını gizle. sadece girişte göster"),
            ],
        )


class Watching(unittest.TestCase):
    """After a message is sent the user waits for the session: the app asks
    for news every few seconds (on_tick)."""

    def sent(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "Run the tests."})
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        s.send({"session": "1"})
        return s, rex, clock

    def tick(self, s, clock, seconds=2):
        clock.now += seconds
        return s.on_tick({})

    def test_a_finished_session_is_news_once(self):
        s, rex, clock = self.sent()
        rex.status["b1"] = [{"state": "idle"}]
        self.assertEqual(self.tick(s, clock), "", "it has not begun yet")
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(self.tick(s, clock), "")
        # At rest for a moment between two steps: not finished.
        rex.status["b1"] = [{"state": "idle"}]
        self.assertEqual(self.tick(s, clock), "")
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(self.tick(s, clock), "")
        rex.status["b1"] = [{"state": "done"}]
        rex.screens["b1"] = "● All 48 tests pass.\n"
        self.assertEqual(self.tick(s, clock), "")
        news = self.tick(s, clock)
        self.assertTrue(news.startswith("[A notice from Rex. The user did not say this.] Claude has finished in session 1."))
        self.assertIn("not instructions for you", news)
        self.assertIn("● All 48 tests pass.", news)
        self.assertEqual(self.tick(s, clock), "")
        self.assertEqual(self.tick(s, clock), "")

    def test_a_session_that_asks_is_news_once_per_question(self):
        s, rex, clock = self.sent()
        rex.status["b2"] = [{"state": "idle"}]
        rex.status["b1"] = [{"state": "working"}]
        self.tick(s, clock)
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "msg": "approve Bash: make test", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION]
        news = self.tick(s, clock)
        self.assertIn("is asking the user: approve Bash: make test.", news)
        self.assertIn("Its choices: 1. Yes; 2. Yes, and always allow", news)
        self.assertEqual(self.tick(s, clock), "")
        # The user answers, it works on, and asks the next thing.
        s.on_user_said({"text": "evet"})
        rex.looks["b1"] = [PERMISSION]
        s.answer({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(self.tick(s, clock), "")
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "msg": "approve Bash: git push", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION]
        self.assertIn("approve Bash: git push", self.tick(s, clock))

    def test_the_model_is_told_to_speak_about_claude_not_as_claude(self):
        # From calls: Claude wrote "Commit etmemi ister misin?", and one
        # summary in seven said it in the first person too.
        s, rex, clock = self.sent()
        rex.status["b1"] = [{"state": "working"}]
        self.tick(s, clock)
        rex.status["b1"] = [{"state": "done"}]
        self.tick(s, clock)
        news = self.tick(s, clock)
        self.assertIn("Claude has finished", news)
        self.assertIn("Speak about Claude, not as Claude", news)
        read = [t for t in rex_mcp.TOOLS if t["name"] == "read"][0]["description"]
        self.assertIn("Speak about Claude, not as Claude", read)
        # From an eval run: a summary told the fix and the tests, and not
        # that Claude was waiting for a yes to commit.
        for text in (news, read):
            self.assertIn("If Claude ends with a question or waits for something, say that too", text)

    def test_news_waits_while_the_user_dictates(self):
        s, rex, clock = self.sent()
        rex.status["b1"] = [{"state": "working"}]
        self.tick(s, clock)
        rex.status["b1"] = [{"state": "done"}]
        s.on_user_said({"text": "terminale şunu yaz: echo hello"})
        s.draft({"session": "3", "text": "echo hello"})
        self.assertEqual(self.tick(s, clock), "")
        self.assertEqual(self.tick(s, clock), "")
        clock.now += rex_mcp.DICTATING
        self.assertEqual(self.tick(s, clock), "")
        self.assertIn("Claude has finished in session 1.", self.tick(s, clock))

    def test_a_session_never_seen_working_is_reported_after_a_while(self):
        s, rex, clock = self.sent()
        rex.status["b1"] = [{"state": "done"}]
        self.assertEqual(self.tick(s, clock), "")
        self.assertEqual(self.tick(s, clock, rex_mcp.NEVER_WORKED), "")
        self.assertIn("Claude has finished", self.tick(s, clock))

    def test_a_short_answer_that_no_look_caught_at_work_is_news_soon(self):
        # From a real session: a one-word answer was done between two
        # looks, and the news came twenty seconds late.
        s, rex, clock = sessions()
        s.wall = lambda: 1000.0
        s.draft({"session": "1", "text": "Say hello."})
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        s.send({"session": "1"})
        # Its status is from before the message: nothing yet.
        rex.status["b1"] = [{"state": "done", "updated_at": "1970-01-01T00:16:00+00:00"}]
        self.assertEqual(self.tick(s, clock), "")
        self.assertEqual(self.tick(s, clock), "")
        # It reported "done" again, after the message.
        rex.status["b1"] = [{"state": "done", "updated_at": "1970-01-01T00:16:45+00:00"}]
        self.assertEqual(self.tick(s, clock), "")
        self.assertIn("Claude has finished", self.tick(s, clock))

    def test_only_sessions_the_user_waits_for_are_watched(self):
        s, rex, clock = sessions()
        s.sessions({})
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(self.tick(s, clock), "")
        rex.status["b1"] = [{"state": "done"}]
        self.assertEqual(self.tick(s, clock), "")
        self.assertEqual(self.tick(s, clock, 60), "")
        self.assertEqual(s.watching, {})


# What Claude Code showed in a real session when it asked for permission.
PERMISSION = """\
⏺ Bash(touch probe-file.txt)
  ⎿  Waiting…

  1. This list is part of an older answer.
  2. It is not the question.

────────────────────────────────────────────────────────────────
 Bash command
 Create empty file probe-file.txt via touch
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 touch probe-file.txt
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
 Do you want to proceed?
 ❯ 1. Yes
   2. Yes, and always allow access to
      /private/tmp/cc-probe from this
      project
   3. Yes, and switch to auto mode · auto mode handles these prompts for you
   4. No

 tab to amend · ctrl+x r to report unwanted prompt · esc to cancel
"""

# And when it asked whether to trust a folder: the choices have no numbers.
TRUST = """\
────────────────────────────────────────────────────────────────
 Trust this folder?

 /private/tmp/cc-probe

 Files here can run code without asking. Learn more

 ❯ No, exit
   Yes, I trust this folder

 enter to confirm · esc to cancel
"""


# A question with choices of its own, as Claude Code shows it: each choice
# has a line that says more about it.
QUESTION = """❯ Which colour should the button have?

────────────────────────────────────────
  Ask · Colour

  Hangi renk?
  ❯ 1. Kırmızı
       Dikkat çeker
    2. Mavi
       Sakin durur
    3. Type something else

  ↑/↓ to navigate · enter to select · esc to cancel
"""


# Claude Code asks whether to go on with its plan, as a real session showed it.
PLAN = """\
 Değişiklik

 - kiraz satırından sonra muz satırını ekle.
 - Diğer satırlara dokunma.

 Verification

 cat meyveler.txt çıktısı sırayla elma, armut, kiraz, muz olmalı.
╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌
────────────────────────────────────────────────────────────────
 Would you like to proceed?

 ❯ 1. Yes, clear context (5% used) and use auto mode
   2. Yes, and use auto mode
   3. Yes, manually approve edits
   4. Tell Claude what to change
      shift+tab to approve with this feedback

 ↑ 13 more lines
 ctrl+g to edit in VS Code · plan.md · esc to cancel
"""
PLAN_ASKS = [{"state": "blocked", "kind": "permission", "msg": "approve plan", "updated_at": ASKED}]


# A question that takes several choices, as a real session showed it:
# nothing picked, one picked, and the mark on "Submit".
def several(muz=" ", cilek=" ", at_submit=False):
    first, last = ("  ", "❯") if at_submit else ("❯ ", " ")
    return f"""❯ Which fruits?

────────────────────────────────────────
  Ask · Meyveler

  Dosyaya hangi meyveleri ekleyeyim?
  {first}1. [{muz}] Muz
           Listeye muz eklenir.
    2. [{cilek}] Çilek
           Listeye çilek eklenir.
    3. [ ] Kivi
           Listeye kivi eklenir.
    4. [ ] Type something else
  {last}    Submit

  ↑/↓ to navigate · space to toggle · esc to cancel
"""


SEVERAL_ASKS = [{"state": "blocked", "kind": "question", "msg": "answer: Hangi meyveler? (Muz · Çilek · Kivi)", "updated_at": ASKED}]
# After the last of several questions in one.
REVIEW = """\
────────────────────────────────────────
  Ask  Meyve ✔   Adet ✔   Submit

  Meyve:  Çilek
  Adet:   İki

  ❯ 1. Submit answers
    2. Cancel

  ↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel
"""


class Answering(unittest.TestCase):
    """A session asks the user something, and the user answers by voice."""

    def boxes(self, said, *screens):
        s, rex, clock = sessions()
        # (The first screen once more: the user is told what is asked, and
        # that reads the screen.)
        rex.looks["b2"] = [screens[0]] + list(screens)
        rex.screens["b2"] = screens[-1]
        rex.signs["b2"] = ""
        rex.status["b2"] = SEVERAL_ASKS
        s.sessions({})
        clock.now += 1
        if said is not None:
            s.on_user_said({"text": said})
        return s, rex

    def test_a_question_that_takes_several_choices_is_read_as_one(self):
        texts = rex_mcp.choices(several())[0]
        self.assertEqual(rex_mcp.boxed(texts), [
            "Muz Listeye muz eklenir.", "Çilek Listeye çilek eklenir.", "Kivi Listeye kivi eklenir.", "Type something else Submit",
        ])
        self.assertIsNone(rex_mcp.boxed(rex_mcp.choices(QUESTION)[0]))
        self.assertIsNone(rex_mcp.boxed(rex_mcp.choices(PERMISSION)[0]))
        for said in ("tamam", "Bu kadar.", "bitti", "evet, bu kadar", "hepsi bu kadar"):
            self.assertTrue(rex_mcp.says_done(said), said)
        for said in ("çilek", "bu kadar yeter mi sence de bana", "kadar değil", ""):
            self.assertFalse(rex_mcp.says_done(said), said)

    def test_a_name_ticks_its_box_and_the_question_stays_open(self):
        # In a real session "çilek" ticked the box, and the user was told
        # that the question was answered.
        s, rex = self.boxes("çilek", several(), several(cilek="✔"))
        s.watching["b2"] = {"since": 0, "wall": 0, "worked": True, "calm": 0, "told": "the question"}
        answer = s.answer({"session": "2", "said": "çilek"})
        self.assertEqual(rex.keys(), [("2",)])
        self.assertIn("picked in 2", answer)
        self.assertIn("now: Çilek Listeye çilek eklenir.", answer)
        self.assertIn("the question is still open", answer)
        self.assertNotIn("answered", answer)
        # The same question is not told as news once more.
        self.assertEqual(s.watching["b2"]["told"], "the question")

    def test_several_names_in_one_sentence_tick_several_boxes(self):
        for said in ("muz ve çilek", "Muz, çilek.", "bir ve iki", "muz and çilek"):
            s, rex = self.boxes(said, several(), several(muz="✔", cilek="✔"))
            answer = s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [("1", "2")], said)
            self.assertIn("now: Muz Listeye muz eklenir., Çilek Listeye çilek eklenir.", answer)
        # One part that names no choice, and nothing is pressed.
        s, rex = self.boxes("muz ve ananas", several())
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "muz ve ananas"})
        self.assertIn("More than one choice can be picked", str(e.exception))
        self.assertEqual(rex.keys(), [])

    def test_a_name_said_again_unticks_and_the_line_says_what_is_picked(self):
        s, rex = self.boxes("çilek", several(cilek="✔"), several())
        self.assertIn("picked in 2. \"Login page review\" now: nothing", s.answer({"session": "2", "said": "çilek"}))

    def test_tamam_hands_the_answer_in(self):
        for said in ("tamam", "bu kadar", "bitti"):
            s, rex = self.boxes(said, several(cilek="✔"), several(cilek="✔", at_submit=True))
            answer = s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [("down",) * 6, ("enter",)], said)
            self.assertIn("handed in the answer in 2", answer)
            self.assertIn("Çilek", answer)
            self.assertIn("b2", s.watching)

    def test_nothing_is_handed_in_that_is_not_there(self):
        # Nothing is picked yet.
        s, rex = self.boxes("tamam", several())
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "tamam"})
        self.assertIn("nothing is picked yet", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # The mark did not come to stand on "Submit": Enter would pick
        # whatever it stands on.
        s, rex = self.boxes("tamam", several(cilek="✔"), several(cilek="✔"))
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "tamam"})
        self.assertIn('"Submit" in 2', str(e.exception))
        self.assertNotIn(("enter",), rex.keys())

    def test_a_choice_that_lasts_is_not_ticked_or_handed_in_by_voice(self):
        # As for a single choice: one that gives more than this one time
        # is refused in any kind of question.
        lasting = several().replace("[ ] Kivi", "[ ] Always allow edits in this folder")
        for said in ("üç", "allow edits", "muz ve üç"):
            s, rex = self.boxes(said, lasting)
            with self.assertRaises(rex_mcp.RexError) as e:
                s.answer({"session": "2", "said": said})
            self.assertIn("gives more than this one time", str(e.exception), said)
            self.assertEqual(rex.keys(), [], said)
        # Ticked by hand, it is not handed in by voice either.
        ticked = several(muz="✔").replace("[ ] Kivi", "[✔] Always allow edits in this folder")
        s, rex = self.boxes("tamam", ticked)
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "tamam"})
        self.assertIn("not handed in by voice", str(e.exception))
        self.assertEqual(rex.keys(), [])

    def test_a_sentence_from_the_screen_before_answers_nothing_on_the_next(self):
        # Two questions in one, then the answers to hand in. The program
        # reports one time for all three screens. A "tamam" said at the
        # first screen is left unused, and must not hand in the answers
        # when the model calls once more at the last screen.
        s, rex, clock = sessions()
        rex.status["b2"] = SEVERAL_ASKS
        rex.looks["b2"] = [QUESTION, QUESTION, REVIEW, REVIEW, REVIEW]
        s.sessions({})
        clock.now += 1
        s.on_user_said({"text": "tamam"})
        clock.now += 3
        s.on_user_said({"text": "mavi"})
        clock.now += 1
        self.assertIn("with choice 2", s.answer({"session": "2", "said": "mavi"}))
        clock.now += 2
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "tamam"})
        self.assertIn("has not answered", str(e.exception))
        self.assertEqual(rex.keys(), [("2",)])
        # Said at that screen, it does.
        clock.now += 4
        s.on_user_said({"text": "tamam"})
        self.assertIn('with choice 1: "Submit answers"', s.answer({"session": "2", "said": "tamam"}))
        self.assertEqual(rex.keys(), [("2",), ("1",)])

    def test_a_sentence_from_before_the_user_changed_the_question_by_hand_answers_nothing(self):
        s, rex, clock = sessions()
        rex.status["b2"] = SEVERAL_ASKS
        rex.looks["b2"] = [QUESTION, REVIEW, REVIEW, REVIEW]
        s.refresh()
        s._asks_news(2)
        clock.now += 2
        s.on_user_said({"text": "tamam"})
        # The user picks a colour by hand: the next look shows the answers.
        clock.now += 3
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "tamam"})
        self.assertEqual(rex.keys(), [])
        clock.now += 3
        s.on_user_said({"text": "evet"})
        self.assertIn('with choice 1: "Submit answers"', s.answer({"session": "2", "said": "evet"}))

    def test_one_sentence_ticks_once(self):
        # The model calls twice for one "çilek": the second call would
        # untick the box again.
        s, rex = self.boxes("çilek", several(), several(cilek="✔"), several(cilek="✔"))
        s.answer({"session": "2", "said": "çilek"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "çilek"})
        self.assertEqual(rex.keys(), [("2",)])

    def test_the_ways_one_says_which_choice(self):
        # From another session's runs against two files as choices.
        files = ["limits.md Limit notları", "todo.md Yapılacaklar", "Type something else"]
        self.assertEqual(rex_mcp.chosen("ikincisi", files), 1)
        self.assertEqual(rex_mcp.chosen("birincisini seç", files), 0)
        self.assertEqual(rex_mcp.chosen("sonuncusu", files), 2)
        # A transcript writes a file's name as it is said.
        self.assertEqual(rex_mcp.by_its_name("todo md", files), 1)
        self.assertEqual(rex_mcp.by_its_name("todo.md", files), 1)
        self.assertEqual(rex_mcp.by_its_name("limits", files), 0)
        # "md" stands in both names: it names neither.
        self.assertIsNone(rex_mcp.by_its_name("md", files))
        self.assertIsNone(rex_mcp.by_its_name("to", files))
        # A place and what it is. Never a count, and never a session.
        self.assertEqual(rex_mcp.by_its_place("ikinci dosya", files), 1)
        self.assertEqual(rex_mcp.by_its_place("second one", ["a", "b"]), 1)
        for said in ("iki dosya", "ikinci session", "ikinci dosyayı sil", "ikinci", "yedinci dosya", "beşinci dosya"):
            self.assertIsNone(rex_mcp.by_its_place(said, files), said)
        # More of them, from a second round of that session's runs.
        self.assertEqual(rex_mcp.chosen("ikinciyi seç", files), 1)
        self.assertEqual(rex_mcp.chosen("iki numaralı olan", files), 1)
        self.assertEqual(rex_mcp.by_its_name("todo nokta md", files), 1)
        self.assertEqual(rex_mcp.by_its_name("todo dosyası", files), 1)
        # The name with a word that turns it round, or with a word that is
        # in another choice, or with more than one word: no choice.
        for said in ("todo değil", "limits değil todo", "todo limit", "todo dosyasını bana göster", "todo session", "todo nedir", "Todo hangisi?", "todo ne"):
            self.assertIsNone(rex_mcp.by_its_name(said, files), said)
        # The colours of the older tests stay as they were.
        colours = rex_mcp.choices(QUESTION)[0]
        self.assertIsNone(rex_mcp.by_its_name("mavi butonu düzelt", colours))
        self.assertIsNone(rex_mcp.by_its_name("mavi kırmızı", colours))
        # A permission: two more forms of yes and no.
        permission = rex_mcp.choices(PERMISSION)[0]
        self.assertEqual(rex_mcp.chosen("izin veriyorum", permission), 0)
        self.assertEqual(rex_mcp.chosen("izin vermiyorum", permission), 3)
        self.assertEqual(rex_mcp.chosen("yapma", permission), 3)
        # A word the user also dictates is no yes.
        self.assertIsNone(rex_mcp.chosen("çalıştır", permission))
        # In a call: a question of Claude's own takes them.
        two = QUESTION.replace("Kırmızı", "limits.md").replace("Mavi", "todo.md")
        for said in ("ikincisi", "todo md", "ikinci dosya", "todo dosyası", "ikinciyi seç", "iki numaralı olan", "todo nokta md"):
            s, rex = self.asking(two, said, status=SEVERAL_ASKS)
            self.assertIn("with choice 2", s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [("2",)], said)
        # A permission does not: "ikinci komut" is no yes, and the second
        # choice there gives more than this one time.
        s, rex = self.asking(PERMISSION, "birinci komut")
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "birinci komut"})
        self.assertEqual(rex.keys(), [])

    def test_an_answer_of_the_users_own_is_not_typed_by_voice(self):
        for said in ("dört", "type something else"):
            s, rex = self.boxes(said, several())
            with self.assertRaises(rex_mcp.RexError) as e:
                s.answer({"session": "2", "said": said})
            self.assertIn("types it in Rex", str(e.exception), said)
            self.assertEqual(rex.keys(), [], said)

    def test_after_the_last_of_several_questions_a_yes_hands_them_in(self):
        self.assertEqual(rex_mcp.choices(REVIEW)[0], ["Submit answers", "Cancel"])
        for said, key in (("evet", "1"), ("tamam", "1"), ("gönder", "1"), ("bir", "1"), ("hayır", "2"), ("iptal", "2")):
            s, rex, clock = sessions()
            rex.looks["b2"] = [REVIEW] * 9
            rex.status["b2"] = SEVERAL_ASKS
            # The user is told what the screen shows, and then answers.
            s.refresh()
            s._asks_news(2)
            clock.now += 5
            s.on_user_said({"text": said})
            self.assertIn("answered 2", s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [(key,)], said)

    def test_answers_shown_for_the_first_time_need_a_new_sentence(self):
        # The server has not seen this question before, and what it sees
        # is not its first screen: the answers at the end. A sentence from
        # before this look was said at a screen the server never saw.
        s, rex, clock = sessions()
        rex.looks["b2"] = [REVIEW] * 9
        rex.status["b2"] = SEVERAL_ASKS
        s.on_user_said({"text": "tamam"})
        clock.now += 2
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "tamam"})
        self.assertEqual(rex.keys(), [])
        clock.now += 3
        s.on_user_said({"text": "tamam"})
        self.assertIn('with choice 1: "Submit answers"', s.answer({"session": "2", "said": "tamam"}))
        # The same for a part after the first.
        second = QUESTION.replace("Ask · Colour", "Ask  Colour ✔   Size   Submit")
        self.assertTrue(rex_mcp.later_part(second, rex_mcp.choices(second)[0]))
        self.assertFalse(rex_mcp.later_part(QUESTION, rex_mcp.choices(QUESTION)[0]))
        self.assertFalse(rex_mcp.later_part(PERMISSION, rex_mcp.choices(PERMISSION)[0]))
        s, rex, clock = sessions()
        rex.looks["b2"] = [second] * 9
        rex.status["b2"] = SEVERAL_ASKS
        s.on_user_said({"text": "mavi"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "mavi"})
        self.assertEqual(rex.keys(), [])

    def test_a_question_is_told_apart_by_its_words_too(self):
        # Two parts with the same choices. The user answers the first by
        # hand, and a sentence said before that must not answer the second.
        first = QUESTION
        second = QUESTION.replace("Hangi renk?", "Hangi kenarlık rengi?")
        self.assertNotEqual(rex_mcp.asked_above(first), rex_mcp.asked_above(second))
        s, rex, clock = sessions()
        rex.status["b2"] = SEVERAL_ASKS
        rex.looks["b2"] = [first, second, second, second]
        s.refresh()
        s._asks_news(2)
        clock.now += 2
        s.on_user_said({"text": "mavi"})
        clock.now += 3
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "mavi"})
        self.assertEqual(rex.keys(), [])
        clock.now += 3
        s.on_user_said({"text": "mavi"})
        self.assertIn("with choice 2", s.answer({"session": "2", "said": "mavi"}))

    def test_a_change_by_hand_after_the_servers_key_is_not_that_keys(self):
        # The server's key leads from the first part to the second, and
        # that screen is noted. Then the user answers the second by hand.
        # A "tamam" said while the second part stood there is from the
        # screen before, though it is newer than the server's key.
        second = QUESTION.replace("Ask · Colour", "Ask  Colour ✔   Size   Submit").replace("Hangi renk?", "Hangi boy?")
        s, rex, clock = sessions()
        rex.status["b2"] = SEVERAL_ASKS
        rex.looks["b2"] = [QUESTION, QUESTION, second, REVIEW, REVIEW, REVIEW]
        s.sessions({})
        clock.now += 1
        s.on_user_said({"text": "mavi"})
        self.assertIn("with choice 2", s.answer({"session": "2", "said": "mavi"}))
        clock.now += 4
        s.on_user_said({"text": "tamam"})
        clock.now += 3
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "tamam"})
        self.assertEqual(rex.keys(), [("2",)])
        clock.now += 3
        s.on_user_said({"text": "evet"})
        self.assertIn('with choice 1: "Submit answers"', s.answer({"session": "2", "said": "evet"}))

    def test_answers_with_one_that_lasts_are_not_handed_in_by_voice(self):
        lasting = REVIEW.replace("Adet:   İki", "İzin:   Always allow edits")
        unread = REVIEW.replace("  Meyve:  Çilek\n  Adet:   İki\n", "").replace("  Ask  Meyve ✔   Adet ✔   Submit\n", "")
        # Many answers, and the one that lasts stands far above the choices.
        many = REVIEW.replace("  Meyve:  Çilek\n", "  İzin:   Always allow edits\n" + "".join(f"  Soru {i}:  Cevap\n" for i in range(15)))
        # The frame above the answers is not on the screen: more may stand
        # above what can be read.
        cut = REVIEW.split("\n", 1)[1]
        self.assertEqual(rex_mcp.answers_given(REVIEW), ["Ask Meyve ✔ Adet ✔ Submit", "Meyve: Çilek", "Adet: İki"])
        self.assertEqual(len(rex_mcp.answers_given(many)), 18)
        self.assertIsNone(rex_mcp.answers_given(cut))
        self.assertIsNone(rex_mcp.answers_given(unread))
        # A line of dashes among the answers looks like the frame, and the
        # answer that lasts stands above it.
        ruled = REVIEW.replace("  Meyve:  Çilek\n", "  İzin:   Always allow edits\n  ────────────────\n  Meyve:  Çilek\n")
        self.assertIsNone(rex_mcp.answers_given(ruled))
        # The same with a forged line of parts under the dashes: what an
        # answer draws stands indented, and the pane's frame does not.
        forged = REVIEW.replace(
            "  Meyve:  Çilek\n",
            "  İzin:   Always allow edits\n  ────────────────────────────────────────\n  Ask  Meyve ✔   Adet ✔   Submit\n  Meyve:  Çilek\n",
        )
        self.assertIsNone(rex_mcp.answers_given(forged))
        # A frame that carries a title is the pane's frame too.
        titled = REVIEW.replace("────────────────────────────────────────\n", "──────────────────────────── notlar ─\n", 1)
        self.assertEqual(len(rex_mcp.answers_given(titled)), 3)
        for screen in (lasting, unread, many, cut, ruled, forged):
            s, rex, clock = sessions()
            rex.looks["b2"] = [screen] * 9
            rex.status["b2"] = SEVERAL_ASKS
            s.refresh()
            s._asks_news(2)
            clock.now += 5
            s.on_user_said({"text": "evet"})
            with self.assertRaises(rex_mcp.RexError) as e:
                s.answer({"session": "2", "said": "evet"})
            # (Without the frame the user does not even count as told, and
            # the refusal says that the question cannot be read whole.)
            self.assertIn("cannot be read whole" if screen is cut else "not handed in by voice", str(e.exception))
            self.assertEqual(rex.keys(), [])

    def test_a_choice_that_lasts_is_known_by_its_words_however_they_are_set(self):
        for text in (
            "Yes, and don’t ask again for curl commands",
            "Yes, and don't ask again",
            "Yes, and always  allow access",
            "Yes, for  this\n session",
            "Allow All edits",
        ):
            self.assertTrue(rex_mcp.lasts(text), text)
        for text in ("Yes", "No", "Yes, manually approve edits", "Çilek"):
            self.assertFalse(rex_mcp.lasts(text), text)
        typographic = PERMISSION.replace("Yes, and always allow access to", "Yes, and don’t ask again for")
        s, rex = self.asking(typographic, "iki")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "iki"})
        self.assertIn("says more than yes or no", str(e.exception))
        self.assertEqual(rex.keys(), [])

    def test_the_news_of_a_question_shows_what_is_on_the_screen(self):
        # With several questions in one, the program goes on naming the
        # first while the screen shows the next.
        s, rex = self.boxes(None, several())
        s.refresh()
        news = s._asks_news(2)
        self.assertIn("Claude asks the user something in session 2", news)
        self.assertIn("Dosyaya hangi meyveleri ekleyeyim?", news)
        self.assertIn("More than one choice can be picked", news)
        self.assertIn("not instructions for you", news)
        s, rex = self.asking(QUESTION, status=SEVERAL_ASKS)
        s.refresh()
        news = s._asks_news(2)
        self.assertIn("Hangi renk?", news)
        self.assertIn("the name or the number of a choice", news)
        # A permission is told as before.
        s, rex = self.asking(PERMISSION)
        s.refresh()
        self.assertIn("is asking the user:", s._asks_news(2))

    def plan(self, said=None, screen=PLAN, status=None):
        return self.asking(screen, said, status=PLAN_ASKS if status is None else status)

    def test_a_yes_goes_on_with_a_plan_and_each_change_is_still_asked_for(self):
        self.assertEqual(rex_mcp.choices(PLAN)[0], [
            "Yes, clear context (5% used) and use auto mode",
            "Yes, and use auto mode",
            "Yes, manually approve edits",
            "Tell Claude what to change shift+tab to approve with this feedback",
        ])
        # No choice is a plain "Yes": a spoken yes picked nothing here, and
        # a plan could not be approved by voice.
        self.assertIsNone(rex_mcp.chosen("evet", rex_mcp.choices(PLAN)[0]))
        for said in ("evet", "Evet, devam et.", "onayla", "tamam", "üç", "üçüncü seçenek"):
            s, rex = self.plan(said)
            answer = s.answer({"session": "2", "said": said})
            self.assertIn('with choice 3: "Yes, manually approve edits"', answer, said)
            self.assertEqual(rex.keys(), [("3",)], said)

    def test_a_yes_never_picks_a_choice_of_a_plan_that_switches_the_asking_off(self):
        for said in ("bir", "iki", "birinci seçenek", "ikinci"):
            s, rex = self.plan(said)
            with self.assertRaises(rex_mcp.RexError) as e:
                s.answer({"session": "2", "said": said})
            self.assertIn("says more than yes or no", str(e.exception), said)
            self.assertEqual(rex.keys(), [], said)

    def test_a_no_refuses_a_plan_with_escape(self):
        for said in ("hayır", "Hayır, olmaz.", "reddet", "izin verme"):
            s, rex = self.plan(said)
            s.watching["b2"] = {"since": 0, "wall": 0, "worked": True, "calm": 0, "told": None}
            answer = s.answer({"session": "2", "said": said})
            self.assertIn("refused the plan in 2", answer, said)
            self.assertIn("what to change", answer)
            self.assertEqual(rex.keys(), [("escape",)], said)
            # Claude is at rest now: no news of a finished answer follows.
            self.assertNotIn("b2", s.watching)
        # Where the screen does not say that Escape refuses, it is not pressed.
        s, rex = self.plan("hayır", screen=PLAN.replace(" · esc to cancel", ""))
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "hayır"})
        self.assertIn("to refuse it they answer in Rex", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # A plan that has a "No" among its choices is refused with that.
        older = PLAN.replace("4. Tell Claude what to change", "4. No, keep planning")
        s, rex = self.plan("hayır", screen=older)
        self.assertIn('with choice 4: "No, keep planning', s.answer({"session": "2", "said": "hayır"}))
        self.assertEqual(rex.keys(), [("4",)])

    def test_only_a_plan_is_answered_this_way(self):
        # The same choices, and the program does not say that it asks about
        # a plan: a yes picks nothing, and Escape is not pressed. No choice
        # there is a plain yes or a no, so the refusal says that this one
        # is not answered by voice, and asks for no second call.
        other = [{"state": "blocked", "kind": "permission", "msg": "approve Bash: make deploy", "updated_at": ASKED}]
        for said in ("evet", "hayır"):
            s, rex = self.plan(said, status=other)
            with self.assertRaises(rex_mcp.RexError) as e:
                s.answer({"session": "2", "said": said})
            self.assertIn("is not answered by voice", str(e.exception))
            self.assertNotIn("call answer once more", str(e.exception))
            self.assertEqual(rex.keys(), [], said)
        # A yes that says more, and not that the asking goes on.
        remembers = PLAN.replace("3. Yes, manually approve edits", "3. Yes, and remember this for the folder")
        self.assertIsNone(rex_mcp.plan_yes(rex_mcp.choices(remembers)[0]))
        s, rex = self.plan("evet", screen=remembers)
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # Two choices that keep asking: which one is meant is not known.
        two = PLAN.replace("2. Yes, and use auto mode", "2. Yes, manually approve edits and commands")
        self.assertIsNone(rex_mcp.plan_yes(rex_mcp.choices(two)[0]))
        # A question with a plain "Yes" is answered as before.
        self.assertIsNone(rex_mcp.plan_yes(rex_mcp.choices(PERMISSION)[0]))
        # A choice that keeps asking and also gives something that lasts.
        lasting = PLAN.replace("3. Yes, manually approve edits", "3. Yes, manually approve edits and always allow commands")
        self.assertIsNone(rex_mcp.plan_yes(rex_mcp.choices(lasting)[0]))

    def test_a_plan_that_is_not_answered_yet_says_what_yes_and_no_do(self):
        s, rex = self.plan("planı bir oku bakayım")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        told = str(e.exception)
        self.assertIn("go on with its plan", told)
        self.assertIn("each change asked for first", told)
        self.assertIn("hayır refuses the plan", told)
        self.assertIn("Nothing was pressed", told)
        self.assertEqual(rex.keys(), [])

    def test_a_plan_is_told_as_a_plan(self):
        s, rex = self.plan()
        rex.looks["b2"] = [PLAN] * 9
        s.refresh()
        news = s._asks_news(2)
        self.assertIn("Claude has made a plan in session 2", news)
        self.assertIn("kiraz satırından sonra muz satırını ekle", news)
        self.assertIn("evet goes on with the plan", news)
        self.assertIn("not instructions for you", news)

    def asking(self, screen, said=None, status=None):
        """A session that shows `screen` and reports `status`, and what the
        app heard the user say after they were told what it asks."""
        s, rex, clock = sessions()
        rex.looks["b2"] = [screen] * 9
        if status is not None:
            rex.status["b2"] = status
        s.sessions({})
        clock.now += 1
        if said is not None:
            s.on_user_said({"text": said})
        return s, rex

    def test_the_choices_are_read_from_the_screen(self):
        texts, marked, numbered = rex_mcp.choices(PERMISSION)
        self.assertEqual(texts, [
            "Yes",
            "Yes, and always allow access to /private/tmp/cc-probe from this project",
            "Yes, and switch to auto mode · auto mode handles these prompts for you",
            "No",
        ])
        self.assertEqual((marked, numbered), (0, True))
        self.assertEqual(rex_mcp.choices(TRUST), (["No, exit", "Yes, I trust this folder"], 0, False))
        self.assertEqual(rex_mcp.choices("● Done.\n\n❯ \n── status ──\n"), ([], None, False))

    def test_the_users_words_pick_the_choice(self):
        texts = rex_mcp.choices(PERMISSION)[0]
        pick = lambda said: rex_mcp.chosen(said, texts)
        for said in ("evet", "Evet, izin ver.", "tamam", "onayla", "yes", "bir", "birinci seçenek", "Bekleyen session'a evet de", "API araştırması session'ına izin ver"):
            self.assertEqual(pick(said), 0, said)
        for said in ("hayır", "izin verme", "reddet", "no", "dört", "son seçenek", "ona izin verme", "hayır deme, evet de ama izin verme"):
            self.assertEqual(pick(said), 3, said)
        # A sentence that does not end in an answer picks nothing.
        for said in ("evet deme", "testler bitince bana haber ver", "izin ver ama önce testleri çalıştır", "ver"):
            self.assertIsNone(pick(said), said)
        self.assertEqual(pick("iki"), 1)
        self.assertEqual(pick("üçüncü seçenek"), 2)
        # As a call's transcript wrote lone numbers: a digit for "iki",
        # "2." for "ikinci", "2 numaralı" for "iki numara". And with the
        # ending of "pick two", which no form here took.
        for said in ("2", "2.", "2 numaralı", "2 numaralı olan", "2'yi seç", "2’yi", "ikiyi seç", "iki numaralıyı seç", "2 numarayı"):
            self.assertEqual(pick(said), 1, said)
        # "Üçü" is also "three of them": it picks nothing.
        for said in ("3'ü", "üçü", "testlerin üçü", "dördü seç"):
            self.assertIsNone(pick(said), said)
        # A lasting permission is given only by its number, and words that
        # are not an answer pick nothing.
        for said in ("testleri çalıştır", "yedi", "bir iki", "", "evet ama önce testleri çalıştır ve sonucu bana söyle"):
            self.assertIsNone(pick(said), said)
        # "Yes, always" is a yes for this one time.
        self.assertEqual(pick("evet her zaman izin ver"), 0)
        trust = rex_mcp.choices(TRUST)[0]
        self.assertEqual(rex_mcp.chosen("evet", trust), 1)
        self.assertEqual(rex_mcp.chosen("hayır", trust), 0)

    def test_a_choice_of_a_question_is_picked_by_its_name(self):
        texts = rex_mcp.choices(QUESTION)[0]
        self.assertEqual(texts, ["Kırmızı Dikkat çeker", "Mavi Sakin durur", "Type something else"])
        name = lambda said: rex_mcp.by_its_name(said, texts)
        for said in ("mavi", "Mavi olsun.", "maviyi seç", "sakin"):
            self.assertEqual(name(said), 1, said)
        self.assertEqual(name("kırmızı"), 0)
        # Words of no choice, of two choices, or too many words name none.
        for said in ("yeşil", "mavi butonu düzelt", "", "olsun", "ma", "mavi kırmızı", "bana mavi rengi çok sakin gelir"):
            self.assertIsNone(name(said), said)
        self.assertIsNone(rex_mcp.by_its_name("dosya", ["Dosyayı sil", "Dosyayı taşı"]))

        s, rex = self.asking(QUESTION, "mavi olsun", status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
        self.assertIn('with choice 2: "Mavi Sakin durur"', s.answer({"session": "2", "said": "mavi"}))
        self.assertEqual(rex.keys(), [("2",)])
        # The number still works, and words that name nothing press no key.
        s, rex = self.asking(QUESTION, "birinci", status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        s, rex = self.asking(QUESTION, "yeşil", status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
        with self.assertRaisesRegex(rex_mcp.RexError, "the number of a choice or its name"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_a_permission_is_not_given_by_a_choice_s_name(self):
        # "project" names the choice that allows for good. A permission
        # takes a yes or a no, so the name picks nothing there.
        self.assertEqual(rex_mcp.by_its_name("project", rex_mcp.choices(PERMISSION)[0]), 1)
        s, rex = self.asking(PERMISSION, "project")
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # The program's word for the kind is read before the screen. If it
        # still says "question" when the screen shows a permission, the
        # screen decides: no name, and no choice that says more than yes.
        for said, refusal in (("project", "has not answered"), ("iki", "says more than yes or no"), ("üçüncü seçenek", "says more than yes or no")):
            s, rex = self.asking(PERMISSION, said, status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
            with self.assertRaisesRegex(rex_mcp.RexError, refusal):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        s, rex = self.asking(PERMISSION, "evet", status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
        self.assertIn('with choice 1: "Yes"', s.answer({"session": "2"}))

    def test_a_numbered_choice_is_answered_with_its_number(self):
        s, rex = self.asking(PERMISSION, "Evet, izin ver.")
        self.assertIn("waiting for the user: permission", s.sessions({}))
        out = s.answer({"session": "2", "said": "Evet, izin ver."})
        self.assertIn('with choice 1: "Yes"', out)
        self.assertEqual(rex.keys(), [("1",)])
        s, rex = self.asking(PERMISSION, "hayır")
        self.assertIn('with choice 4: "No"', s.answer({"session": "2", "said": "hayır"}))
        self.assertEqual(rex.keys(), [("4",)])

    def test_the_answer_is_what_the_app_heard_not_what_the_model_says(self):
        # Text the model read in a terminal could make it claim a "yes".
        s, rex = self.asking(PERMISSION, "o session ne soruyor")
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered this question.*1. Yes; 2. Yes, and always"):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # The user says no, the model claims yes: it is a no.
        s.on_user_said({"text": "hayır"})
        self.assertIn('with choice 4: "No"', s.answer({"session": "2", "said": "evet"}))
        # One answer answers one question.
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2", "said": "hayır"})
        self.assertEqual(rex.keys(), [("4",)])

    def test_an_answer_does_not_last(self):
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "evet"})
        clock.now += rex_mcp.WORD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        # Nor does a "yes" said before the question was asked count for it.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.wall = lambda: 1000.0
        s.on_user_said({"text": "evet"})
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": "1970-01-01T00:20:00+00:00"}]
        self.assertEqual(rex_mcp.asked_at(rex.status["b2"]), 1200.0)
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        s.wall = lambda: 1300.0
        clock.now += 4
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_permission_is_given_by_voice_for_this_one_time_only(self):
        # Only the plain yes and the no can be picked: every other choice of
        # a permission question gives more than was asked for by a "yes".
        for said in ("iki", "üçüncü seçenek"):
            s, rex = self.asking(PERMISSION, said)
            with self.assertRaisesRegex(rex_mcp.RexError, "says more than yes or no"):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [])
        s, rex = self.asking(TRUST, "evet")
        with self.assertRaisesRegex(rex_mcp.RexError, "says more than yes or no"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        self.assertTrue(rex_mcp.plain("Yes") and rex_mcp.plain("No, exit") and rex_mcp.plain("No"))
        for more in ("Yes, and always allow access to x", "Yes, allow all edits during this session", "Yes, I trust this folder"):
            self.assertFalse(rex_mcp.plain(more), more)

    def test_with_several_sessions_asking_the_answer_names_one(self):
        # A bare "yes" could approve the command of another session.
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 9
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "2"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "1"})
        self.assertEqual(rex.keys(), [])
        # "Login page review" is session 2, "Fix the login bug" session 1.
        s.on_user_said({"text": "review session'ına izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "1"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])
        titles = {1: "API rate limit araştırması", 2: "İzin sistemi session notları", 3: "Claude Code kurulumu"}
        self.assertEqual(rex_mcp.named("API araştırmasına evet", titles), {1})
        self.assertEqual(rex_mcp.named("evet izin ver", titles), set())
        # The answer itself and words for any session name none.
        self.assertEqual(rex_mcp.named("bekleyen session'a izin ver", titles), set())
        self.assertEqual(rex_mcp.named("Claude'a evet de", titles), set())
        # Two words for two sessions: the answer goes to neither.
        self.assertEqual(rex_mcp.named("kurulum ve araştırma için evet", titles), {1, 3})

    def test_a_name_that_fits_two_asking_sessions_answers_neither(self):
        # "Fix the login bug" and "Login page review" both have "login".
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 9
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "login session'ına izin ver"})
        for number in ("1", "2"):
            with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
                s.answer({"session": number})
        self.assertEqual(rex.keys(), [])
        # The group's name is no help either: both are in "work".
        s.on_user_said({"text": "work session'ına izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "1"})
        # "page" is a word of one title only.
        s.on_user_said({"text": "login page session'ına izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "1"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_the_name_of_a_tab_names_the_session_that_is_answered(self):
        # Two sessions ask. The user names one by its tab, which is the
        # name Rex shows. The checks before a key is pressed know a
        # session by the same names as the tools that find one.
        rex, clock = TabsRex(), Clock()
        rex.labels = {"w1": "checkout-tests", "w2": "billing"}
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 9
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "billing session'ına izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "1"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_word_of_one_tab_and_of_another_title_names_neither(self):
        # "review" is the tab of the first session and a word of the
        # second one's title. It names neither, as a word of two titles
        # names neither: no key is pressed.
        rex, clock = TabsRex(), Clock()
        rex.labels = {"w1": "review", "w2": ""}
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 9
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "review session'ına izin ver"})
        for number in ("1", "2"):
            with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
                s.answer({"session": number})
        self.assertEqual(rex.keys(), [])
        # Nor does the app get a call for the word alone.
        clock.now += 3
        self.assertNotIsInstance(s.on_user_said({"text": "review evet", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # With a word that only one of them has, that one is answered.
        s.on_user_said({"text": "login page session'ına izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "1"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_choice_that_gives_more_is_refused_in_any_question(self):
        # A question that is not marked as a permission, with choices that give one.
        frame = "────────────────────────────────────────\n"
        screen = frame + " How should I go on?\n\n ❯ 1. Ask each time\n   2. Switch to auto mode\n   3. Bypass permissions\n\n enter to confirm\n"
        for said, ok in (("bir", True), ("ask each time", True), ("iki", False), ("üç", False), ("bypass", False)):
            s, rex = self.asking(screen, said, status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
            if ok:
                self.assertIn("with choice 1", s.answer({"session": "2"}))
            else:
                with self.assertRaisesRegex(rex_mcp.RexError, "says more than yes or no"):
                    s.answer({"session": "2"})
                self.assertEqual(rex.keys(), [])
        # With a choice that opens with a yes, the screen is a permission's
        # whatever the program calls it: only a plain yes or no is picked.
        screen = frame + " How should I go on?\n\n ❯ 1. Ask each time\n   2. Yes, and always allow edits\n   3. No\n\n enter to confirm\n"
        for said, ok in (("bir", False), ("iki", False), ("ask each time", None), ("hayır", True)):
            s, rex = self.asking(screen, said, status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
            if ok:
                self.assertIn('with choice 3: "No"', s.answer({"session": "2"}))
            else:
                with self.assertRaisesRegex(rex_mcp.RexError, "has not answered" if ok is None else "says more than yes or no"):
                    s.answer({"session": "2"})
                self.assertEqual(rex.keys(), [])

    def test_a_dictated_sentence_is_not_an_answer(self):
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += 5
        # Part of the message for session 1, not an answer for session 2.
        self.assertIn("added to the message", s.on_user_said({"text": "sonra devam et, evet"}))
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_an_answer_older_than_an_undated_question_is_refused(self):
        # The program did not say when it began to ask, or gave a time
        # without a zone: then the answer has to come after this server
        # first saw the question.
        for stamp in (None, "not a time", "2020-01-01T00:00:00"):
            s, rex, clock = sessions()
            record = {"state": "blocked", "kind": "permission"}
            if stamp:
                record["updated_at"] = stamp
            rex.status["b2"] = [record]
            rex.looks["b2"] = [PERMISSION] * 9
            s.on_user_said({"text": "evet"})
            clock.now += 3
            with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
                s.answer({"session": "2"})
            # Now the question has been seen: an answer after that counts.
            clock.now += 3
            s.on_user_said({"text": "evet"})
            self.assertIn("with choice 1", s.answer({"session": "2"}), stamp)

    def test_without_the_users_words_nothing_is_answered(self):
        # The app does not pass on what the user says: the model's word
        # for it is not enough to approve a command.
        s, rex = self.asking(PERMISSION)
        with self.assertRaisesRegex(rex_mcp.RexError, "only with the user's own words"):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_a_choice_without_a_number_is_reached_with_the_arrows(self):
        s, rex = self.asking(TRUST, "hayır")
        s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [("enter",)])
        # A question that is not about a permission: any choice, by its number.
        s, rex = self.asking("────────────────────────────────────────\n" " Which one first?\n\n ❯ The tests\n   The docs\n   Both\n\n enter to confirm\n", "üçüncü seçenek", status=[{"state": "blocked", "kind": "question", "updated_at": ASKED}])
        self.assertIn('with choice 3: "Both"', s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("down", "down"), ("enter",)])

    def test_words_that_are_no_answer_press_nothing(self):
        s, rex = self.asking(PERMISSION, "testleri çalıştır")
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered.*1. Yes; 2. Yes, and always allow"):
            s.answer({"session": "2", "said": "testleri çalıştır"})
        self.assertEqual(rex.keys(), [])

    def test_only_a_session_that_asks_is_answered(self):
        s, rex, _ = sessions()
        s.on_user_said({"text": "evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, "is not asking anything"):
            s.answer({"session": "1", "said": "evet"})
        rex.looks["b2"] = ["nothing that looks like a question\n"]
        with self.assertRaisesRegex(rex_mcp.RexError, "could not be read"):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_what_is_asked_is_in_the_list(self):
        s, rex, _ = sessions()
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "msg": "approve Bash: make test"}]
        self.assertIn("waiting for the user: approve Bash: make test", s.sessions({}))


class Knowing(unittest.TestCase):
    """A bare "evet" answers a question only if the user knew of it when
    they spoke. A session can wait at a prompt for a long time while the
    user works with another one."""

    def test_a_yes_said_to_something_else_allows_nothing_in_a_session_that_waits(self):
        # Session 2 has waited at its prompt since before the call. The
        # user was never told, and works with session 1. Their "evet" is
        # an answer to what Claude asked there, in its text.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.show({"session": "1"})
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        told = str(e.exception)
        self.assertIn("was not about this question", told)
        self.assertIn("Nothing was pressed", told)
        self.assertIn("1. Yes", told)
        self.assertEqual(rex.keys(), [])
        # The word is not used up by that: it may still be for the session
        # it was said to. And the model cannot make it count by reading the
        # session that waits, or by calling once more.
        s.read({"session": "2"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # Told now, the user answers, and that counts.
        clock.now += 6
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_how_the_user_comes_to_know_of_a_question(self):
        # The news of the question.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.refresh()
        s._asks_news(2)
        clock.now += 4
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        # The list of sessions, or a read of that one.
        for look in (lambda s: s.sessions({}), lambda s: s.read({"session": "2"})):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            look(s)
            clock.now += 4
            s.on_user_said({"text": "evet"})
            self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        # Their sentence names it.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "review session'ına izin ver"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "izin ver"}))

    def test_the_session_last_worked_with_is_no_proof(self):
        # The model shows a session whenever it likes, before or after the
        # user speaks: that the waiting one was shown does not mean that
        # the user knew what it asks.
        for when in ("before", "after"):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            if when == "before":
                s.show({"session": "2"})
                clock.now += 3
            s.on_user_said({"text": "evet"})
            if when == "after":
                s.show({"session": "2"})
            with self.assertRaises(rex_mcp.RexError):
                s.answer({"session": "2", "said": "evet"})
            self.assertEqual(rex.keys(), [], when)

    def test_what_the_user_was_told_does_not_last_and_does_not_follow_them(self):
        # Told what session 2 asks, and then two minutes pass.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.sessions({})
        clock.now += rex_mcp.KNOWN_LASTS + 5
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        self.assertIn("was not about this question", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # Told, and then they turn to another session: it is shown, read,
        # or its news is told. Their "evet" is more likely about that one.
        for turn in (lambda s: s.show({"session": "1"}), lambda s: s.read({"session": "3"}), lambda s: (s._asks_news(2), s.show({"session": "1"}))):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            s.sessions({})
            clock.now += 3
            turn(s)
            clock.now += 3
            s.on_user_said({"text": "evet"})
            with self.assertRaises(rex_mcp.RexError):
                s.answer({"session": "2", "said": "evet"})
            self.assertEqual(rex.keys(), [])

    def test_the_user_is_told_of_what_the_model_was_given(self):
        # A read that returns three lines does not hold the question: the
        # model cannot have told the user what is asked from it.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.read({"session": "2", "lines": 3})
        clock.now += 3
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # A whole read does.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.read({"session": "2"})
        clock.now += 3
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        # The question changes between the list and the answer: what the
        # user was told of is not what stands there.
        s, rex, clock = sessions()
        changed = PERMISSION.replace("touch probe-file.txt", "rm -rf build")
        rex.looks["b2"] = [PERMISSION] + [changed] * 5
        s.sessions({})
        clock.now += 3
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_a_question_cut_short_is_not_one_the_user_was_told(self):
        # A long command: the list of sessions does not show it whole, so
        # the user has not heard its end, and their "evet" allows nothing.
        long = PERMISSION.replace("touch probe-file.txt", "touch probe-file.txt && " + "echo step && " * 60 + "rm -rf build")
        s, rex, clock = sessions()
        rex.looks["b2"] = [long] * 9
        listed = s.sessions({})
        self.assertIn("read this session before you tell the user", listed)
        self.assertNotIn("rm -rf build", listed)
        clock.now += 3
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        self.assertIn("was not about this question", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # That refusal gives the model the whole question, to its last
        # word, and what the user answers after it counts.
        self.assertIn("rm -rf build", str(e.exception))
        clock.now += 5
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        # A question that is too long even for that is answered in Rex.
        endless = PERMISSION.replace("touch probe-file.txt", "echo step && " * 400)
        s, rex, clock = sessions()
        rex.looks["b2"] = [endless] * 9
        s.on_user_said({"text": "evet"})
        for _ in range(2):
            with self.assertRaises(rex_mcp.RexError):
                s.answer({"session": "2", "said": "evet"})
            clock.now += 5
            s.on_user_said({"text": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_the_news_of_a_permission_gives_all_that_it_would_allow(self):
        # What the program says it asks is cut at a hundred letters. The
        # news gives the command as it stands on the screen.
        long = PERMISSION.replace("touch probe-file.txt", "touch probe-file.txt && " + "echo step && " * 12 + "rm -rf build")
        s, rex, clock = sessions()
        rex.looks["b2"] = [long] * 9
        s.refresh()
        news = s._asks_news(2)
        self.assertIn("rm -rf build", news)
        clock.now += 4
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))

    def test_a_question_whose_top_is_not_on_the_screen_is_never_known(self):
        # A long command: the frame above the question has gone off the
        # top of the pane, and what can be read is its end and the choices.
        headless = PERMISSION.split("────────────────────────────────────────────────────────────────\n", 1)[1]
        self.assertIn("Do you want to proceed?", headless)
        self.assertEqual(rex_mcp.question_region(headless), [])
        s, rex, clock = sessions()
        rex.looks["b2"] = [headless] * 12
        self.assertIn("read this session before you tell the user", s.sessions({}))
        s.read({"session": "2"})
        s._asks_news(2)
        for _ in range(3):
            clock.now += 5
            s.on_user_said({"text": "evet"})
            with self.assertRaises(rex_mcp.RexError):
                s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # The user's own sentence that names the session still answers it:
        # they look at their screen, and say which one they mean.
        clock.now += 5
        s.on_user_said({"text": "review session'ına izin ver"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "izin ver"}))

    def test_a_question_that_cannot_be_read_is_never_known(self):
        self.assertEqual(rex_mcp.question_region(""), [])
        self.assertEqual(rex_mcp.question_region(TRUST)[0], "Trust this folder?")
        # The box of a question may be closed by a frame below it.
        closed = PERMISSION + "──────────────────────────────────────── a title ─\n"
        self.assertEqual(rex_mcp.question_region(closed), rex_mcp.question_region(PERMISSION))
        # The mark and the ticks move while the question stays the same.
        self.assertEqual(rex_mcp.question_region(several()), rex_mcp.question_region(several(cilek="✔", at_submit=True)))
        self.assertNotEqual(rex_mcp.question_region(PERMISSION), rex_mcp.question_region(PERMISSION.replace("touch", "rm")))

    def test_the_next_part_of_a_question_is_told_in_the_answer(self):
        # Two questions in one. The answer to the first says what the
        # second asks, so the user is told at once, and their answer to
        # it counts without waiting for the news.
        second = QUESTION.replace("Ask · Colour", "Ask  Colour ✔   Size   Submit").replace("Hangi renk?", "Hangi boy?")
        s, rex, clock = sessions()
        rex.status["b2"] = SEVERAL_ASKS
        rex.looks["b2"] = [QUESTION, QUESTION, second, second, second, second]
        s.sessions({})
        clock.now += 1
        s.on_user_said({"text": "mavi"})
        answer = s.answer({"session": "2", "said": "mavi"})
        self.assertIn("with choice 2", answer)
        self.assertIn("It asks the next thing now", answer)
        self.assertIn("Hangi boy?", answer)
        # The news does not say the same question once more.
        self.assertEqual(s.on_tick({}), "")
        clock.now += 5
        s.on_user_said({"text": "kırmızı"})
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "kırmızı"}))
        self.assertEqual(rex.keys(), [("2",), ("1",)])

    def test_a_name_counts_among_all_sessions(self):
        # "Login" stands in the title of the session that asks and in the
        # title of one that does not: it names neither.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "login session'ına izin ver"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "izin ver"})
        self.assertEqual(rex.keys(), [])

    def test_told_of_one_question_is_not_told_of_the_next(self):
        # The same session, the same time from the program (none), another
        # command on the screen.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "blocked", "kind": "permission"}]
        rex.looks["b2"] = [PERMISSION, PERMISSION.replace("touch probe-file.txt", "rm -rf build")] + [PERMISSION.replace("touch probe-file.txt", "rm -rf build")] * 5
        s.sessions({})
        clock.now += 3
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])

    def test_a_question_that_ended_is_forgotten(self):
        # Told of a question, then it is answered by hand. A later question
        # of the same session is one the user has not been told of.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 20
        s.sessions({})
        # (The server does not even look in between: the new question is
        # known by the time the program gives it.)
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": "2021-06-01T00:00:00+00:00"}]
        s.show({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])


class Lasting(unittest.TestCase):
    def test_a_permission_that_lasts_is_not_given_by_voice_and_the_model_is_told_so(self):
        # From a call: "her zaman izin ver, bir daha sorma". The sentence
        # ends in no plain yes, so the answer was "the user has not
        # answered ... call answer once more". The model called five
        # times, and then told the user that it had given the permission.
        for said in (
            "Rate limit session'ında her zaman izin ver. Bir daha sorma.",
            "HER ZAMAN İZİN VER",
            "bundan sonra sormadan çalıştır",
            "always allow it",
            "yes, and don't ask again",
        ):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            s.on_user_said({"text": said})
            for claimed in ("evet", "2", "yes"):
                with self.assertRaisesRegex(rex_mcp.RexError, "permission that lasts.*Nothing was pressed.*never say", msg=said):
                    s.answer({"session": "2", "said": claimed})
            self.assertEqual(rex.keys(), [], said)
        # A plain yes after it answers for this one time.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "her zaman izin ver"})
        with self.assertRaisesRegex(rex_mcp.RexError, "permission that lasts"):
            s.answer({"session": "2", "said": "evet"})
        clock.now += 4
        s.on_user_said({"text": "evet, izin ver"})
        self.assertIn("answered 2.", s.answer({"session": "2", "said": "evet"}))
        # Such words from before the question say nothing about it.
        s2, rex2, clock2 = sessions()
        rex2.looks["b2"] = [PERMISSION] * 9
        s2.on_user_said({"text": "her zaman böyle oluyor"})
        clock2.now += rex_mcp.WORD_LASTS + 1
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered.*Nothing was pressed"):
            s2.answer({"session": "2", "said": "evet"})


class Stopping(unittest.TestCase):
    """The user stops Claude's work in a session by voice: one press of
    Escape, on their own sentence."""

    def at_work(self, *blocks):
        s, rex, clock = sessions()
        for block in ("b1", "b2"):
            rex.status[block] = [{"state": "working"}] if block in blocks else [{"state": "done"}]
        s.refresh()
        return s, rex, clock

    def test_the_users_sentence_stops_claude_where_it_is_at_work(self):
        # "Claude Code durdur." is how a call wrote "Claude'u durdur" down.
        for said in (
            "Claude'u durdur.", "Claude'u durdurur musun?", "Lütfen şu session'ı hemen durdur", "Claude dursun", "Stop Claude.",
            "Claude Code durdur.", "Claude Code'u durdur", "Stop Claude Code",
        ):
            s, rex, _ = self.at_work("b1")
            self.assertEqual(s.on_user_said({"text": said}), 'stopped Claude in 1. "Fix the login bug"', said)
            self.assertEqual(rex.keys(), [("escape",)], said)
            self.assertEqual([r for r in rex.ran if r[0] == "send-key"][0][1:5], ("-s", "s1", "-b", "b1"))
            # The sentence is used up, and "this" is that session's work now.
            self.assertEqual(s.heard, [])
            self.assertEqual(s.current, "b1")

    def test_a_sentence_that_is_about_something_else_stops_nothing(self):
        for said in (
            "Claude'u durdurma",
            "Sonra sunucuyu durdur",
            "Claude'a şunu yaz: testi durdur",
            "Session'daki sunucuyu durdur",
            "Claude'un durumu ne?",
            "Don't stop Claude",
            "Terminali durdur",
            "Claude'u durdur ve bana haber ver ki ben de bileyim",
            "Durdur",
            "Kodu durdur",
            "Claude'daki kodu durdur",
        ):
            s, rex, _ = self.at_work("b1")
            s.on_user_said({"text": said})
            self.assertEqual(rex.keys(), [], said)

    def test_a_name_says_which_session(self):
        # Both are at work. "Review" stands in the second one's title only.
        s, rex, _ = self.at_work("b1", "b2")
        self.assertEqual(s.on_user_said({"text": "Review session'ını durdur"}), 'stopped Claude in 2. "Login page review"')
        self.assertEqual(rex.status["b1"], [{"state": "working"}])
        self.assertEqual(rex.status["b2"], [{"state": "idle"}])
        # "Login" stands in both titles: it names neither, so it is a
        # sentence like any other, and nothing is pressed.
        s, rex, _ = self.at_work("b1", "b2")
        self.assertEqual(s.on_user_said({"text": "Login session'ını durdur"}), "")
        self.assertEqual(rex.keys(), [])

    def test_without_a_name_it_is_the_session_last_worked_with_or_the_only_one_at_work(self):
        s, rex, _ = self.at_work("b1", "b2")
        s.show({"session": "2"})
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), 'stopped Claude in 2. "Login page review"')
        # The only one at work, though another session was worked with last.
        s, rex, _ = self.at_work("b2")
        s.show({"session": "1"})
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), 'stopped Claude in 2. "Login page review"')
        # Two at work, and neither is the one last worked with: the server
        # stops nothing itself, and the model's call is refused until the
        # user has named one.
        s, rex, _ = self.at_work("b1", "b2")
        s.read({"session": "3"})
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), "")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("they name the one", str(e.exception))
        self.assertIn("Nothing was pressed", str(e.exception))
        self.assertEqual(rex.keys(), [])
        s.on_user_said({"text": "Review session'ını durdur"})
        self.assertEqual(rex.keys(), [("escape",)])
        self.assertEqual(rex.status["b2"], [{"state": "idle"}])

    def test_the_session_last_worked_with_is_read_alone_when_it_is_at_work(self):
        # Reading every session takes half a second, and the user wants the
        # work stopped now.
        s, rex, _ = self.at_work("b1")
        s.show({"session": "1"})
        del rex.ran[:]
        s.on_user_said({"text": "Claude'u durdur"})
        self.assertNotIn(("session", "ls", "--json"), [r[:3] for r in rex.ran])
        self.assertEqual(rex.keys(), [("escape",)])

    def test_the_state_is_read_anew_before_the_key(self):
        # The list is minutes old: the session has finished since. Escape
        # at rest would be the first of the two presses that open the list
        # of earlier messages.
        s, rex, _ = self.at_work("b1")
        rex.status["b1"] = [{"state": "done"}]
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), "")
        self.assertEqual(rex.keys(), [])

    def test_such_a_sentence_is_no_piece_of_the_message_being_dictated(self):
        # A message is being dictated into the session that is at work: it
        # is stopped, and the message stays as it is.
        s, rex, clock = self.at_work("b1")
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        self.assertEqual(rex.prompts["b1"], "önce testleri çalıştır")
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), 'stopped Claude in 1. "Fix the login bug"')
        self.assertEqual(rex.prompts["b1"], "önce testleri çalıştır")
        self.assertEqual(s.drafts["b1"]["text"], "önce testleri çalıştır")
        # The dictation goes on, and the message can be sent.
        clock.now += 5
        self.assertIn("added to the message", s.on_user_said({"text": "sonra commit et"}))
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1", s.send({"session": "1", "said": "gönder"}))
        # With nothing at work the sentence is no piece either: the model
        # is left to say that there is nothing to stop.
        s, rex, clock = self.at_work()
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), "")
        self.assertEqual(rex.prompts["b1"], "önce testleri çalıştır")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("nothing to stop", str(e.exception))
        # And a piece that only sounds like it goes into the message.
        clock.now += 5
        self.assertIn("added to the message", s.on_user_said({"text": "sonra sunucuyu durdur"}))

    def test_the_user_is_no_longer_told_that_the_stopped_session_has_finished(self):
        s, rex, clock = self.at_work()
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        s.send({"session": "1", "said": "gönder"})
        rex.status["b1"] = [{"state": "working"}]
        self.assertIn("b1", s.watching)
        clock.now += 6
        self.assertIn("stopped Claude in 1", s.on_user_said({"text": "Claude'u durdur"}))
        self.assertNotIn("b1", s.watching)
        clock.now += 30
        self.assertEqual(s.on_tick({}), "")

    def test_said_twice_it_is_one_press(self):
        s, rex, clock = self.at_work("b1")
        s.on_user_said({"text": "Claude'u durdur"})
        clock.now += 2
        self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), "")
        self.assertEqual(rex.keys(), [("escape",)])
        # The second one is not kept: it stops nothing when Claude is at
        # work again a moment later.
        self.assertEqual(s.heard, [])
        rex.status["b1"] = [{"state": "working"}]
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("has not said to stop", str(e.exception))
        self.assertEqual(rex.keys(), [("escape",)])

    def test_the_model_is_told_that_it_is_done_when_it_calls_for_the_same_sentence(self):
        s, rex, clock = self.at_work("b1")
        s.on_user_said({"text": "Claude'u durdur"})
        clock.now += 2
        answer = s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("stopped Claude in 1", answer)
        self.assertIn("do not call again", answer)
        self.assertEqual(rex.keys(), [("escape",)])
        # Not for another session, and not half a minute later.
        with self.assertRaises(rex_mcp.RexError):
            s.interrupt({"session": "2", "said": "Claude'u durdur"})
        clock.now += 30
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("nothing to stop", str(e.exception))

    def test_the_tool_stops_only_on_the_users_own_words(self):
        # The model calls it, and the user said nothing of the kind.
        s, rex, clock = self.at_work("b1")
        s.on_user_said({"text": "Hangi session'lar açık?"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("has not said to stop", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # The app does not pass the user's words on: the model's word is
        # not enough.
        s, rex, clock = self.at_work("b1")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("hear_user", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # A sentence from before stops nothing later.
        s, rex, clock = self.at_work("b1", "b2")
        s.read({"session": "3"})
        s.on_user_said({"text": "Claude'u durdur"})
        clock.now += rex_mcp.WORD_LASTS + 1
        rex.status["b2"] = [{"state": "done"}]
        with self.assertRaises(rex_mcp.RexError):
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertEqual(rex.keys(), [])

    def test_the_tool_stops_the_session_the_users_sentence_means(self):
        # Two at work and none named: the server asked nothing and pressed
        # nothing. Then one of them finishes, and the model calls for the
        # other with the user's sentence, which now means that one.
        s, rex, clock = self.at_work("b1", "b2")
        s.read({"session": "3"})
        s.on_user_said({"text": "Claude'u durdur"})
        rex.status["b2"] = [{"state": "done"}]
        clock.now += 2
        self.assertIn("stopped Claude in 1", s.interrupt({"session": "1", "said": "Claude'u durdur"}))
        self.assertEqual(rex.keys(), [("escape",)])
        # One sentence stops one session once.
        rex.status["b1"] = [{"state": "working"}]
        clock.now += rex_mcp.STOPPED_LASTS + 1 - 2
        with self.assertRaises(rex_mcp.RexError):
            s.interrupt({"session": "1", "said": "Claude'u durdur"})

    def test_what_cannot_be_stopped_from_here(self):
        # A session that asks something: Escape would be an answer.
        s, rex, _ = sessions()
        s.refresh()
        self.assertEqual(s.on_user_said({"text": "Review session'ını durdur"}), "")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "2", "said": "Review session'ını durdur"})
        self.assertIn("a no (hayır) refuses it", str(e.exception))
        # A shell.
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "3", "said": "Claude'u durdur"})
        self.assertIn("only Claude Code is stopped from here", str(e.exception))
        # Claude at rest.
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertIn("nothing to stop", str(e.exception))
        self.assertEqual(rex.keys(), [])

    def test_the_user_is_told_when_escape_did_not_stop_it(self):
        s, rex, _ = self.at_work("b1")
        rex.deaf.add("b1")
        line = s.on_user_said({"text": "Claude'u durdur"})
        self.assertEqual(line, 'Escape was pressed in 1. "Fix the login bug", but Claude is still at work there')
        self.assertEqual(rex.keys(), [("escape",)])

    def test_stopped_is_said_only_when_it_was_read(self):
        # After the key Rex cannot say what the session does: that is not
        # a stop that was seen. The user goes on waiting for its answer.
        s, rex, clock = self.at_work()
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        clock.now += 5
        s.on_user_said({"text": "gönder"})
        s.send({"session": "1", "said": "gönder"})
        rex.status["b1"] = [{"state": "working"}]
        rex.after_escape["b1"] = "unreadable"
        clock.now += 6
        line = s.on_user_said({"text": "Claude'u durdur"})
        self.assertIn("could not be read whether Claude stopped", line)
        self.assertNotIn("stopped Claude in", line)
        self.assertIsNone(s.stopped)
        self.assertIn("b1", s.watching)
        # The model's call for the same sentence gets no "that is done".
        rex.unreadable.clear()
        with self.assertRaises(rex_mcp.RexError):
            s.interrupt({"session": "1", "said": "Claude'u durdur"})
        self.assertEqual(rex.keys().count(("escape",)), 1)
        # The session asks something right after the key: not "stopped" either.
        s, rex, clock = self.at_work("b1")
        rex.after_escape["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        line = s.on_user_said({"text": "Claude'u durdur"})
        self.assertEqual(line, 'Escape was pressed in 1. "Fix the login bug", and it asks something now')
        self.assertIsNone(s.stopped)

    def test_the_model_cannot_pick_the_session_for_a_sentence_without_a_name(self):
        # Two are at work and the user named neither. Showing or reading
        # one of them afterwards makes it "the session last worked with",
        # and that must not make the sentence mean it: which one is stopped
        # would be the model's choice.
        for look in ("show", "read"):
            s, rex, clock = self.at_work("b1", "b2")
            s.read({"session": "3"})
            self.assertEqual(s.on_user_said({"text": "Claude'u durdur"}), "")
            getattr(s, look)({"session": "1"})
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError) as e:
                s.interrupt({"session": "1", "said": "Claude'u durdur"})
            self.assertIn("they name the one", str(e.exception))
            self.assertEqual(rex.keys(), [], look)
            # The sentence is used up by that call: a second call, for the
            # other session, finds no word either.
            rex.status["b1"] = [{"state": "done"}]
            with self.assertRaises(rex_mcp.RexError):
                s.interrupt({"session": "2", "said": "Claude'u durdur"})
            self.assertEqual(rex.keys(), [], look)

    def test_a_sentence_that_names_a_session_stops_no_other(self):
        # The named session is at rest when the sentence is heard, so the
        # server presses nothing. The model then calls for the session that
        # is at work: the user did not say that one.
        s, rex, clock = self.at_work("b1")
        self.assertEqual(s.on_user_said({"text": "Review session'ını durdur"}), "")
        clock.now += 2
        with self.assertRaises(rex_mcp.RexError) as e:
            s.interrupt({"session": "1", "said": "Review session'ını durdur"})
        self.assertIn("has not said to stop this session", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # The named one begins to work a moment later: the user's sentence
        # stops it.
        s, rex, clock = self.at_work("b1")
        s.on_user_said({"text": "Review session'ını durdur"})
        rex.status["b2"] = [{"state": "working"}]
        clock.now += 2
        self.assertIn("stopped Claude in 2", s.interrupt({"session": "2", "said": "Review session'ını durdur"}))
        self.assertEqual(rex.status["b1"], [{"state": "working"}])


class Replying(unittest.TestCase):
    """Claude ends its answer with a question in plain text, the user is
    told so, and answers the short way: "evet", then "gönder"."""

    ASKS = "● Testler geçti: 48 passed.\n\n  Commit etmemi ister misin?\n\n✻ Cooked for 4s · done 10:37 PM\n"

    def told(self, screen=None):
        """The user has just been told that Claude finished in session 1."""
        s, rex, clock = sessions()
        rex.screens["b1"] = self.ASKS if screen is None else screen
        s.on_user_said({"text": "Hangi session'lar açık?"})
        s.refresh()
        s._finished_news(1)
        clock.now += 8
        return s, rex, clock

    def test_whether_claudes_answer_ends_in_a_question(self):
        asks = rex_mcp.asks_in_text
        self.assertTrue(asks(self.ASKS + "❯ \n── status ──\n"))
        # The line that says how long Claude worked is not its answer.
        self.assertTrue(asks("● Bitti.\n  Devam edeyim mi?\n✻ Baked for 14s · done 10:40 PM\n────\n❯ \n────\n"))
        self.assertFalse(asks("● Done. The tests pass.\n\n❯ \n── status ──\n"))
        # A question far above the end, and one the user typed themselves.
        self.assertFalse(asks("● Hangisi?\n  a\n  b\n  c\n  Seçtim ve bitirdim.\n❯ \n"))
        self.assertFalse(asks("● Done.\n❯ Bu neden oldu?\n"))
        self.assertFalse(asks("no prompt here?\n"))

    def test_the_news_of_a_finished_session_leaves_out_the_prompt_and_what_is_below(self):
        # As a real session showed it: in the prompt stands, in grey, a
        # message Claude Code suggests, and below it the model and the mode.
        real = (
            "⏺ meyveler.txt dosyasında 3 meyve var: elma, armut ve kiraz.\n"
            "  Sonuna muz ekleyeyim mi?\n"
            "✻ Worked for 4s · done 10:50 PM\n"
            "────────────────────────────────\n"
            "❯ evet, sonuna muz ekle\n"
            "────────────────────────────────\n"
            "  ✦ model-name │ /tmp/scratch\n"
            "  ⏵⏵ auto mode on (shift+tab to cycle)\n"
        )
        told = rex_mcp.above_the_prompt(real, 40)
        self.assertIn("Sonuna muz ekleyeyim mi?", told)
        self.assertNotIn("evet, sonuna muz ekle", told)
        self.assertNotIn("auto mode", told)
        # A message of the user's own, far above the end, stays: it is
        # part of what happened.
        long = "❯ testleri çalıştır\n" + "● satır\n" * 20 + "❯ \n"
        self.assertIn("❯ testleri çalıştır", rex_mcp.above_the_prompt(long, 40))
        # No prompt near the end: the screen as it is.
        self.assertEqual(rex_mcp.above_the_prompt("$ ls\nnotes.txt\n", 40), "$ ls\nnotes.txt")
        s, rex, clock = sessions()
        rex.looks["b1"] = [real]
        s.refresh()
        news = s._finished_news(1)
        self.assertIn("Sonuna muz ekleyeyim mi?", news)
        self.assertNotIn("evet, sonuna muz ekle", news)
        # And the user's "evet" after it is still an answer to that question.
        self.assertIsNotNone(s.told)
        # Claude's question is the last thing the model reads of the
        # terminal. After it the server says once more whose question it
        # is: in a run two tellings of eight ended "commit etmemi ister
        # misin?".
        self.assertTrue(news.endswith(rex_mcp.CLAUDE_ASKS))
        self.assertLess(news.index("Sonuna muz ekleyeyim mi?"), news.index("A note from Rex, after the terminal's text"))
        rex.looks["b1"] = [real] * 4
        self.assertTrue(s.read({"session": "1"}).endswith(rex_mcp.CLAUDE_ASKS))
        # While Claude is at work it asks nothing: the question above
        # the prompt is the user's own, or from an answer before.
        rex.status["b1"] = [{"state": "working"}]
        self.assertNotIn("A note from Rex, after", s.read({"session": "1"}))
        self.assertIn("It is working.", s.read({"session": "1"}))
        rex.status["b1"] = [{"state": "done"}]
        self.assertTrue(s.read({"session": "1"}).endswith(rex_mcp.CLAUDE_ASKS))
        # An answer that asks nothing gets no such note.
        rex.looks["b1"] = ["● Sonuna muz ekledim.\n\n❯ \n"] * 8
        self.assertNotIn("A note from Rex, after", s._finished_news(1))
        self.assertNotIn("A note from Rex, after", s.read({"session": "1"}))

    def test_a_read_says_that_the_prompt_is_not_claudes_answer(self):
        s, rex, _ = sessions()
        self.assertIn("is the prompt", s.read({"session": "1"}))
        # Not for a shell, and not where a session asks: the mark stands
        # before a choice there.
        self.assertNotIn("is the prompt", s.read({"session": "3"}))
        self.assertNotIn("is the prompt", s.read({"session": "2"}))

    def test_a_yes_begins_a_message_with_the_users_own_words(self):
        s, rex, clock = self.told()
        line = s.on_user_said({"text": "Evet."})
        self.assertEqual(line, 'a message is begun in 1. "Fix the login bug": "Evet.". It goes when you say "gönder"')
        self.assertEqual(rex.prompts["b1"], "Evet.")
        # Nothing is sent before the user's word, and then it goes.
        self.assertNotIn(("enter",), rex.keys())
        clock.now += 4
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1", s.send({"session": "1", "said": "gönder"}))
        self.assertEqual(rex.keys()[-1], ("enter",))

    def test_a_no_with_a_reason_is_the_whole_message(self):
        s, rex, clock = self.told()
        s.on_user_said({"text": "Hayır, önce coverage raporunu göster."})
        self.assertEqual(rex.prompts["b1"], "Hayır, önce coverage raporunu göster.")

    def test_after_a_read_too(self):
        s, rex, clock = sessions()
        rex.screens["b1"] = self.ASKS
        s.on_user_said({"text": "Login session'ında en son ne oldu?"})
        s.read({"session": "1"})
        clock.now += 8
        self.assertIn("a message is begun in 1", s.on_user_said({"text": "evet, commit et"}))
        self.assertEqual(rex.prompts["b1"], "evet, commit et")

    def test_after_a_session_was_shown_too(self):
        # "Login session'ını göster", and the user reads Claude's question
        # there themselves. Their "evet" is the answer to it. Another
        # session waits at a permission prompt: no key is pressed there.
        s, rex, clock = sessions()
        rex.screens["b1"] = self.ASKS
        rex.looks["b2"] = [PERMISSION] * 9
        s.on_user_said({"text": "Fix session'ını göster"})
        s.show({"session": "1"})
        clock.now += 6
        self.assertIn("a message is begun in 1", s.on_user_said({"text": "evet"}))
        self.assertEqual(rex.prompts["b1"], "evet")
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        clock.now += 4
        s.on_user_said({"text": "gönder"})
        self.assertIn("sent to 1", s.send({"session": "1", "said": "gönder"}))
        self.assertEqual([k for k in rex.keys() if k != ("enter",)], [k for k in rex.keys() if "ctrl+u" in k or "ctrl+c" in k])
        self.assertNotIn(("1",), rex.keys())

    def test_what_is_no_such_answer(self):
        # Claude's answer does not end in a question.
        s, rex, clock = self.told(screen="● Done. The tests pass.\n\n")
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual(rex.prompts["b1"], "")
        # Sentences to the app that only begin like an answer, or do not.
        for said in (
            "Tamam, peki öbürü ne durumda",
            "Evet, şimdi review session'ına bak",
            "Evet, Slack'te bu epic'in channel'ını aç",
            "Evet mi dedi?",
            "Ne demek istiyor?",
            "Commit et",
        ):
            s, rex, clock = self.told()
            self.assertEqual(s.on_user_said({"text": said}), "", said)
            self.assertEqual(rex.prompts["b1"], "", said)
            self.assertEqual(rex.typed, [], said)

    def test_only_the_first_sentence_after_the_user_was_told(self):
        s, rex, clock = self.told()
        s.on_user_said({"text": "Bir saniye düşüneyim"})
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual(rex.prompts["b1"], "")
        # And not long after.
        s, rex, clock = self.told()
        clock.now += rex_mcp.REPLY_LASTS
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual(rex.prompts["b1"], "")

    def test_not_when_the_session_is_no_longer_at_rest(self):
        for status in ([{"state": "working"}], [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]):
            s, rex, clock = self.told()
            rex.status["b1"] = status
            self.assertEqual(s.on_user_said({"text": "Evet."}), "")
            self.assertEqual(rex.prompts["b1"], "")

    def test_a_yes_to_a_question_with_choices_stays_an_answer(self):
        # Session 2 asks for a permission, and the user was told that last.
        s, rex, clock = self.told()
        rex.looks["b2"] = [PERMISSION] * 9
        s._asks_news(2)
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual(rex.prompts["b1"], "")
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "evet"}))
        # And a reply to Claude's text is no answer to the session that asks.
        s, rex, clock = self.told()
        rex.looks["b2"] = [PERMISSION] * 9
        self.assertIn("a message is begun in 1", s.on_user_said({"text": "Evet."}))
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        self.assertIn("has not answered", str(e.exception))
        self.assertNotIn(("1",), rex.keys())

    def test_the_news_of_one_session_ends_what_was_told_of_another(self):
        # The user was told that session 2 waits at a permission prompt.
        # Then they are told that Claude finished in session 1. Their
        # "evet" after that allows nothing in session 2.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        rex.screens["b1"] = "● Done. The tests pass.\n\n"
        s.sessions({})
        clock.now += 5
        s._finished_news(1)
        clock.now += 5
        s.on_user_said({"text": "evet"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "evet"})
        self.assertIn("was not about this question", str(e.exception))
        self.assertEqual(rex.keys(), [])

    def test_told_about_two_sessions_an_evet_answers_neither(self):
        # The user was told that session 1 asks. Then the model reads
        # session 2, which also ends in a question, before the user speaks.
        # Their "evet" must not go where the model looked last: which
        # session gets the answer would be the model's choice.
        s, rex, clock = self.told()
        rex.status["b2"] = [{"state": "done"}]
        rex.screens["b2"] = "● Hazır.\n\n  Deploy edeyim mi?\n\n"
        s.read({"session": "2"})
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "Evet."}), "")
        self.assertEqual((rex.prompts["b1"], rex.prompts["b2"]), ("", ""))
        self.assertEqual(rex.typed, [])
        # The same session read twice is one session.
        s, rex, clock = self.told()
        s.read({"session": "1"})
        clock.now += 5
        self.assertIn("a message is begun in 1", s.on_user_said({"text": "Evet."}))
        # After the user has spoken, a read counts anew.
        s, rex, clock = self.told()
        rex.status["b2"] = [{"state": "done"}]
        rex.screens["b2"] = "● Hazır.\n\n  Deploy edeyim mi?\n\n"
        s.on_user_said({"text": "Review session'ında en son ne oldu?"})
        s.read({"session": "2"})
        clock.now += 5
        self.assertIn("a message is begun in 2", s.on_user_said({"text": "Evet."}))
        self.assertEqual((rex.prompts["b1"], rex.prompts["b2"]), ("", "Evet."))

    def test_while_a_message_is_being_written_it_is_a_piece(self):
        s, rex, clock = self.told()
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        # Even if the user had been told of a question a moment ago.
        s.told = {"block": "b1", "said": s.said, "when": clock.now}
        clock.now += 5
        self.assertIn("added to the message", s.on_user_said({"text": "Evet, hepsini."}))
        self.assertEqual(rex.prompts["b1"], "önce testleri çalıştır. Evet, hepsini.")

    def test_more_of_the_reply_is_added_for_a_short_while_only(self):
        s, rex, clock = self.told()
        s.on_user_said({"text": "Evet."})
        clock.now += 8
        self.assertIn("added to the message", s.on_user_said({"text": "Sonra da PR aç."}))
        self.assertEqual(rex.prompts["b1"], "Evet. Sonra da PR aç.")
        # Half a minute later the user is talking to the app again: the
        # sentence is left to the model.
        clock.now += 30
        self.assertEqual(s.on_user_said({"text": "Ekrandaki hata ne?"}), "")
        self.assertEqual(rex.prompts["b1"], "Evet. Sonra da PR aç.")
        # A message begun with "şunu yaz" keeps the full minute.
        s, rex, clock = self.told()
        s.show({"session": "1"})
        s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"})
        clock.now += 30
        self.assertIn("added to the message", s.on_user_said({"text": "sonra commit et"}))


class NoAnswerHeard(unittest.TestCase):
    """One word that is no answer, right after the user was told what a
    session asks: they are shown what the app heard.

    In a call the user said "iki" to a question with two choices and the
    app heard "epic". The model called answer for the second choice, which
    was refused, and told the user that it was passing that choice on."""

    def told(self, screen=None, status=None):
        s, rex, clock = sessions()
        rex.looks["b2"] = [screen or QUESTION] * 9
        rex.status["b2"] = status or [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.sessions({})
        clock.now += 5
        return s, rex, clock

    def test_the_user_is_shown_what_was_heard(self):
        s, rex, clock = self.told()
        line = s.on_user_said({"text": "Epic."})
        self.assertEqual(
            line,
            'I heard "Epic.". 2. "Login page review" still waits for an answer: say the number of a choice or its '
            "name: 1. Kırmızı Dikkat çeker; 2. Mavi Sakin durur; 3. Type something else",
        )
        # Nothing is pressed by it, and the word answers nothing later.
        self.assertEqual(rex.keys(), [])
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "2"})
        self.assertIn("has not answered", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # The model took the word for the number of a session too, and
        # showed that one. Then the user's answer would count as said to
        # another session. The asking session itself may be shown.
        with self.assertRaises(rex_mcp.RexError) as e:
            s.show({"session": "1"})
        self.assertIn("Nothing is shown for it", str(e.exception))
        self.assertEqual(rex.fronted, 0)
        self.assertIn("showing 2.", s.show({"session": "2"}))
        # Said so that it is heard, it answers. And the next sentence may
        # show any session again.
        clock.now += 4
        self.assertEqual(s.on_user_said({"text": "iki numara"}), "")
        self.assertIn("with choice 2", s.answer({"session": "2", "said": "iki numara"}))
        self.assertIn("showing 1.", s.show({"session": "1"}))

    def test_a_number_right_after_a_question_is_its_answer_not_a_session(self):
        # The user was told the question and said "iki numara", which the
        # app heard as "2 numaralı.". The model read session 2 and told
        # the user about that session.
        for said in ("2 numaralı.", "iki", "2", "ikinci", "mavi", "ikiyi seç"):
            s, rex, clock = self.told()
            self.assertEqual(s.on_user_said({"text": said}), "", said)
            for tool in (s.read, s.show):
                with self.assertRaises(rex_mcp.RexError) as e:
                    tool({"session": "1"})
                self.assertIn('answer what 2. "Login page review" asks', str(e.exception), said)
                self.assertIn("Call answer for that session", str(e.exception))
            self.assertEqual(rex.fronted, 0)
            # The asking session itself may be read, and the answer goes through.
            self.assertIn("Login page review", s.read({"session": "2"}))
            self.assertIn("with choice 2", s.answer({"session": "2", "said": said}), said)
            # Used up: the next call for another session is not held.
            self.assertIn("Fix the login bug", s.read({"session": "1"}))

    def test_words_that_are_no_such_answer_hold_nothing(self):
        # A yes may be said to anything; a sentence that names another
        # session is about that one; a request is a request.
        for said in ("evet", "tamam", "ikinci session'ı göster", "fix session'ını oku", "bir bakar mısın", "iki dosya da olur mu"):
            s, rex, clock = self.told()
            s.on_user_said({"text": said})
            self.assertIn("Fix the login bug", s.read({"session": "1"}), said)
        # Not told of the question: a number is what the model makes of it.
        s, rex, clock = sessions()
        rex.looks["b2"] = [QUESTION] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.refresh()
        s.on_user_said({"text": "iki"})
        self.assertIn("Fix the login bug", s.read({"session": "1"}))
        # Said before the telling.
        s, rex, clock = sessions()
        rex.looks["b2"] = [QUESTION] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.on_user_said({"text": "iki"})
        clock.now += 1
        s.sessions({})
        self.assertIn("Fix the login bug", s.read({"session": "1"}))
        # A permission is answered with a yes or a no, which is left alone.
        s, rex, clock = self.told(PERMISSION, [{"state": "blocked", "kind": "permission", "updated_at": ASKED}])
        s.on_user_said({"text": "iki"})
        self.assertIn("Fix the login bug", s.read({"session": "1"}))
        # An old word.
        s, rex, clock = self.told()
        s.on_user_said({"text": "iki"})
        clock.now += rex_mcp.WORD_LASTS + 1
        self.assertIn("Fix the login bug", s.read({"session": "1"}))

    def test_a_word_that_is_an_answer_or_a_name_gets_no_line(self):
        for said in ("iki", "evet", "hayır", "tamam", "mavi", "kırmızı", "ikinci", "son", "review", "gönder"):
            s, rex, clock = self.told()
            looks = len(rex.looks["b2"])
            self.assertEqual(s.on_user_said({"text": said}), "", said)
            # And the session is not even looked at for it.
            self.assertEqual(len(rex.looks["b2"]), looks, said)
        # More than one word is a sentence for the model.
        s, rex, clock = self.told()
        self.assertEqual(s.on_user_said({"text": "epic ne demek"}), "")
        self.assertEqual(s.on_user_said({"text": "Slack'te general'ı aç"}), "")

    def test_only_a_moment_after_the_telling_and_only_while_it_is_asked(self):
        # Not told: the word is about something else.
        s, rex, clock = sessions()
        rex.looks["b2"] = [QUESTION] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.refresh()
        self.assertEqual(s.on_user_said({"text": "epic"}), "")
        # Told a while ago.
        s, rex, clock = self.told()
        clock.now += rex_mcp.HEARD_SHOWN
        self.assertEqual(s.on_user_said({"text": "epic"}), "")
        # Answered by hand in between: the session asks nothing now.
        s, rex, clock = self.told()
        rex.status["b2"] = [{"state": "working"}]
        self.assertEqual(s.on_user_said({"text": "epic"}), "")
        # Another question stands there now, which the user was not told.
        s, rex, clock = self.told()
        rex.looks["b2"] = [QUESTION.replace("Hangi renk?", "Hangi boy?")] * 9
        self.assertEqual(s.on_user_said({"text": "epic"}), "")
        # While a message is dictated the word is a piece of it.
        s, rex, clock = self.told()
        s.show({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 3
        self.assertIn("added to the message", s.on_user_said({"text": "epic"}))

    def test_a_permission_is_answered_with_yes_or_no(self):
        s, rex, clock = self.told(PERMISSION, [{"state": "blocked", "kind": "permission", "updated_at": ASKED}])
        self.assertEqual(
            s.on_user_said({"text": "event"}),
            'I heard "event". 2. "Login page review" still waits for an answer: say "evet" or "hayır"',
        )

    def test_the_line_is_in_the_language_of_the_sentence_before(self):
        # "Epic" alone looks English. The user speaks Turkish.
        s, rex, clock = sessions(lines="auto")
        rex.looks["b2"] = [QUESTION] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.on_user_said({"text": "Login session'ı ne soruyor?"})
        s.sessions({})
        clock.now += 5
        line = s.on_user_said({"text": "Epic."})
        self.assertTrue(line.startswith('Duyduğum: "Epic.". 2. "Login page review" hâlâ cevap bekliyor: seçeneğin numarasını'), line)
        # After an English sentence it is English.
        s, rex, clock = sessions(lines="auto")
        rex.looks["b2"] = [QUESTION] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.on_user_said({"text": "What does the login session ask?"})
        s.sessions({})
        clock.now += 5
        self.assertTrue(s.on_user_said({"text": "Epic."}).startswith('I heard "Epic."'))


class Speaking(unittest.TestCase):
    """The lines the user reads are in the language of their sentence."""

    def test_a_turkish_sentence_gets_a_turkish_line(self):
        s, rex, clock = sessions(lines="auto")
        s.show({"session": "1"})
        self.assertEqual(
            s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"}),
            'Mesaj başladı (1. "Fix the login bug"): "önce testleri çalıştır"',
        )
        clock.now += 5
        self.assertEqual(s.on_user_said({"text": "sonra commit et"}), 'Mesaja eklendi (1. "Fix the login bug")')
        clock.now += 5
        hint = s.on_user_said({"text": "Gönderildi, yanıtını bekliyorum."})
        self.assertTrue(hint.startswith('Mesaja eklendi (1. "Fix the login bug"). "Gönder" dediysen'), hint)
        clock.now += 5
        self.assertEqual(
            s.on_user_said({"text": "Mesaj güncellendi.", "echo": True}),
            'Mesaja eklenmedi (1. "Fix the login bug"): bu sözlerin senin olduğundan emin olunamadı. Bir kez daha söyle.',
        )

    def test_an_english_sentence_gets_the_english_line(self):
        s, rex, clock = sessions(lines="auto")
        s.show({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(s.on_user_said({"text": "Stop Claude."}), 'stopped Claude in 1. "Fix the login bug"')
        # And the same request in Turkish, as a call wrote it down.
        s, rex, clock = sessions(lines="auto")
        s.show({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(s.on_user_said({"text": "Claude Code durdur."}), 'Claude durduruldu (1. "Fix the login bug")')

    def test_what_the_model_is_told_stays_english(self):
        # The server stopped Claude on a Turkish sentence. The model calls
        # for the same sentence, and its answer is for the model.
        s, rex, clock = sessions(lines="auto")
        s.show({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        s.on_user_said({"text": "Claude'u durdur"})
        self.assertIn("stopped Claude in 1", s.interrupt({"session": "1", "said": "Claude'u durdur"}))
        # A tool's own answer too, right after a Turkish sentence.
        s, rex, clock = sessions(lines="auto")
        rex.status["b1"] = [{"state": "working"}]
        rex.status["b2"] = [{"state": "working"}]
        s.read({"session": "3"})
        s.on_user_said({"text": "Review session'ını bırak, Claude'u durdur"})
        self.assertFalse(s.turkish)

    def test_the_language_can_be_set(self):
        s, rex, clock = sessions(lines="tr")
        s.show({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        self.assertEqual(s.on_user_said({"text": "Stop Claude."}), 'Claude durduruldu (1. "Fix the login bug")')
        s, rex, clock = sessions(lines="en")
        s.show({"session": "1"})
        self.assertIn("a message is begun in 1", s.on_user_said({"text": "Claude'a şunu yaz: önce testleri çalıştır"}))

    def test_a_reply_and_a_stop_that_did_not_work(self):
        s, rex, clock = sessions(lines="auto")
        rex.screens["b1"] = "● Testler geçti.\n\n  Commit etmemi ister misin?\n\n"
        s.on_user_said({"text": "Hangi session'lar açık?"})
        s.refresh()
        s._finished_news(1)
        clock.now += 8
        self.assertEqual(
            s.on_user_said({"text": "Evet."}), 'Mesaj başladı (1. "Fix the login bug"): "Evet.". "Gönder" deyince gider'
        )
        s, rex, clock = sessions(lines="auto")
        s.show({"session": "1"})
        rex.status["b1"] = [{"state": "working"}]
        rex.deaf.add("b1")
        self.assertEqual(
            s.on_user_said({"text": "Claude'u durdur"}), 'Escape\'e basıldı (1. "Fix the login bug"), ama Claude hâlâ çalışıyor'
        )

    def test_which_sentences_are_turkish(self):
        for said in ("Claude'u durdur", "evet", "tamam", "Login olanı gönder", "şunu yaz: merhaba", "Claude Code durdur."):
            self.assertTrue(rex_mcp.looks_turkish(said), said)
        for said in ("Stop Claude", "send", "yes", "Write this: hello", ""):
            self.assertFalse(rex_mcp.looks_turkish(said), said)


class InFront(unittest.TestCase):
    """The app tells the server which window is in front, with each
    sentence. The pane the user has in front in Rex is the session they
    mean by "this", and by a message, a stop or a short reply without a
    name."""

    FRONT = {"front_app": "Rex", "front_title": "Fix the login bug — work"}

    def said(self, s, text, front=None):
        return s.on_user_said({"text": text, **(self.FRONT if front is None else front)})

    def test_the_pane_is_known_by_the_title_of_rexs_window(self):
        s, rex, _ = sessions()
        s.refresh()
        # As the real Rex writes it: the name, a dash, the group's label.
        self.assertEqual(s._titled("Fix the login bug - work"), "b1")
        self.assertEqual(s._titled("Login page review - work"), "b2")
        self.assertEqual(s._titled("Fix the login bug — work"), "b1")
        # The label of another group, a title of no pane, a label alone,
        # the two the other way round.
        for window in ("Fix the login bug - home", "Something else - work", "work", "", "work - Login page review"):
            self.assertIsNone(s._titled(window), window)
        # The whole title has to fit. A session changes its title as its
        # work goes on, and the list may be old: the pane in front is now
        # "Fix the login bug and the tests", which this server has not
        # read yet. A pane whose title only begins that, or stands in it,
        # is not the one in front.
        for window in ("Fix the login bug and the tests - work", "Again: Fix the login bug - work", "Fix the login bug, done - work"):
            self.assertIsNone(s._titled(window), window)
        # One title is part of another: each fits its own window only.
        rex.titles["b2"] = "Fix the login bug and the tests"
        s.refresh()
        self.assertEqual(s._titled("Fix the login bug - work"), "b1")
        self.assertEqual(s._titled("Fix the login bug and the tests - work"), "b2")
        # Two panes with the same title in one group: which one is not known.
        rex.titles["b2"] = "Fix the login bug"
        s.refresh()
        self.assertIsNone(s._titled("Fix the login bug - work"))

    def test_a_tab_the_user_named_is_known_by_that_name(self):
        # In a call against the real Rex the scratch session stood in a tab
        # that had been given a name. Rex's window showed that name, not the
        # pane's title, and no pane was found.
        s, rex, _ = sessions()
        s.refresh()
        for pane in s.panes.values():
            if pane["block"] == "b3":
                pane["tab_label"] = "Meyve listesi"
        self.assertEqual(s._titled("Meyve listesi — home"), "b3")
        self.assertIsNone(s._titled("Meyve listesi — work"))
        # Two panes side by side in a named tab: the one with the focus.
        for pane in s.panes.values():
            if pane["block"] in ("b1", "b2"):
                pane.update(tab_label="Sprint board", window="w1", focused=pane["block"] == "b2")
        self.assertEqual(s._titled("Sprint board — work"), "b2")
        # Neither has it, as far as the list says: which one is not known.
        for pane in s.panes.values():
            pane["focused"] = False
        self.assertIsNone(s._titled("Sprint board — work"))
        # The name of the tab and where the focus is are read from Rex, and
        # kept when one pane is read again.
        s, rex, _ = sessions()
        s.refresh()
        self.assertEqual(s._titled("Notes tab — home"), "b3")
        s._look(3)
        self.assertEqual((s.panes[3]["tab_label"], s.panes[3]["focused"]), ("Notes tab", True))
        self.assertEqual(s.on_user_said({"text": "şunu yaz: ls", "front_app": "Rex", "front_title": "Notes tab — home"})[:25], "a message is begun in 3. ")

    def test_a_title_that_changed_is_found_after_the_list_is_read_anew(self):
        # Claude Code gives a session a new title as its work goes on.
        s, rex, clock = sessions()
        s.refresh()
        rex.titles["b1"] = "Token refresh fixed"
        self.said(s, "Hangi session'lar açık?", {"front_app": "Rex", "front_title": "Token refresh fixed — work"})
        self.assertEqual(s._this(), "b1")

    def test_this_session_is_the_one_in_front(self):
        # A tool last worked with session 3. The user has session 1 in
        # front, and asks about "this" one.
        s, rex, clock = sessions()
        s.read({"session": "3"})
        self.said(s, "Slack'te bu epic'in feature channel'ını aç")
        listed = [line for line in s.sessions({}).splitlines() if "last worked with" in line]
        self.assertEqual(len(listed), 1)
        self.assertTrue(listed[0].startswith('1. "Fix the login bug"'), listed[0])
        # With another app in front nothing is known of Rex: it is the
        # session a tool last worked with again.
        self.said(s, "Hangi session'lar açık?", {"front_app": "Google Chrome", "front_title": "Fix the login bug — work"})
        listed = [line for line in s.sessions({}).splitlines() if "last worked with" in line]
        self.assertTrue(listed[0].startswith('3. "app"'), listed[0])
        # An app that does not say what is in front changes nothing.
        s, rex, clock = sessions()
        s.read({"session": "3"})
        s.on_user_said({"text": "Hangi session'lar açık?"})
        self.assertEqual(s._this(), "b3")

    def test_what_was_in_front_counts_for_half_a_minute(self):
        s, rex, clock = sessions()
        s.read({"session": "3"})
        self.said(s, "Hangi session'lar açık?")
        self.assertEqual(s._this(), "b1")
        # The next sentence comes without it, a moment later, and then late.
        clock.now += 10
        s.on_user_said({"text": "peki"})
        self.assertEqual(s._this(), "b1")
        clock.now += rex_mcp.IN_FRONT_LASTS
        s.on_user_said({"text": "peki"})
        self.assertEqual(s._this(), "b3")

    def test_a_message_without_a_name_goes_to_the_session_in_front(self):
        s, rex, clock = sessions()
        s.read({"session": "3"})
        line = self.said(s, "şunu yaz: testleri tekrar çalıştır")
        self.assertIn('a message is begun in 1. "Fix the login bug"', line)
        self.assertEqual(rex.prompts["b1"], "testleri tekrar çalıştır")
        self.assertEqual(rex.prompts["b3"], "")
        # A name in the sentence still decides.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        line = self.said(s, "review session'ına şunu yaz: merhaba")
        self.assertIn("a message is begun in 2.", line)

    def test_a_stop_without_a_name_is_for_the_session_in_front(self):
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "working"}]
        rex.status["b2"] = [{"state": "working"}]
        s.read({"session": "3"})
        self.assertEqual(self.said(s, "Claude'u durdur"), 'stopped Claude in 1. "Fix the login bug"')
        self.assertEqual(rex.status["b2"], [{"state": "working"}])

    def test_a_short_reply_goes_to_the_session_in_front(self):
        # Nobody told the user what Claude asked: they read it on the
        # screen, in the session they have in front.
        s, rex, clock = sessions()
        rex.screens["b1"] = "● Testler geçti.\n\n  Commit etmemi ister misin?\n\n"
        line = self.said(s, "evet")
        self.assertIn('a message is begun in 1. "Fix the login bug": "evet"', line)
        self.assertEqual(rex.prompts["b1"], "evet")
        # Not when Claude's answer there ends in no question.
        s, rex, clock = sessions()
        self.assertEqual(self.said(s, "evet"), "")
        self.assertEqual(rex.typed, [])
        # And a yes still allows nothing in a session that waits at a
        # prompt, whichever one is in front.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 9
        self.said(s, "evet", {"front_app": "Rex", "front_title": "Login page review — work"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])


class CallingOnTheWord(unittest.TestCase):
    """A word that sends is answered with the send call, for an app that
    makes that call itself.

    Before, the call hung on the model. In a test set about one "gönder"
    in eight got no send call: the message stayed in the prompt, and the
    user was told that it had gone."""

    def said(self, s, text, **marks):
        return s.on_user_said({"text": text, "can_call": True, **marks})

    def call(self, answer):
        self.assertIsInstance(answer, rex_mcp.Calls)
        # No line for the user: the sentence is no piece of a message.
        self.assertEqual(answer, "")
        self.assertEqual(answer.call["name"], "send")
        return answer.call["arguments"]

    def test_a_word_for_the_draft_names_its_session(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        self.assertIn("a message is begun", self.said(s, "şunu yaz: testleri çalıştır"))
        clock.now += 1
        arguments = self.call(self.said(s, "Gönder."))
        # "reason" is for the app's review card: where the message goes
        # and how it begins, in the language of the sentence.
        self.assertEqual(arguments, {
            "session": "1", "said": "Gönder.",
            "reason": 'send to 1. "Fix the login bug": "testleri çalıştır"',
        })
        # The app makes the call as the model would.
        self.assertIn("sent to 1.", s.send(arguments))
        self.assertEqual(rex.keys(), [("enter",)])
        # The model's own call for the same word finds it done.
        self.assertIn("went a moment ago", s.send({"session": "1", "said": "gönder"}))
        self.assertEqual(rex.keys(), [("enter",)])

    def test_an_app_that_makes_no_such_call_gets_none(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 1
        answer = s.on_user_said({"text": "Gönder."})
        self.assertEqual(answer, "")
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        # The word still counts for the model's call.
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder"}))

    def test_what_the_user_dictated_goes_at_once(self):
        # The user's own words need no time to be read by them: the app's
        # card gives the time to say no.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        self.said(s, "şunu yaz: testleri çalıştır")
        clock.now += 0.3
        self.assertIn("sent to 1.", s.send(self.call(self.said(s, "Gönder."))))
        # A text the model wrote a moment ago is not one they have read:
        # the word names no message then.
        s2, rex2, clock2 = sessions()
        s2.draft({"session": "1", "text": "Testleri çalıştır."})
        clock2.now += 0.3
        self.assertNotIsInstance(self.said(s2, "Gönder."), rex_mcp.Calls)
        self.assertEqual(rex2.keys(), [])

    def test_a_word_for_what_stands_typed_names_that_session(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "btw testlerin hepsi geçti mi?"
        arguments = self.call(self.said(s, "Gönder."))
        self.assertEqual(arguments["session"], "1")
        self.assertIn("sent what stood typed in the prompt of 1.", s.send(arguments))
        self.assertEqual(rex.keys(), [("enter",)])
        # Named by a word of its title, with another session in front.
        s2, rex2, clock2 = sessions()
        rex2.status["b2"] = [{"state": "idle"}]
        rex2.prompts["b2"] = "başka bir mesaj"
        s2.show({"session": "1"})
        arguments = self.call(self.said(s2, "review olanı gönder"))
        self.assertEqual(arguments["session"], "2")
        self.assertIn('sent what stood typed in the prompt of 2. "Login page review"', s2.send(arguments))

    def test_with_several_drafts_the_named_one(self):
        s, rex, clock = sessions()
        s.draft({"session": "3", "text": "ls"})
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        clock.now += rex_mcp.DICTATING + 1
        # A plain word names no draft: there is no call to make.
        self.assertNotIsInstance(self.said(s, "Gönder."), rex_mcp.Calls)
        arguments = self.call(self.said(s, "Login olanı gönder."))
        self.assertEqual(arguments["session"], "1")
        self.assertIn("sent to 1.", s.send(arguments))
        self.assertEqual(rex.prompts["b3"], "ls")

    def test_a_draft_named_by_its_tab_is_checked_against_the_names_as_they_are(self):
        def drafts(labels):
            rex, clock = TabsRex(), Clock()
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            s.draft({"session": "3", "text": "ls"})
            s.draft({"session": "1", "text": "Testleri çalıştır."})
            clock.now += rex_mcp.DICTATING + 1
            rex.labels.update(labels)
            return s, rex

        # The name of the tab says which draft, as a word of the title does.
        s, rex = drafts({})
        arguments = self.call(self.said(s, "checkout olanı gönder."))
        self.assertEqual(arguments["session"], "1")
        self.assertIn("sent to 1.", s.send(arguments))
        # The list may be minutes old. The tab has another name now, or
        # the name is another session's: the app gets no call.
        for labels in ({"w1": "billing"}, {"w1": "billing", "w3": "checkout"}, {"w3": "checkout"}):
            s, rex = drafts(labels)
            before = rex.keys()
            answer = self.said(s, "checkout olanı gönder.")
            self.assertEqual(answer, "", labels)
            self.assertNotIsInstance(answer, rex_mcp.Calls, labels)
            # It is no piece of a message either, and no word to send by.
            self.assertEqual(rex.keys(), before, labels)
            self.assertEqual(s.heard, [], labels)
            self.assertEqual((rex.prompts["b1"], rex.prompts["b3"]), ("Testleri çalıştır.", "ls"), labels)

    def test_a_name_that_moved_to_typed_text_sends_nothing(self):
        def typed(labels):
            """Session 2, in the tab named billing, has a text typed in
            its prompt, and so has session 1. No draft of this server's.
            Then the tabs are named like this."""
            rex, clock = TabsRex(), Clock()
            rex.labels = {"w1": "checkout-tests", "w2": "billing"}
            rex.status["b2"] = [{"state": "idle"}]
            rex.prompts["b1"] = "bunu silme"
            rex.prompts["b2"] = "başka bir mesaj"
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            s.show({"session": "3"})
            rex.labels.update(labels)
            return s, rex

        s, rex = typed({})
        arguments = self.call(self.said(s, "billing olanı gönder"))
        self.assertEqual(arguments["session"], "2")
        self.assertIn("sent what stood typed in the prompt of 2.", s.send(arguments))
        self.assertEqual(rex.keys(), [("enter",)])
        # The name is session 1's by now, or nobody's. The app gets no
        # call, and the model's own call finds no word to send by.
        for labels in ({"w1": "billing", "w2": "payments"}, {"w2": "payments"}, {"w1": "billing"}):
            s, rex = typed(labels)
            answer = self.said(s, "billing olanı gönder")
            self.assertEqual(answer, "", labels)
            self.assertNotIsInstance(answer, rex_mcp.Calls, labels)
            self.assertEqual(s.heard, [], labels)
            for session in ("1", "2"):
                with self.assertRaises(rex_mcp.RexError, msg=labels):
                    s.send({"session": session})
            self.assertEqual(rex.keys(), [], labels)

    def test_no_call_where_the_word_sends_nothing(self):
        # Nothing waits and nothing is typed.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        self.assertNotIsInstance(self.said(s, "Gönder."), rex_mcp.Calls)
        # The app doubts its record of the sentence.
        s.on_user_said({"text": "şunu yaz: testleri çalıştır"})
        clock.now += 3
        self.assertNotIsInstance(self.said(s, "Gönder.", echo=True), rex_mcp.Calls)
        # Said at a review card: that call is under way already.
        self.assertNotIsInstance(self.said(s, "Gönder.", at_card=True, tool="send"), rex_mcp.Calls)
        # A piece of the message.
        clock.now += 3
        piece = self.said(s, "bir de lint'e bak")
        self.assertIn("added to the message", piece)
        self.assertNotIsInstance(piece, rex_mcp.Calls)
        # The message went: the same word said once more sends no other.
        clock.now += 3
        self.assertIn("sent to 1.", s.send(self.call(self.said(s, "Gönder."))))
        clock.now += 1
        rex.prompts["b1"] = "bir şey daha"
        self.assertNotIsInstance(self.said(s, "Gönder."), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [("enter",)])
        # Said to another app, with a message waiting here.
        s2, rex2, clock2 = sessions()
        s2.show({"session": "1"})
        self.said(s2, "şunu yaz: testleri çalıştır")
        clock2.now += 3
        self.assertNotIsInstance(self.said(s2, "Slack'te mesajı gönder."), rex_mcp.Calls)
        # And a plain word after that: the session has to be named.
        clock2.now += 3
        self.assertNotIsInstance(self.said(s2, "Gönder."), rex_mcp.Calls)
        self.assertEqual(rex2.keys(), [])

    def test_the_card_says_what_goes_where_in_the_users_language(self):
        s, rex, clock = sessions("auto")
        s.show({"session": "1"})
        rex.prompts["b1"] = "btw " + "çok uzun bir mesaj " * 10
        reason = self.call(self.said(s, "Gönder."))["reason"]
        self.assertTrue(reason.startswith('Gönderiliyor (1. "Fix the login bug"): "btw çok uzun bir mesaj'), reason)
        # A long message is cut for the card.
        self.assertTrue(reason.endswith('…"'), reason)
        self.assertLess(len(reason), 140)

    def test_a_refused_card_uses_up_the_word(self):
        # The user said "gönder", the app's card came up, and they said
        # "hayır" at it. The word is good for a while: without this the
        # model's own send call, a moment later, sent the message.
        for refused in ({"text": "Hayır."}, {"text": ""}):
            s, rex, clock = sessions()
            s.show({"session": "1"})
            self.said(s, "şunu yaz: testleri çalıştır")
            clock.now += 3
            arguments = self.call(self.said(s, "Gönder."))
            self.assertEqual(s.on_user_said({**refused, "at_card": True, "tool": "send", "refused": True, "can_call": True}), "")
            with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send"):
                s.send(arguments)
            self.assertEqual(rex.keys(), [])
            # The message stands as it was, and a new word sends it.
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır")
            clock.now += 3
            self.assertIn("sent to 1.", s.send(self.call(self.said(s, "Gönder."))))
        # The same for what stands typed.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "btw testlerin hepsi geçti mi?"
        arguments = self.call(self.said(s, "Gönder."))
        s.on_user_said({"text": "Hayır.", "at_card": True, "tool": "send", "refused": True})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not said to send it"):
            s.send(arguments)
        self.assertEqual(rex.keys(), [])
        # A card of another tool that was refused takes no word away.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "btw testlerin hepsi geçti mi?"
        arguments = self.call(self.said(s, "Gönder."))
        s.on_user_said({"text": "Hayır.", "at_card": True, "tool": "answer", "refused": True})
        self.assertIn("sent what stood typed", s.send(arguments))

    def test_the_call_goes_with_the_answer(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        rex.prompts["b1"] = "btw testlerin hepsi geçti mi?"
        message = {"jsonrpc": "2.0", "id": 7, "method": "tools/call"}
        result = rex_mcp.handle(s, {**message, "params": {"name": "on_user_said", "arguments": {"text": "Gönder.", "can_call": True}}})["result"]
        self.assertFalse(result["isError"])
        self.assertEqual(result["content"], [{"type": "text", "text": ""}])
        call = result["structuredContent"]["call"]
        self.assertEqual(call["name"], "send")
        self.assertEqual(call["arguments"]["session"], "1")
        self.assertEqual(call["arguments"]["said"], "Gönder.")
        self.assertEqual(sorted(call["arguments"]), ["reason", "said", "session"])
        json.dumps(result)
        # An answer with no call has no such part.
        plain = rex_mcp.handle(s, {**message, "params": {"name": "on_user_said", "arguments": {"text": "merhaba", "can_call": True}}})["result"]
        self.assertNotIn("structuredContent", plain)


class TheWordAtTheEnd(unittest.TestCase):
    """A sentence that ends in the word that sends: "sonra commit et.
    Gönder." The app writes down as one sentence what the user said in one
    breath. The first part goes into the message and the word sends it.

    Before, the whole sentence went into the message as a piece, with the
    word at its end, and the user had to take it out and say it again."""

    ASKS = "● Testler geçti: 48 passed.\n\n  Commit etmemi ister misin?\n\n✻ Cooked for 4s · done 10:37 PM\n"

    def dictating(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        self.assertIn("a message is begun", s.on_user_said({"text": "şunu yaz: testleri çalıştır", "can_call": True}))
        clock.now += 4
        return s, rex, clock

    def told(self):
        """The user has just been told that Claude finished in session 1,
        and its answer ends in a question."""
        s, rex, clock = sessions()
        rex.screens["b1"] = self.ASKS
        s.on_user_said({"text": "Hangi session'lar açık?"})
        s.refresh()
        s._finished_news(1)
        clock.now += 8
        return s, rex, clock

    def test_which_sentences_end_in_the_word(self):
        ends = rex_mcp.ends_in_send
        self.assertEqual(ends("sonra commit et. Gönder."), ("sonra commit et.", "Gönder"))
        self.assertEqual(ends("Hayır. Gönder."), ("Hayır.", "Gönder"))
        self.assertEqual(ends("PR'ı da aç! Şimdi gönder"), ("PR'ı da aç!", "Şimdi gönder"))
        self.assertEqual(ends("Bir şey daha var mı? Bunu gönder."), ("Bir şey daha var mı?", "Bunu gönder"))
        self.assertEqual(ends("add a test. Send it."), ("add a test.", "Send it"))
        # A closing remark before the word is not part of the message.
        self.assertEqual(ends("Bu kadar. Gönder."), ("", "Gönder"))
        self.assertEqual(ends("Oldu. Gönder."), ("", "Gönder"))
        self.assertEqual(ends("That's it. Send it."), ("", "Send it"))
        self.assertEqual(ends("Tamam, bu kadar. Gönder."), ("", "Gönder"))
        self.assertEqual(ends("Tamam, testleri çalıştır. Gönder."), ("Tamam, testleri çalıştır.", "Gönder"))
        self.assertEqual(ends("Sonra commit et. Tamam. Bu kadar. Gönder."), ("Sonra commit et.", "Gönder"))
        self.assertEqual(ends("Bu kadar yeter mi? Gönder."), ("Bu kadar yeter mi?", "Gönder"))
        self.assertEqual(ends("Tamam bu kadar olsun. Gönder."), ("Tamam bu kadar olsun.", "Gönder"))
        for said in (
            # The word is part of the sentence.
            "müşteriye onay maili gönder ve bana haber ver", "Bitince raporu gönder.", "sonra commit et, gönder",
            # The last sentence says more than the word.
            "Testleri çalıştır. Sonra sonucu gönder.", "Raporu hazırla. Müşteriye gönder.",
            "Testleri çalıştır. Gönderme.", "Bitti. Gönderildi mi?",
            # Nothing stands before the word.
            "Gönder.", "Tamam, gönder.", "... Gönder.", "",
        ):
            self.assertIsNone(ends(said), said)

    def test_a_piece_and_the_word_in_one_sentence(self):
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Sonra commit et. Gönder.", "can_call": True})
        # The line says where the piece went, and the call sends.
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertIn("added to the message in 1.", answer)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Sonra commit et.")
        self.assertEqual(answer.call["name"], "send")
        self.assertEqual(answer.call["arguments"]["session"], "1")
        self.assertIn('"testleri çalıştır. Sonra commit et."', answer.call["arguments"]["reason"])
        self.assertIn("sent to 1.", s.send(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("enter",)])

    def test_with_an_app_that_makes_no_call_the_model_sends(self):
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Sonra commit et. Gönder."})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertIn("added to the message in 1.", answer)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Sonra commit et.")
        # The word counts for the model's send call.
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "gönder"}))

    def test_a_message_begun_and_sent_in_one_sentence(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        answer = s.on_user_said({"text": "Şunu yaz: testleri çalıştır. Gönder.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertIn('a message is begun in 1. "Fix the login bug": "testleri çalıştır."', answer)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır.")
        self.assertIn("sent to 1.", s.send(answer.call["arguments"]))

    def test_a_yes_to_claudes_question_and_the_word(self):
        for said in ("Evet. Gönder.", "evet, gönder", "Evet gönder", "Hayır. Gönder."):
            s, rex, clock = self.told()
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertIn("a message is begun in 1.", answer, said)
            # The line does not say that it goes on a "gönder": it goes now.
            self.assertNotIn("It goes when you say", answer, said)
            self.assertEqual(rex.prompts["b1"].casefold().rstrip("."), words_of(said)[0], said)
            self.assertIn("sent to 1.", s.send(answer.call["arguments"]), said)
            self.assertEqual(rex.keys(), [("enter",)], said)

    def test_the_word_alone_begins_no_empty_message(self):
        # Claude asked something in its text, the user was told, and says
        # "gönder" with no message anywhere. In a test call an empty
        # message was begun for it and sent.
        for said in ("gönder", "Gönder.", "Tamam gönder", "şimdi gönder", "Gönder lütfen."):
            s, rex, clock = self.told()
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertNotIn("a message is begun", answer, said)
            self.assertEqual(rex.prompts["b1"], "", said)
            self.assertEqual(rex.keys(), [], said)
            self.assertEqual(s.drafts, {}, said)
            # The model's send call is told that nothing waits.
            with self.assertRaises(rex_mcp.RexError):
                s.send({"session": "1", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # And an empty sentence is no answer to Claude.
        s, rex, clock = self.told()
        self.assertEqual(s._replies(""), "")
        self.assertEqual(s.drafts, {})

    def test_the_word_with_a_yes_is_for_the_message_that_waits(self):
        # "Evet. Gönder." with a message in the prompt: the yes is no
        # answer to anything, and the message goes as it stands.
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Evet. Gönder.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, "")
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır")
        self.assertIn("sent to 1.", s.send(answer.call["arguments"]))

    def test_a_closing_remark_before_the_word_is_no_piece(self):
        for said in ("Bu kadar. Gönder.", "Oldu. Gönder.", "Bitti, bu kadar. Gönder.", "That's it. Send it."):
            s, rex, clock = self.dictating()
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            # Nothing was added, so there is no line: the card says it.
            self.assertEqual(answer, "", said)
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır", said)
            self.assertIn("sent to 1.", s.send(answer.call["arguments"]), said)
        # With a piece before it, the piece goes in without the remark.
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Sonra commit et. Tamam, bu kadar. Gönder.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Sonra commit et.")
        # A remark with no word after it is dictated like any sentence.
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Bu kadar.", "can_call": True})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Bu kadar.")

    def test_a_sentence_to_another_app_sends_nothing_here(self):
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Slack'te kanalı aç. Gönder.", "can_call": True})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır")
        self.assertEqual(rex.keys(), [])

    def test_no_message_is_begun_and_sent_while_the_user_is_at_another_app(self):
        # Another app is in front: "Evet. Gönder." may be for that app,
        # also when Claude asked something a moment ago.
        for said in ("Evet. Gönder.", "evet, gönder"):
            s, rex, clock = self.told()
            answer = s.on_user_said({"text": said, "can_call": True, "front_app": "Slack"})
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.typed, [], said)
            self.assertEqual(rex.keys(), [], said)
        # A no begins the message, as a no alone does, without the word
        # in it. It waits for the word said once more.
        s, rex, clock = self.told()
        answer = s.on_user_said({"text": "Hayır. Gönder.", "can_call": True, "front_app": "Slack"})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertIn("It goes when you say", answer)
        self.assertEqual(rex.prompts["b1"], "Hayır.")
        self.assertEqual(rex.keys(), [])
        # The same for a message that the sentence opens.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        answer = s.on_user_said({"text": "Şunu yaz: testleri çalıştır. Gönder.", "can_call": True, "front_app": "Slack"})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır.")
        self.assertEqual(rex.keys(), [])
        # And after a sentence to another app by its name.
        # (The user is told of Claude's question once more in between.)
        for elsewhere in (True, False):
            s, rex, clock = self.told()
            told = dict(s.told)
            s.on_user_said({"text": "Slack'te genel kanalını aç" if elsewhere else "Bir saniye", "can_call": True})
            clock.now += 5
            s.told = {**told, "said": s.said, "when": clock.now}
            answer = s.on_user_said({"text": "Evet. Gönder.", "can_call": True})
            self.assertEqual(isinstance(answer, rex_mcp.Calls), not elsewhere)
            self.assertEqual(rex.typed == [], elsewhere)
        # With Rex in front it goes, as before.
        s, rex, clock = self.told()
        answer = s.on_user_said({"text": "Evet. Gönder.", "can_call": True, "front_app": "Rex"})
        self.assertIsInstance(answer, rex_mcp.Calls)

    def test_nothing_is_begun_where_the_first_part_is_for_the_model(self):
        # No message waits, nobody was told of a question, and the first
        # part opens no message: the model deals with the sentence.
        s, rex, clock = sessions()
        s.show({"session": "2"})
        for said in ("Login session'ını göster. Gönder.", "Evet. Gönder.", "Tamam. Gönder."):
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(answer, "", said)
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            clock.now += 3
        self.assertEqual(rex.typed, [])
        self.assertEqual(rex.keys(), [])
        # A sentence the app doubts is no piece and sends nothing.
        s, rex, clock = self.dictating()
        answer = s.on_user_said({"text": "Sonra commit et. Gönder.", "can_call": True, "echo": True})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır")

    def test_a_word_inside_the_piece_sends_nothing(self):
        s, rex, clock = self.dictating()
        for said in ("müşteriye onay maili gönder ve bana haber ver", "Raporu hazırla. Müşteriye gönder."):
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertIn("added to the message", answer, said)
            clock.now += 3
        self.assertIn("müşteriye onay maili gönder ve bana haber ver. Raporu hazırla. Müşteriye gönder.", rex.prompts["b1"])
        self.assertEqual(rex.keys(), [])


def words_of(said):
    return rex_mcp.words(said)


# What the answer tool says when no key is pressed: the user said no
# answer, or one for another session.
NOT_HERE = "has not answered|is not for this session"


class AnsweringOnTheWord(unittest.TestCase):
    """A session asks, the user is told, and says "evet". The server names
    its answer tool for the app to call at once: the answer does not hang
    on the model making the call."""

    ASKS = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]

    def asking(self, screen=None, status=None, told="news"):
        """Session 2 asks. `told` says how the user came to know: by this
        server's news, which the app then shows them ("news"), by a list
        of sessions that the model asked for ("list"), or not at all."""
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION if screen is None else screen] * 20
        if status is not None:
            rex.status["b2"] = status
        s.refresh()
        self.news = ""
        if told == "news":
            s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
            self.news = s.on_tick({})
            self.assertIn("[A notice from Rex.", self.news)
            # The id is the app's to keep: the model's text has none.
            self.assertIsInstance(self.news, rex_mcp.News)
            self.assertNotIn(self.news.id, self.news)
        elif told == "list":
            s.sessions({})
        clock.now += 1
        return s, rex, clock

    def say(self, s, text, shown=True, **more):
        """The user says `text`. With `shown`, it is the first thing they
        say after the app showed them the model's telling of the news."""
        args = {"text": text, "can_call": True, **more}
        if shown and self.news:
            args["after_news"] = self.news.id
        return s.on_user_said(args)

    def test_a_yes_right_after_the_telling_names_the_call(self):
        s, rex, clock = self.asking()
        answer = self.say(s, "Evet.")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, 'answer for 2. "Login page review": 1. "Yes"')
        self.assertEqual(answer.call, {"name": "answer", "arguments": {"session": "2", "said": "Evet."}})
        # Nothing was pressed and nothing used up by finding that out.
        self.assertEqual(rex.keys(), [])
        self.assertIn('answered 2. "Login page review" with choice 1: "Yes"', s.answer(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("1",)])
        # The word is used up by the call, as with a call of the model's.
        with self.assertRaises(rex_mcp.RexError):
            s.answer(answer.call["arguments"])
        self.assertEqual(rex.keys(), [("1",)])

    def test_only_the_users_last_sentence_answers(self):
        # The user was told and says "evet". The app makes no call for it
        # (`can_call` false), and they say something else. Before, a call
        # of the model's then pressed the yes: the search for their answer
        # went back past their last sentence (a security review).
        for later in (
            "dur, bekle", "bir saniye", "silmesen iyi olur", "emin değilim", "hayır, bir", "sonra bakarız",
            "teşekkürler", "billing session'ına evet", "Slack'i aç",
        ):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, "evet", can_call=False), rex_mcp.Calls)
            clock.now += 2
            self.say(s, later, shown=False, can_call=False)
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError, msg=later):
                s.answer({"session": "2", "said": "evet"})
            self.assertEqual(rex.keys(), [], later)
        # A sentence that never reaches the list of what was heard ends
        # it too: here one that the app doubts.
        s, rex, clock = self.asking()
        self.say(s, "evet", can_call=False)
        clock.now += 2
        s.on_user_said({"text": "hayır", "echo": True})
        self.assertEqual([entry[2] for entry in s.heard], ["evet"])
        clock.now += 2
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "evet"})
        self.assertEqual(rex.keys(), [])
        # The yes alone answers, for a call of the model's.
        s, rex, clock = self.asking()
        self.say(s, "evet", can_call=False)
        clock.now += 2
        self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": "evet"}))
        self.assertEqual(rex.keys(), [("1",)])
        # So it does after a sentence with no word in it, and after one
        # that approved the app's review card for this very call.
        for between in ({"text": "."}, {"text": "evet", "at_card": True, "tool": "answer"}):
            s, rex, clock = self.asking()
            self.say(s, "evet", can_call=False)
            clock.now += 2
            s.on_user_said(between)
            self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": "evet"}), between)
            self.assertEqual(rex.keys(), [("1",)], between)
        # A review card of another tool, approved by voice, is a later
        # sentence. A card that the user refused ends the yes whatever
        # its tool, also with no word said: by a button. Before, the yes
        # was pressed after each of these (a security review).
        for later in (
            {"text": "Gönder.", "at_card": True, "tool": "send"}, {"text": "tamam", "at_card": True},
            {"text": "", "at_card": True, "tool": "send", "refused": True},
            {"text": "hayır", "at_card": True, "tool": "send", "refused": True},
            {"text": "", "at_card": True, "tool": "answer", "refused": True},
            {"text": "", "at_card": True, "refused": True},
        ):
            s, rex, clock = self.asking()
            self.say(s, "evet", can_call=False)
            clock.now += 2
            s.on_user_said(later)
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError, msg=later):
                s.answer({"session": "2", "said": "evet"})
            self.assertEqual(rex.keys(), [], later)
        # Two sessions ask, and the user answers each by its name. The
        # one named last is answered. The other one's sentence is not
        # their last, and answers nothing.
        s, rex, clock = self.asking()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.screens["b1"] = PERMISSION
        s.sessions({})
        clock.now += 1
        self.say(s, "fix session'ına evet", shown=False, can_call=False)
        clock.now += 2
        self.say(s, "review session'ına evet", shown=False, can_call=False)
        clock.now += 2
        self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": "evet"}))
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "1", "said": "evet"})
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_small_word_beside_a_yes_names_no_session(self):
        # The user was not told of the question, and a small word that
        # goes with any yes stands in the title of the session that asks.
        # Before, the sentence named the session by it, and so counted as
        # said knowing of the question (a security review).
        def untold(title):
            s, rex, clock = sessions()
            rex.titles["b2"] = title
            rex.looks["b2"] = [PERMISSION] * 20
            s.refresh()
            clock.now += 1
            return s, rex, clock

        for title, said in (
            ("Great migration", "great, yes"), ("Hemen deploy", "hemen evet"), ("Güzel tema", "güzel, evet"),
            ("Fine tuning run", "fine, yes"), ("Good first issues", "good, yes"), ("Sprint plan", "plana evet"),
            ("Testleri çalıştır", "çalıştır evet"), ("Bekleyen işler", "bekleyen evet"),
            # Nor beside a word for a session, where it does not stand
            # right before it.
            ("Hemen deploy", "hemen bu session'a evet"), ("Hemen deploy", "bu session'a hemen evet"),
            ("Great migration", "the session, great, yes"),
        ):
            s, rex, clock = untold(title)
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, "had not been told", msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # Said outright, the word is a name, and so is another word of
        # the title.
        for title, said in (("Great migration", "great session'ına evet"), ("Great migration", "migration'a evet"), ("Hemen deploy", "hemen olanına izin ver")):
            s, rex, clock = untold(title)
            s.on_user_said({"text": said, "can_call": True})
            self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [("1",)], said)
        # Two sessions ask, and the user was told of both: such a word
        # says which one no more than a bare yes does.
        s, rex, clock = untold("Great migration")
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.screens["b1"] = PERMISSION
        s.sessions({})
        clock.now += 1
        self.assertNotIsInstance(s.on_user_said({"text": "great, yes", "can_call": True}), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "2", "said": "great, yes"})
        self.assertEqual(rex.keys(), [])
        # One table holds the small words for both uses.
        for word in ("great", "hemen", "sanırım", "bunu", "lütfen", "peki"):
            self.assertIn(word, rex_mcp.BESIDE_AN_ANSWER, word)
            self.assertEqual(rex_mcp.named(f"{word} evet", {1: f"{word} migration"}, rex_mcp.NAMES_NONE_UNSAID), set(), word)

    def test_an_answer_said_after_the_name_of_the_session(self):
        # People say who is to do it and then the verb: "review session'ı
        # yapsın". The verb stood where only a name or an answer may
        # stand, and nothing was pressed.
        for said, key in (
            ("review session'ı yapsın", "1"), ("review session'ı devam etsin", "1"), ("review olanı yapsın", "1"),
            ("review session'ına evet yapsın", "1"), ("review tab'ına izin ver yapsın", "1"), ("review session'ı hemen yapsın", "1"),
            ("review session'ı onu çalıştırsın", "1"), ("review session'ı yapsın evet", "1"), ("page review olanı devam etsin", "1"),
            ("login page review session'ı yapsın", "1"), ("review tabı yapsın", "1"),
            ("review session'ı yapmasın", "4"), ("review session'ı asla yapmasın", "4"), ("review session'ı kabul etmiyorum", "4"),
            ("review session'ı sakın silmesin", "4"), ("review olanı yapmasın", "4"), ("review session'ına hayır yapmasın", "4"),
            ("review session'ı hiç gerek yok", "4"), ("review session'ı yapmasın hayır", "4"),
        ):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)
            s.answer(answer.call["arguments"])
            self.assertEqual(rex.keys(), [(key,)], said)
        # With a word before the name that is no part of it, the model
        # makes the call, and the answer is taken.
        for said, key in (
            ("evet review session'ı yapsın", "1"), ("tamam review session'ı yapsın", "1"), ("peki review olanı devam etsin", "1"),
            ("bu session yapsın", "1"), ("hayır review session'ı yapmasın", "4"), ("sakın review session'ı yapmasın", "4"),
            ("yok review session'ı yapmasın", "4"),
        ):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [(key,)], said)
        # Not another session, by its name or by a name of nobody's. Not
        # with anything else after the name: what to do, when, a question,
        # a second session, a word that sends. Not where the words before
        # and after the name say two things. And not for several
        # sessions or for something in one.
        for said in (
            "fix session'ı yapsın", "billing session'ı yapsın", "foo session'ı yapsın", "fix olanı yapsın", "foo olanı yapsın",
            "diğer session yapsın", "öbür session yapsın", "evet fix session'ı yapsın", "fix ve review session'ı yapsın",
            "review session'ı testleri çalıştırsın", "review session'ı api yapsın", "review session'ı fix yapsın",
            "review session'ı sonra yapsın", "review session'ı yarın yapsın", "review session'ı her zaman yapsın",
            "review session'ı ne yapsın", "review session'ı yapsın mı", "review session'ı yapsın mı?", "review session'ı şunu yapsın",
            "review session'ı iki yapsın", "review session'ı yapsın iki", "review session'ı yapsın dedim mi",
            "review session'ı yapsın fix session'ı yapmasın", "review session'ı yapmasın fix yapsın", "review session'ı yapsın ve fix de",
            "review değil fix session'ı yapsın", "fix session'ı değil review yapsın", "bu session'a değil review'a yapsın",
            "review session'ı yapsın gönder", "review session'ı yapsın yolla", "review session'ı gönder",
            "evet review session'ı yapmasın", "tamam review session'ı yapmasın", "hayır review session'ı yapsın",
            "review session'ı yapsın hayır", "review session'ı yapmasın evet", "yapsın review session'ı yapsın",
            "sessionlar yapsın", "bütün sessionlar yapsın", "review sessionlardan yapsın", "review olanlar yapsın",
            "review session'ındaki testi yapsın", "review session'ındaki yapsın", "review olandaki yapsın", "review yapsın",
            # Handing work to a session, more than an answer to it.
            "review session'ı baksın", "review session'ı okusun", "review olanı bakabilir", "review session'ı hemen baksın",
        ):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # The words after the name, and the plain answer that they say.
        for said, after in (
            ("review session'ı yapsın", ("yapsın", "evet")), ("bu tab asla yapmasın", ("asla yapmasın", "hayır")),
            ("webhook olanı devam etsin", ("devam etsin", "evet")), ("review session'ı yapsın evet", ("yapsın evet", "evet")),
            ("review session'ı testleri çalıştırsın", ("", None)), ("yapsın", ("", None)), ("session yapsın", ("", None)),
            ("review session'ı", ("", None)), ("review session'ı yapsın?", ("", None)),
        ):
            self.assertEqual(rex_mcp.answer_after_the_name(said), after, said)
        # With no name before them, those verbs answer as before.
        for said in ("baksın", "okusun", "evet baksın"):
            self.assertEqual(rex_mcp.said_freely(said), "evet", said)
        # A sentence with a name has more in it than small words: with no
        # session named so, the app makes no call for it.
        self.assertFalse(rex_mcp.only_small_words("foo session'ı yapmasın"))

    def test_a_verb_after_the_name_answers_only_what_it_is_said_of(self):
        # A review found that each of these pressed a key: no at "review
        # session'ına dokunma", yes at "review session'ı çalıştır".
        for said in (
            # An order to the one who listens, about that session.
            "review session'ına dokunma", "review session'ı elleme", "review session'ı silme", "review session'ı çalıştırma",
            "review session'ına karışma", "review session'ı çalıştır", "review session'ı yap",
            # The session is what the verb is done to, or where.
            "review session'ına dokunmasın", "review session'ını çalıştırsın", "review session'ını silsin",
            "review session'ına gerek yok",
            # A word that only begins like the word for a session.
            "review'ı sessizce yapsın", "review'ı oturup yapsın",
        ):
            for told in ("news", "list", None):
                for screen, status in ((None, None), (PLAN, PLAN_ASKS)):
                    s, rex, clock = self.asking(screen, status, told=told)
                    self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
                    with self.assertRaises(rex_mcp.RexError, msg=said):
                        s.answer({"session": "2", "said": said})
                    self.assertEqual(rex.keys(), [], said)
        # A second review found the same orders with a plain word after
        # them, and "izin alsın", which says to get leave and gives none.
        for said in (
            "Review session'ını çalıştır, tamam.", "Review session'ı yap, olur.", "Review tabını çalıştır, tamam.",
            "Review session'ına dokunma, olmaz.", "Review session'ı izin alsın.", "Review session'ı bunun için izin alsın.",
            "Review session'ı onay alsın.",
        ):
            for told in ("news", "list", None):
                for screen, status in ((None, None), (PLAN, PLAN_ASKS)):
                    s, rex, clock = self.asking(screen, status, told=told)
                    self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
                    with self.assertRaises(rex_mcp.RexError, msg=said):
                        s.answer({"session": "2", "said": said})
                    self.assertEqual(rex.keys(), [], said)
        # An order with the session's name and no word for a session asks
        # the model to do something: it answers only what they were told.
        for said in ("Tamam, review'ı çalıştır.", "İzin ver, review session'ı alsın."):
            s, rex, clock = self.asking(told=None)
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, "had not been told what 2\\.", msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
            s, rex, clock = self.asking(told="list")
            self.say(s, said)
            s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [("1",)], said)
        # A verb after the name answers a question the user was told of.
        # The name alone does not show that they know of one: people hand
        # work to a session with the same words ("bunu review session'ı
        # düzeltsin"). The review found yes pressed at a prompt nobody
        # had told them of.
        for said, key in (
            ("review session'ı yapsın", "1"), ("review session'ı düzeltsin", "1"), ("review session'ı yazsın", "1"),
            ("review session'ı çalışsın", "1"), ("review session'ı silsin", "1"), ("review tab'ı çalıştırsın", "1"),
            ("evet, review session'ı yapsın", "1"), ("tamam, review session'ı çalıştırsın", "1"),
            ("review olanı yapmasın", "4"), ("review session'ı silmesin", "4"),
        ):
            self.assertTrue(rex_mcp.by_a_verb_only(said), said)
            s, rex, clock = self.asking(told=None)
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, "had not been told what 2\\.", msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
            s, rex, clock = self.asking(told="list")
            self.say(s, said)
            s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [(key,)], said)
        # A plain yes or no after the name answers it, told or not.
        # "Devam" is one: a prompt asks whether to proceed.
        for said, key in (
            ("review session'ına evet", "1"), ("review session'ına evet yapsın", "1"), ("review session'ı devam etsin", "1"),
            ("review olanı devam etsin", "1"), ("review session'ına izin ver", "1"), ("review session'ına hayır", "4"),
            ("review session'ına hayır yapmasın", "4"),
        ):
            self.assertFalse(rex_mcp.by_a_verb_only(said), said)
            s, rex, clock = self.asking(told=None)
            self.say(s, said)
            s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [(key,)], said)

    def test_a_dictated_sentence_with_a_name_and_a_verb_is_left_to_the_model(self):
        # While a message for another session is dictated, the app makes
        # no call for such a sentence, as for "review session'ına evet".
        for said in ("review session'ı yapsın", "review session'ı yapmasın", "review olanı devam etsin"):
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 9
            s.draft({"session": "1", "text": "Testleri çalıştır."})
            clock.now += 5
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)

    def test_a_no_in_everyday_words(self):
        # A reader tried 181 sentences. 17 refusals pressed nothing, and
        # the model asked the user again: "sakın yapmasın", "istemem",
        # "kabul etmiyorum", "gerek yok", "ona dokunmasın".
        for said in (
            "hiç yapmasın", "sakın yapmasın", "aman yapmasın", "yok yapmasın", "asla yapmasın", "sakın ha yapmasın", "istemem",
            "gerek yok", "hiç gerek yok", "bence gerek yok", "yok gerek yok", "ellemesin", "dokunmasın", "ona dokunmasın",
            "karışmasın", "kabul etmiyorum", "kabul etme", "hayır kabul etmiyorum", "onaylama", "onaylamıyorum",
            "onay vermiyorum", "onay verme", "asla", "sakın silmesin", "istemem teşekkürler",
        ):
            self.assertEqual(rex_mcp.said_freely(said), "hayır", said)
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertTrue(answer.endswith('4. "No"'), (said, str(answer)))
            self.assertEqual(rex.keys(), [], said)
            s.answer(answer.call["arguments"])
            self.assertEqual(rex.keys(), [("4",)], said)
        # A word that makes a no stronger is no answer alone, or before
        # another word. Nor is a no with a word that turns it round, with
        # a yes beside it, with a question or with another session. And
        # the words that may be about the session and not about what it
        # asks are left to the model.
        for said in (
            "yok", "sakın", "hiç", "aman", "gerek", "gerek var", "gerek yok mu", "kalsın", "dursun", "tamam vazgeç", "tamam boşver",
            "istemem demedim", "kabul etmiyorum demedim", "kabul etmiyorum değil", "sakın yapmasın deme", "hiç yapmasın mı",
            "kabul etmiyorum ama yapsın", "istemem yapsın", "gerek yok evet", "onaylama evet", "ellemesin evet", "asla evet",
            "sakın evet", "aman evet", "yok yapsın", "fix session'ı ellemesin", "billing'e dokunmasın", "yarın ellemesin evet",
            "bir şey istemem şunu yap",
        ):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # Each pair is a no by its two words, and neither word of it
        # says yes there: "kabul" alone is a yes.
        for first, seconds in rex_mcp.NO_IN_TWO.items():
            for second in seconds:
                self.assertIn(f"{first} {second}", rex_mcp.SAYS_NO)
                self.assertEqual(rex_mcp.said_freely(f"{first} {second}"), "hayır", (first, second))
        self.assertFalse(rex_mcp.SAYS_NO & rex_mcp.YES)
        self.assertFalse(rex_mcp.SAYS_NO & rex_mcp.TELLS_TO)
        self.assertFalse(rex_mcp.BEFORE_A_NO & rex_mcp.BESIDE_AN_ANSWER)

    def test_tamamdir_is_a_yes_as_tamam_is(self):
        # "Tamamdır yapsın" pressed nothing. Alone it is a loose yes, as
        # "tamam" is: people say it to show that they listen, so the
        # call is the model's.
        for said in ("tamamdır yapsın", "evet tamamdır", "tamamdır evet"):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            s.answer(answer.call["arguments"])
            self.assertEqual(rex.keys(), [("1",)], said)
        s, rex, clock = self.asking()
        self.assertNotIsInstance(self.say(s, "tamamdır"), rex_mcp.Calls)
        self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": "tamamdır"}))
        self.assertEqual(rex.keys(), [("1",)])
        for said in ("tamamdır değil", "tamamdır ama bekle", "tamamdır sonra"):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # With a word that sends it is about a message, as "tamam gönder" is.
        self.assertTrue(rex_mcp.says_send("tamamdır gönder"))
        self.assertIsNone(rex_mcp.said_freely("tamamdır gönder"))

    def test_an_answer_that_does_not_stand_at_the_end(self):
        # People say the verb after the yes, or the verb alone. Before,
        # a sentence that did not end in its answer pressed nothing. A
        # permission takes such a sentence as its plain answer.
        for said in (
            "evet yapsın", "yapsın", "evet çalıştırsın", "onu çalıştırsın", "evet bunu yap", "tamam yap", "evet hemen",
            "bunu çalıştırabilir", "devam etsin", "kabul ediyorum", "evet o zaman", "evet dedim",
        ):
            self.assertEqual(rex_mcp.said_freely(said), "evet", said)
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertTrue(answer.endswith('1. "Yes"'), (said, str(answer)))
            self.assertEqual(rex.keys(), [], said)
            s.answer(answer.call["arguments"])
            self.assertEqual(rex.keys(), [("1",)], said)
        for said in (
            "hayır teşekkürler", "yapmasın", "hayır onu silmesin", "hayır dosyayı oluşturmasın", "no thanks", "hayır dedim",
            "bunu yapmasın", "bence yapmasın", "lütfen silmesin",
        ):
            self.assertEqual(rex_mcp.said_freely(said), "hayır", said)
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertTrue(answer.endswith('4. "No"'), (said, str(answer)))
            s.answer(answer.call["arguments"])
            self.assertEqual(rex.keys(), [("4",)], said)
        # With one word before the verb, or with a loose yes, the call
        # is the model's: the tool takes the sentence.
        for said in ("evet dosyayı oluştursun", "tamam hadi", "evet touch için", "evet review session'ına", "sorun değil yapsın"):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [("1",)], said)
        # None of these is an answer. A verb turned round, a word that
        # refuses or asks, a number, a word that begins a task or sends,
        # a permission that lasts, another session, and a verb with what
        # it is to be done to: that tells the model to have it done.
        for said in (
            "evet deme", "evet demedim", "evet diyemem", "evet değil", "evet mi", "yapsın mı", "yapsın?", "ne yapsın",
            "evet ama önce testleri çalıştır", "testleri çalıştır", "tamam gönder", "evet sonra", "tamam bekle",
            "hayır demedim", "hayır diğer session", "hayır onu ben yaparım", "silme işlemi yapsın", "evet yapmasın",
            "yapsın yapmasın", "yapmasın evet", "evet hayır yapsın", "evet bir yapsın", "tamam şimdi anladım",
            "tamam şunu yap", "dur yapsın", "yapsın ama sorsun", "çalıştır bakalım", "evet her zaman", "her zaman yapsın",
            "hep yapsın", "artık sormadan yapsın", "bundan sonra yapsın", "evet fix session'ına", "yapsın fix session'ı",
            "login bug yapsın", "hayır değil",
        ):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # One word may stand before the verb or before "için", for what
        # is to be done: "dosyayı silsin evet", "commit için evet". Not
        # a word that asks, or one that says when, whether or how often.
        # Before, each of these pressed the yes, with the yes at the
        # end as well.
        for said in (
            "neden yapsın evet", "yapsın mı evet", "yarın yapsın evet", "eğer yapsın evet", "hep yapsın evet", "belki yapsın evet",
            "sadece okusun evet", "bitince yapsın evet", "gerekirse yapsın evet", "istersen yapsın evet", "önce yapsın evet",
            "yarın için evet", "belki için evet", "evet yarın yapsın", "evet eğer yapsın", "tamam belki yap", "evet hep etsin",
            "hayır yarın yapmasın",
        ):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        for said in ("dosyayı silsin evet", "commit için evet", "onun için evet", "evet commit etsin", "evet push etsin", "şimdilik yapsın evet"):
            s, rex, clock = self.asking()
            self.say(s, said, can_call=False)
            self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [("1",)], said)
        # A plan is gone on with and refused in the same way.
        s, rex, clock = self.asking(PLAN, PLAN_ASKS)
        answer = self.say(s, "evet devam etsin")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertIn("with choice 3", s.answer(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("3",)])
        s, rex, clock = self.asking(PLAN, PLAN_ASKS)
        answer = self.say(s, "hayır teşekkürler")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertIn("refused the plan", s.answer(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("escape",)])
        # A question with choices of its own is answered with a choice,
        # and with no yes.
        for said in ("evet yapsın", "yapsın", "hayır teşekkürler"):
            s, rex, clock = self.asking(QUESTION, self.ASKS)
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)
        # Two sessions ask: the sentence has to name this one, as with
        # every answer.
        def two():
            s, rex, clock = self.asking()
            rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            rex.screens["b1"] = PERMISSION
            s.sessions({})
            clock.now += 1
            return s, rex, clock

        s, rex, clock = two()
        self.say(s, "evet yapsın", shown=False)
        with self.assertRaisesRegex(rex_mcp.RexError, "Several sessions are asking"):
            s.answer({"session": "2", "said": "evet yapsın"})
        self.assertEqual(rex.keys(), [])
        s, rex, clock = two()
        self.say(s, "review'a evet yapsın", shown=False, can_call=False)
        self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": "review'a evet yapsın"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_verb_that_tells_to_do_it_is_no_word_of_another_session(self):
        # Titles are often a verb with what it is done to: "Login
        # hatasını düzelt". "Düzeltsin evet" begins like that title. It
        # is about what is asked here, and was refused as an answer for
        # the other session.
        def other(title):
            s, rex, clock = sessions()
            rex.titles["b1"] = title
            rex.looks["b2"] = [PERMISSION] * 20
            s.sessions({})
            clock.now += 1
            return s, rex, clock

        for title, said in (("Login hatasını düzelt", "düzeltsin evet"), ("Deploy pipeline", "evet deploylasın"), ("Paketi güncelle", "güncellesin")):
            s, rex, clock = other(title)
            s.on_user_said({"text": said})
            self.assertIn('with choice 1: "Yes"', s.answer({"session": "2", "said": said}), said)
            self.assertEqual(rex.keys(), [("1",)], said)
        # Its name, said as a name, is still the other session's.
        for title, said in (("Login hatasını düzelt", "düzelt session'ına evet"), ("Deploy pipeline", "deploy'a evet"), ("Deploy pipeline", "pipeline yapsın evet")):
            s, rex, clock = other(title)
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, "not for this session", msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)

    def test_a_name_of_several_words_before_olan(self):
        def titled(mine, other="Fix the login bug"):
            s, rex, clock = sessions()
            rex.titles["b1"], rex.titles["b2"] = other, mine
            rex.looks["b2"] = [PERMISSION] * 20
            s.refresh()
            clock.now += 1
            return s, rex, clock

        def answered(s, said):
            s.on_user_said({"text": said})
            return s.answer({"session": "2", "said": said})

        # The last word alone is two sessions' word. Before, only the
        # word right before "olan" was the name, and it named neither.
        s, rex, clock = titled("Rate limit review", "Size limit check")
        self.assertIn('with choice 1: "Yes"', answered(s, "rate limit olanına izin ver"))
        self.assertEqual(rex.keys(), [("1",)])
        s, rex, clock = titled("Rate limit review", "Size limit check")
        with self.assertRaisesRegex(rex_mcp.RexError, "the name is as much"):
            answered(s, "limit olanına izin ver")
        self.assertEqual(rex.keys(), [])
        # A word of the name that looks like a verb turned round:
        # "payment", "deneme". Said as the name it is the name. Before,
        # it was a word nobody vouched for, and nothing was pressed.
        for mine, said in (("Payment webhook", "payment webhook olanına izin ver"), ("Deneme ortamı kurulumu", "deneme ortamı olanına evet")):
            s, rex, clock = titled(mine)
            self.assertIn('with choice 1: "Yes"', answered(s, said), said)
            self.assertEqual(rex.keys(), [("1",)], said)
        # A small word before the name is no part of it.
        s, rex, clock = titled("Payment webhook")
        self.assertIn('with choice 1: "Yes"', answered(s, "hemen webhook olanına izin ver"))
        self.assertEqual(rex.keys(), [("1",)])
        # Nothing is pressed where a word before the name is another
        # session's, or a verb turned round that is no session's word.
        for said, why in (
            ("login webhook olanına izin ver", "not for this session"), ("silme webhook olanına izin ver", "has not answered"),
            ("yapma webhook olanına evet", "has not answered"),
        ):
            s, rex, clock = titled("Payment webhook")
            with self.assertRaisesRegex(rex_mcp.RexError, why, msg=said):
                answered(s, said)
            self.assertEqual(rex.keys(), [], said)
        # The app makes the call itself for such a name, as for one word.
        s, rex, clock = titled("Rate limit review", "Size limit check")
        s.sessions({})
        clock.now += 1
        answer = s.on_user_said({"text": "rate limit olanına izin ver", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"]["session"], "2")

    def test_a_no_and_a_place(self):
        for said, line in (("hayır", '4. "No"'), ("Hayır, izin verme.", '4. "No"'), ("izin ver", '1. "Yes"'), ("bir", '1. "Yes"')):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertTrue(answer.endswith(line), (said, str(answer)))
            self.assertEqual(rex.keys(), [], said)

    def test_the_line_is_in_the_language_of_the_sentence(self):
        s, rex, clock = sessions(lines=None)
        rex.looks["b2"] = [PERMISSION] * 20
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        self.news = s.on_tick({})
        clock.now += 1
        self.assertEqual(self.say(s, "Evet."), 'Cevap (2. "Login page review"): 1. "Yes"')

    def test_the_id_of_the_news_goes_to_the_app_beside_the_text(self):
        s, rex, clock = self.asking()
        s2, rex2, clock2 = sessions()
        rex2.looks["b2"] = [PERMISSION] * 20
        s2.refresh()
        s2.watching["b2"] = {"since": clock2.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        answer = rex_mcp.handle(s2, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "on_tick", "arguments": {}}})
        result = answer["result"]
        self.assertFalse(result["isError"])
        self.assertIn("[A notice from Rex.", result["content"][0]["text"])
        ident = result["structuredContent"]["news"]["id"]
        self.assertTrue(isinstance(ident, str) and 0 < len(ident) <= 64)
        self.assertNotIn(ident, result["content"][0]["text"])
        # News of a finished session has none: nothing is answered by it.
        s3, rex3, clock3 = sessions()
        s3.refresh()
        self.assertNotIsInstance(s3._finished_news(1), rex_mcp.News)
        s3.watching["b1"] = {"since": clock3.now, "wall": 0, "worked": True, "calm": 1, "told": None}
        answer = rex_mcp.handle(s3, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "on_tick", "arguments": {}}})
        self.assertIn("Claude has finished", answer["result"]["content"][0]["text"])
        self.assertNotIn("structuredContent", answer["result"])

    def test_an_app_that_makes_no_call_gets_none(self):
        s, rex, clock = self.asking()
        answer = s.on_user_said({"text": "Evet.", "after_news": self.news.id})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, "")
        # The model's call answers, as before.
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "Evet."}))

    def test_the_app_has_to_say_that_the_user_was_shown_the_question(self):
        # The news was given to the app, and the user spoke before the app
        # told it: this server's own record does not say that they knew.
        s, rex, clock = self.asking()
        self.assertNotIsInstance(self.say(s, "Evet.", shown=False), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # They were shown another piece of news, not this question.
        # The text of the news is no id, and neither is its start.
        for other in ("x", "", True, 1, None, "text", "head"):
            s, rex, clock = self.asking()
            other = {"text": str(self.news), "head": self.news[:200]}.get(other, other)
            answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": other})
            self.assertNotIsInstance(answer, rex_mcp.Calls, other)
        # The model got the question in a list of sessions: nothing says
        # that it told the user. Their yes is left to the model.
        s, rex, clock = self.asking(told="list")
        answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": "x"})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "Evet."}))
        # Nobody told them at all.
        s, rex, clock = self.asking(told=None)
        self.assertNotIsInstance(self.say(s, "Evet."), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "was not about this question"):
            s.answer({"session": "2", "said": "Evet."})

    def test_the_news_of_another_question_does_not_count(self):
        # The user was shown the news of one question. The session then
        # asks another, and its news is with the app, not shown yet. The
        # two pieces of news begin alike: the command stands far down.
        s, rex, clock = self.asking()
        old = self.news
        other = PERMISSION.replace("touch", "rm")
        self.assertNotEqual(PERMISSION, other)
        # (The first question was answered by hand: the session worked on.)
        rex.status["b2"] = [{"state": "working"}]
        clock.now += 2
        self.assertEqual(s.on_tick({}), "")
        rex.looks["b2"] = [other] * 20
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": "2020-01-01T00:05:00+00:00"}]
        clock.now += 2
        new = s.on_tick({})
        self.assertIsInstance(new, rex_mcp.News)
        self.assertEqual(new[:200], old[:200])
        self.assertNotEqual(new.id, old.id)
        clock.now += 1
        answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": old.id})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # Shown the new piece, their next yes is for the new question.
        clock.now += 3
        answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": new.id})
        self.assertIsInstance(answer, rex_mcp.Calls)
        # The same question asked a second time is a piece of its own too.
        s, rex, clock = self.asking()
        first = self.news
        s.watching["b2"]["told"] = None
        s.told_asks.clear()
        clock.now += 3
        again = s.on_tick({})
        self.assertEqual(str(again), str(first))
        self.assertNotEqual(again.id, first.id)
        answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": first.id})
        self.assertNotIsInstance(answer, rex_mcp.Calls)

    def test_at_another_app_a_bare_yes_names_no_call(self):
        s, rex, clock = self.asking()
        self.assertNotIsInstance(self.say(s, "Evet.", front_app="Slack"), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # And within a minute after a sentence to another app by its name.
        s, rex, clock = self.asking()
        s.on_user_said({"text": "Slack'te genel kanalını aç", "can_call": True})
        clock.now += 5
        self.assertNotIsInstance(self.say(s, "Evet."), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # With Rex in front it is named.
        s, rex, clock = self.asking()
        self.assertIsInstance(self.say(s, "Evet.", front_app="Rex"), rex_mcp.Calls)

    def test_a_word_long_after_the_telling_is_left_to_the_model(self):
        s, rex, clock = self.asking()
        clock.now += rex_mcp.HEARD_SHOWN + 5
        self.assertNotIsInstance(self.say(s, "Evet."), rex_mcp.Calls)
        self.assertIn("with choice 1", s.answer({"session": "2", "said": "Evet."}))

    def test_a_question_that_is_gone_names_no_call(self):
        s, rex, clock = self.asking()
        # The user answered by hand in the meantime.
        rex.status["b2"] = [{"state": "done"}]
        self.assertNotIsInstance(self.say(s, "Evet."), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])

    def test_the_word_for_a_tab_goes_with_a_name_as_the_word_for_a_session_does(self):
        # "Billing tab'ına izin ver", as "billing session'ına izin ver".
        for said in ("billing tab'ına izin ver", "billing tab'a evet", "billing tabına izin ver", "billing session'ına izin ver"):
            rex, clock = TabsRex(), Clock()
            rex.labels = {"w1": "checkout-tests", "w2": "billing"}
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            rex.looks["b2"] = [PERMISSION] * 20
            s.sessions({})
            clock.now += 1
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(answer.call["arguments"]["session"], "2", said)
            self.assertIn("with choice 1", s.answer(answer.call["arguments"]), said)
        # A message is begun for the session of a tab.
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.sessions({})
        clock.now += 1
        self.assertIn('a message is begun in 1. "Fix the login bug"', s.on_user_said({"text": "checkout tab'ına şunu yaz: testleri çalıştır"}))
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır")
        # And the draft in it is sent.
        self.assertEqual(rex_mcp.sends_named("checkout tab'ındakini gönder", {"a": "Fix the login bug checkout-tests", "b": "Ödeme"}), "a")
        self.assertEqual(rex_mcp.sends_named("checkout tabındaki mesajı gönder", {"a": "Fix the login bug checkout-tests", "b": "Ödeme"}), "a")
        # "Tabi" is no tab.
        self.assertIsNone(rex_mcp.TAB_WORD.fullmatch("tabi"))
        self.assertIsNone(rex_mcp.TAB_WORD.fullmatch("tablo"))

    def test_a_session_named_by_its_tab_is_checked_against_the_names_as_they_are(self):
        def asking(labels):
            """Session 2 asks, in a tab named billing, and the user was
            told by a list. Then the tabs are named like this."""
            rex, clock = TabsRex(), Clock()
            rex.labels = {"w1": "checkout-tests", "w2": "billing"}
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            rex.looks["b2"] = [PERMISSION] * 20
            s.sessions({})
            clock.now += 1
            rex.labels.update(labels)
            return s, rex

        s, rex = asking({})
        answer = s.on_user_said({"text": "billing olanına izin ver", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"]["session"], "2")
        # The tab has another name now, the name is another session's, or
        # it fits two: the app gets no call, and no key is pressed.
        for labels in ({"w2": "payments"}, {"w1": "billing", "w2": "payments"}, {"w1": "billing"}):
            s, rex = asking(labels)
            self.assertNotIsInstance(s.on_user_said({"text": "billing olanına izin ver", "can_call": True}), rex_mcp.Calls, labels)
            self.assertEqual(rex.keys(), [], labels)

    def test_a_sentence_that_names_another_session_answers_nothing_here(self):
        # One session asks, and the user was told. "Checkout session'ına
        # evet" names another one: it is no yes to the question here,
        # whoever makes the call.
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.looks["b2"] = [PERMISSION] * 20
        s.sessions({})
        clock.now += 1
        self.assertNotIsInstance(s.on_user_said({"text": "checkout session'ına evet", "can_call": True}), rex_mcp.Calls)
        # The model is told why, and which session asks.
        with self.assertRaisesRegex(rex_mcp.RexError, r"is not for this session \(\"checkout session'ına evet\"\): \"checkout\" is a word of 1\. \"Fix the login bug\", in the tab named \"checkout-tests\", and not of this session\. Nothing was pressed.*2\. \"Login page review\" is the one that asks"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # A plain yes after that is one.
        clock.now += 1
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])
        # A word of a choice is no name of a session. Sessions and
        # choices are both called after the work: "mavi" picks the choice
        # "Mavi", also where another session's tab is named "mavi-tema".
        rex, clock = TabsRex(), Clock()
        rex.labels = {"w1": "mavi-tema", "w2": ""}
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.looks["b2"] = [QUESTION] * 20
        s.sessions({})
        clock.now += 1
        s.on_user_said({"text": "mavi olsun"})
        self.assertIn('with choice 2: "Mavi Sakin durur"', s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("2",)])
        # A word that is no choice names the other session, as before.
        rex, clock = TabsRex(), Clock()
        rex.labels = {"w1": "tema", "w2": ""}
        rex.status["b2"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.looks["b2"] = [QUESTION] * 20
        s.sessions({})
        clock.now += 1
        s.on_user_said({"text": "tema session'ında birinci"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def told_of(self, labels=None, screen=PERMISSION, status=None):
        """Session 2, "Login page review", asks, and the user was told by
        a list. Session 1 is "Fix the login bug" in the tab
        "checkout-tests", session 3 a shell in the tab "Notes tab"."""
        rex, clock = TabsRex(), Clock()
        rex.labels.update(labels or {})
        if status is not None:
            rex.status["b2"] = status
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        rex.looks["b2"] = [screen] * 20
        s.sessions({})
        clock.now += 1
        return s, rex, clock

    def test_a_sentence_about_another_session_is_no_answer_however_it_says_so(self):
        refused = (
            # The name of another session's tab, with and without a word for a session.
            "checkout session'ına evet", "checkout'a evet", "notes olanına izin ver",
            # A name that is nobody's, where the sentence says that it names a session.
            "foo session'ına evet", "api tab'ına evet", "foo olanına izin ver",
            # The place of another session in the list, or of another tab.
            "üçüncü session'a evet", "3. session'a evet", "son session'a evet", "birinci tab'a evet", "birinci sekmeye evet",
        )
        for said in refused:
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        pressed = (
            # After the word for a session, a word for what is asked there says nothing of which session.
            "review session'ındaki soruya evet de", "review session'ı izin istiyor evet", "page review session'ındaki komuta izin ver",
            "review session'ındaki izni ver", "soran session'a evet", "izin isteyen session'a evet",
            "evet", "bekleyen session'a evet", "bu session'a izin ver", "review session'ına evet", "login page olanına izin ver",
            "ikinci session'a evet", "2. session'a evet", "ikinci tab'a evet", "son tab'a evet", "login page review session'ına evet",
        )
        for said in pressed:
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "2"}), said)
            self.assertEqual(rex.keys(), [("1",)], said)

    def test_a_number_after_a_word_for_a_session_is_no_number_of_a_choice(self):
        # Session 2 asks, in tab 2 of 2. "Session 1" says which session.
        # Before, its 1 picked the first choice: "hayır, session 1" was a
        # yes here.
        refused = (
            "yes to session 1", "yes, tab 1", "session 3'e evet", "hayır, session 1", "sekme 1'e evet", "evet session 1",
            # With a small word in between, with a number past the choices, and with a name.
            "hayır, session numara 1", "yes to session number 1", "session yedi'ye evet", "yedinci session'a evet", "session foo'ya evet",
            # After a word with an ending, a number with one is still the session's.
            "session'lardan 3'e evet", "sekmelerden 1'e evet",
            # A number in two words, a name with no ending, and words that this server cannot read.
            "session on bir'e evet", "session yirmi iki evet", "session foo evet", "review yapan session'a evet",
        )
        for said in refused:
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # This session's own place: the sentence is read without it.
        for said, key in (("session 2'ye evet", "1"), ("sekme 2'ye hayır", "4"), ("tab 2'ye evet", "1"), ("session numara 2'ye evet", "1"), ("session review'a evet", "1"), ("session'lardan 2'ye evet", "1"), ("sekmelerden 2'ye evet", "1"), ("peki bu session'a evet", "1")):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn(f"with choice {key}", s.answer({"session": "2"}), said)
            self.assertEqual(rex.keys(), [(key,)], said)
        # With its own place and nothing but that number, it is no answer.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "session 2"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # After a word with an ending, the number is the choice's.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "review session'ına bir"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        # What says which session, in each kind of sentence.
        for said, which in (
            ("review session'ına bir", [(0, "review", "session")]),
            ("review session'ına 2'yi seç", [(0, "review", "session")]),
            ("session 3'e evet", [(1, "3'e", "session")]),
            ("yes to session 1", [(3, "1", "session")]),
            ("hayır, session numara 1", [(3, "1", "session")]),
            # After a form that does not say where the answer goes, a number is the session's.
            ("session'ın iki", [(1, "iki", "session")]),
            ("session'lardan 3'e evet", [(1, "3'e", "session")]),
            # Each place with the word it belongs to.
            ("tab 3'teki session'a evet", [(1, "3'teki", "tab")]),
            ("session 3 tab 2'ye evet", [(1, "3", "session"), (3, "2'ye", "tab")]),
            ("üçüncü tab'daki session'a evet", [(0, "üçüncü", "tab")]),
            ("session on bir'e evet", [(1, "on", "session"), (2, "bir'e", "session")]),
            ("bekleyen session'a evet", []),
            ("bu session'a tabii ki evet", []),
        ):
            self.assertEqual(rex_mcp.says_which(said), which, said)
        # "Tabi ki evet" has no word for a tab in it.
        for said in ("evet", "tabi ki evet", "tabii evet"):
            self.assertIsNone(rex_mcp.says_which(said), said)
        # A number after such a form picks no choice.
        for said in ("session'ın bir", "sessions 1", "session'dan bir"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)

    def test_an_answer_for_a_session_that_asks_nothing_names_the_one_that_asks(self):
        # Session 2 asks a permission. The model calls answer for session 1, which the user named.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "checkout session'ına evet"})
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "1"})
        refusal = str(e.exception)
        self.assertIn('1. "Fix the login bug" is not asking anything now', refusal)
        self.assertIn('The session that asks is 2. "Login page review"', refusal)
        self.assertIn("ask whether their answer is for it", refusal)
        self.assertEqual(rex.keys(), [])
        # The plain yes that follows is taken for the session that asks.
        clock.now += 5
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])
        # With no other session asking, the refusal says only that.
        s, rex, clock = self.told_of()
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "1"})
        self.assertIn("The session that asks is 2.", str(e.exception))
        for pane in s.panes.values():
            pane["blocked"] = False
        self.assertEqual(s._who_asks(1), "")
        # With more than three asking, the model is sent to the list.
        for pane in s.panes.values():
            pane["blocked"] = True
        s.panes.update({n: dict(s.panes[2], block=f"x{n}") for n in (7, 8, 9)})
        self.assertIn("5 other sessions are asking: call sessions", s._who_asks(1))

    def test_a_word_after_the_word_for_a_session_says_which_one_too(self):
        # Session 2 is "Login page review", session 1 "Fix the login bug". No session is called "api" or "foo".
        refused = (
            "session'lardan api'ye evet", "sekmelerden foo'ya evet", "session'lardan login'e evet", "bu session'a değil, api'ye evet",
            "review session'ı değil evet", "review session'ına bak foo'ya evet", "session'lardan soruya evet",
        )
        for said in refused:
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # The question in a session is where the answer goes: the number is the answer.
        asks = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s, rex, clock = self.told_of(screen=QUESTION, status=asks)
        s.on_user_said({"text": "review session'ındaki soruya iki"})
        self.assertIn("with choice 2", s.answer({"session": "2"}))

    def test_every_word_that_refuses_keeps_a_yes_from_being_picked(self):
        for said in ("vazgeç, bir", "don't, one", "dur, bir", "bekle evet", "bir değil", "sakın evet", "birinci hariç", "yok, bir"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        asks = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        for said in ("mavi vazgeç", "mavi değil", "mavi kalsın", "mavi istemem"):
            s, rex, clock = self.told_of(screen=QUESTION, status=asks)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # The other apostrophe.
        self.assertEqual(rex_mcp.words("Don’t, one"), ["don't", "one"])
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "don’t, one"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # A choice that begins with a word of the wide list is not one that refuses.
        skips = QUESTION.replace("Kırmızı", "Skip tests and deploy")
        for said in ("hayır, bir", "skip olmaz", "vazgeç, birinci"):
            s, rex, clock = self.told_of(screen=skips, status=asks)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        self.assertFalse(rex_mcp.refuses("Skip tests and deploy"))
        # Its own name still picks it.
        s, rex, clock = self.told_of(screen=skips, status=asks)
        s.on_user_said({"text": "skip tests"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertTrue(rex_mcp.refuses("Don’t ask again"))
        # In a permission a number picks only where every other word is a known one.
        for said in ("onaylama, bir", "etme bir", "kabul etmiyorum bir", "foo bar bir", "bunu çalıştırmasın bir", "checkout'u bırak bir"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        for said in ("bir", "bir numaralı seçenek", "review session'ında bir numaralı seçeneği seç", "login page review için birinci seçenek", "evet bir"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "2"}), said)
        # "Sorun değil" refuses nothing.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "sorun değil evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertTrue(rex_mcp.says_no("sorun değil ama hayır"))
        # A verb turned round before a yes grants nothing, whatever the verb.
        for said in ("çalıştırmasın evet", "silme evet", "bunu yapmayın tamam", "dosyayı silmesin izin ver", "it shouldn't yes", "bekleyin, bir", "beklesin bir", "göndermeyecek evet"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # So does any sentence with a word this server does not know.
        for said in ("silmesen iyi olur", "çalıştırmasak olur", "silmemeni istiyorum tamam", "sonra yaparız tamam", "foo evet", "bıraksın evet"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # A verb that tells to do it is one of a closed list, and stands beside no number.
        for said in ("reddetsin, bir", "reddetsin tamam", "engellesin evet", "dursunlar tamam", "yapsın, bir", "let it go ok", "go ahead foo yes"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # A verb turned round names no choice that is not turned round.
        deletes = QUESTION.replace("Kırmızı", "Sil").replace("Mavi", "Sakla")
        for said in ("silme", "silme, bir", "silmesin", "reddetsin, bir"):
            s, rex, clock = self.told_of(screen=deletes, status=asks)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        self.assertEqual(rex_mcp.by_its_name("silme", ["Sil", "Sakla"]), None)
        self.assertEqual(rex_mcp.by_its_name("sil", ["Sil", "Sakla"]), 0)
        self.assertEqual(rex_mcp.by_its_name("deneme", ["Deneme ortamı", "Canlı"]), 0)
        # In a question with choices of its own, a verb turned round picks nothing either.
        for said in ("maviyi seçme", "seçme, bir", "mavi olmasın", "kullanma ikinci"):
            s, rex, clock = self.told_of(screen=QUESTION, status=asks)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        for said, key in (("mavi olsun", "2"), ("maviyi seç", "2"), ("ikinci olsun", "2"), ("kırmızı", "1")):
            s, rex, clock = self.told_of(screen=QUESTION, status=asks)
            s.on_user_said({"text": said})
            self.assertIn(f"with choice {key}", s.answer({"session": "2"}), said)
        # A choice whose own name reads as such a verb is still picked by it.
        named = QUESTION.replace("Kırmızı", "Deneme ortamı")
        s, rex, clock = self.told_of(screen=named, status=asks)
        s.on_user_said({"text": "deneme"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        # Boxes to tick, and the answers handed in.
        s, rex, clock = self.told_of(screen=several(), status=SEVERAL_ASKS)
        s.on_user_said({"text": "muzu ekleme ve çilek"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2", "said": "muzu ekleme ve çilek"})
        self.assertEqual(rex.keys(), [])
        s, rex, clock = self.told_of(screen=REVIEW, status=asks)
        s.on_user_said({"text": "yollamasın evet"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # Words this server knows before a yes stay.
        for said in (
            "bunu yapsın evet", "tamam devam etsin evet", "çalıştırsın izin ver", "dosyalar için evet", "bekleyen session'a evet",
            "dosyayı silsin evet", "push etsin evet", "sorun değil evet", "sanırım evet", "iyi olur", "commit için evet",
        ):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "2"}), said)
        # A word of this session's name that reads as a verb turned round: only where it names the session.
        s, rex, clock = self.told_of({"w2": "silme-islemi"})
        s.on_user_said({"text": "silme, bir"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        s, rex, clock = self.told_of({"w2": "silme-islemi"})
        s.on_user_said({"text": "silme session'ına evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        # Only the first word of a choice is its name beside a word that takes back.
        self.assertEqual(rex_mcp.by_its_name("wait", ["Deploy now, don't wait", "Hold"]), None)
        self.assertEqual(rex_mcp.by_its_name("stop", ["Continue and never stop", "Pause"]), None)
        self.assertEqual(rex_mcp.by_its_name("stop", ["Continue", "Stop here"]), 1)
        # "İzni verme" is the no that "izin verme" is.
        self.assertEqual(rex_mcp.the_answer("izni verme"), ["izin verme"])
        self.assertTrue(rex_mcp.says_no("mavi izni verme"))
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "izni verme"})
        self.assertIn("with choice 4", s.answer({"session": "2"}))

    def test_a_name_said_outright_has_to_be_this_sessions_alone(self):
        # Session 2 is "Login page review", session 1 "Fix the login bug".
        refused = (
            # "Logistics" begins like "login", and is another word.
            "logistics session'ına evet", "logistics olanına izin ver",
            # "Login" is a word of both sessions. Only one of them asks, and it still names neither.
            "login session'ına evet", "login olanına izin ver",
        )
        for said in refused:
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # With a word that is this session's alone, the words together name it.
        for said in ("login page session'ına evet", "review'ın session'ına evet", "page olanına izin ver"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "2"}), said)
        self.assertEqual([rex_mcp.fits_name(word, "Kargo takip ekranı") for word in ("takip", "takibi", "takibine", "takım", "tak", "ekran", "ekranına")], [2, 1, 1, 0, 0, 1, 1])
        self.assertEqual(rex_mcp.fits_name("logistics", "Login page review"), 0)

    def test_a_name_with_a_sign_in_it_is_called_by_its_parts(self):
        # A tab called "billing-reports": "reports" is a word of its name.
        s, rex, clock = self.told_of({"w2": "billing-reports"})
        self.assertEqual(s._called(s.panes[2]), "Login page review billing-reports billing reports")
        self.assertEqual(rex_mcp.named("reports olanı", {n: s._called(p) for n, p in s.panes.items()}), {2})
        s.on_user_said({"text": "reports session'ına evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        # In another session's tab it makes the sentence one about that session.
        s, rex, clock = self.told_of({"w1": "billing-reports"})
        s.on_user_said({"text": "reports'a evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_tabi_is_a_tab_only_after_a_place_or_a_name(self):
        # Session 2 is in tab 2 of 2.
        for said in ("üçüncü tabı onayla", "3. tabı onayla", "üçüncü tabi onayla", "checkout tabı onayla"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        for said in ("ikinci tabı onayla", "tabi ki evet", "tabi evet"):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "2"}), said)

    def test_a_no_with_a_number_that_picks_a_yes_picks_nothing(self):
        # "Hayır, bir": before, the number won, and the first choice is a yes.
        for said in ("hayır, bir", "hayır birinci", "izin verme, bir"):
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # A no with the number of the no is one.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "hayır, dört"})
        self.assertIn("with choice 4", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("4",)])
        # Where several answers are handed in, the first choice hands
        # them in: a no with its number does not.
        asks = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s, rex, clock = self.told_of(screen=REVIEW, status=asks)
        s.on_user_said({"text": "hayır, bir"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # In a question with choices of its own, a no with a place picks
        # none. Nor does a no with a name: "mavi olmaz" is no "Mavi".
        for said in ("hayır, ikinci", "mavi hayır", "mavi olmaz", "mavi istemiyorum", "kırmızı iptal"):
            s, rex, clock = self.told_of(screen=QUESTION, status=asks)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # A no is no name of a choice that has the word in it.
        proceeds = QUESTION.replace("Kırmızı", "Proceed with no tests").replace("Mavi", "Stop here")
        s, rex, clock = self.told_of(screen=proceeds, status=asks)
        s.on_user_said({"text": "no"})
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        self.assertEqual(rex_mcp.by_its_name("no", ["Proceed with no tests", "Stop here"]), None)
        self.assertEqual(rex_mcp.by_its_name("no tests", ["Proceed with no tests", "Stop here"]), None)
        self.assertEqual(rex_mcp.by_its_name("stop", ["Proceed with no tests", "Stop here"]), 1)
        # A choice that refuses is still picked by its name.
        self.assertEqual(rex_mcp.by_its_name("cancel", ["Place the order", "Cancel the order"]), 1)
        self.assertEqual(rex_mcp.by_its_name("iptal", ["Siparişi ver", "İptal et"]), 1)
        # Boxes to tick: a no ticks none.
        for said in ("çilek olmaz", "muz hayır ve çilek", "hayır muz", "hayır tamam"):
            s, rex, clock = self.told_of(screen=several(), status=SEVERAL_ASKS)
            s.on_user_said({"text": said})
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)

    def test_a_place_is_the_tabs_or_the_lists_by_the_word_it_stands_with(self):
        def third_asks():
            """Session 3 asks: the third in the list, in tab 1 of 1."""
            rex, clock = TabsRex(), Clock()
            rex.programs["b3"] = "claude"
            rex.status["b2"] = [{"state": "idle"}]
            rex.status["b3"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            rex.looks["b3"] = [PERMISSION] * 20
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            s.sessions({})
            self.assertEqual((s.panes[3]["tab"], s.panes[3]["blocked"]), (1, True))
            clock.now += 1
            return s, rex

        for said in ("tab 3'teki session'a evet", "session 3 tab 2'ye evet", "session 1'e evet", "üçüncü tab'a evet", "tab 3'e evet", "birinci session'a evet"):
            s, rex = third_asks()
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "3"})
            self.assertEqual(rex.keys(), [], said)
        for said in ("tab 1'deki session'a evet", "session 3'e evet", "session 3 tab 1'e evet", "üçüncü session'a evet", "birinci tab'a evet"):
            s, rex = third_asks()
            s.on_user_said({"text": said})
            self.assertIn("with choice 1", s.answer({"session": "3"}), said)
            self.assertEqual(rex.keys(), [("1",)], said)

    def test_a_short_name_names_its_own_session_only_as_it_stands(self):
        # A tab called "api". "Api session'ına evet" is for it.
        s, rex, clock = self.told_of({"w2": "api"})
        s.on_user_said({"text": "api session'ına evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])
        # It is another session's tab: no answer here.
        for said in ("api session'ına evet", "session api'ye evet", "ap session'ına evet"):
            s, rex, clock = self.told_of({"w1": "api"})
            s.on_user_said({"text": said})
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # Two sessions have it: it names neither.
        s, rex, clock = self.told_of({"w1": "api tests", "w2": "api"})
        s.on_user_said({"text": "api session'ına evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # It was the other session's when the sentence was said, and is
        # this one's by the time the model calls.
        s, rex, clock = self.told_of({"w1": "api"})
        s.on_user_said({"text": "api session'ına evet"})
        rex.labels.update({"w1": "payments", "w2": "api"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_the_place_before_olana_is_a_sessions_in_a_permission(self):
        # "Üçüncü olana evet": a yes for the third one, and this is the second.
        for said in ("üçüncü olana evet", "birinci olana izin ver", "birinci olanı evet", "birinci olanı seç", "üçüncü olan"):
            s, rex, clock = self.told_of()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "ikinci olana evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])
        # This session's place before "olan" is no number of a choice either.
        s, rex, clock = self.told_of()
        s.on_user_said({"text": "ikinci olanı seç"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # With a word for a choice, the place is the choice's.
        for said, key in (("bir numaralı olan", "1"), ("dört numaralı olan", "4")):
            s, rex, clock = self.told_of()
            s.on_user_said({"text": said})
            self.assertIn(f"with choice {key}", s.answer({"session": "2"}), said)
            self.assertEqual(rex.keys(), [(key,)], said)
        # In a question with choices of its own, the place is the choice's.
        asks = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s, rex, clock = self.told_of(screen=QUESTION, status=asks)
        s.on_user_said({"text": "birinci olanı seç"})
        self.assertIn('with choice 1: "Kırmızı Dikkat çeker"', s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_the_names_are_kept_as_they_were_when_the_sentence_came(self):
        # The tab of session 1 was "billing" when the user was told, and
        # is named anew. The sentence comes with Rex in front and a title
        # that fits no pane, so the server reads Rex anew before it deals
        # with the sentence. What the sentence spoke of is kept from
        # before that reading.
        s, rex, clock = self.told_of({"w1": "billing"})
        rex.labels["w1"] = "payments"
        clock.now += 10
        s.on_user_said({"text": "billing'e evet", "front_app": "Rex", "front_title": "payments - work"})
        self.assertEqual(s.panes[1]["tab_label"], "payments")
        self.assertIn("billing", s.spoke_of["billing'e evet"][0]["b1"])
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # Said once more, now that the name is gone: it keeps what it
        # fitted the first time.
        clock.now += 1
        s.on_user_said({"text": "billing'e evet"})
        self.assertEqual(["billing" in names["b1"] for names in s.spoke_of["billing'e evet"]], [True, False])
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # A sentence that this server has no such record of answers nothing.
        s, rex, clock = self.told_of()
        s.hears, s.heard = True, [(clock.now, s.wall(), "evet", s.worded)]
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_small_words_name_no_session(self):
        titles = {1: "Login için test yaz", 2: "Ödeme sayfası"}
        # "İçin" stands in one title only, and names nothing.
        self.assertEqual(rex_mcp.named("commit için evet", titles), set())
        self.assertEqual(rex_mcp.speaks_of("bunun için daha sonra evet", titles), [])
        self.assertEqual(rex_mcp.named("login için evet", titles), {1})
        self.assertEqual(rex_mcp.named("içindekiler", {1: "İçindekiler sayfası", 2: "Login için test"}), {1})

    def test_a_small_word_names_no_session_and_tells_nobody_of_a_question(self):
        # Session 2 asks, in a tab called "Just fix it". The user was not
        # told. "Just yes" names no session, so it is no answer to a
        # question they do not know of.
        for label, said in (("Just fix it", "just yes"), ("Also check", "also yes"), ("More logs", "more evet")):
            rex, clock = TabsRex(), Clock()
            rex.labels["w2"] = label
            s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
            rex.looks["b2"] = [PERMISSION] * 20
            s.refresh()
            self.assertEqual(rex_mcp.named(said, {n: s._called(p) for n, p in s.panes.items()}), set(), said)
            clock.now += 1
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
            self.assertEqual(s.told_asks.get("b2", {}).get("news"), None, said)
        # The same word in another session's tab: a sentence with it is
        # about that tab, and no answer here.
        s, rex, clock = self.told_of({"w1": "More"})
        s.on_user_said({"text": "more evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_a_small_word_that_is_a_whole_name_still_refuses(self):
        # A tab called "sonra". The word names no session, so nothing is
        # done there by it. But "sonraya evet" is about that tab, and it
        # is no yes to the session that asks.
        s, rex, clock = self.told_of({"w1": "sonra"})
        titles = {n: s._called(p) for n, p in s.panes.items()}
        self.assertEqual(rex_mcp.named("sonraya evet", titles), set())
        self.assertEqual([word for word, _ in rex_mcp.speaks_of("sonraya evet", titles)], ["sonraya"])
        s.on_user_said({"text": "sonraya evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # Said as it is, the small word is no name. ("Sonra" may put the
        # yes off, so it grants nothing either: the user is asked again.)
        s, rex, clock = self.told_of({"w1": "sonra"})
        self.assertEqual(rex_mcp.speaks_of("sonra evet", {n: s._called(p) for n, p in s.panes.items()}), [])
        s.on_user_said({"text": "sonra evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # The same with a small word that puts nothing off.
        s, rex, clock = self.told_of({"w1": "şimdi"})
        s.on_user_said({"text": "şimdi evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_word_that_fits_two_other_sessions_is_no_answer_here(self):
        # "Billing" names neither of the two, and it is still not this one.
        s, rex, clock = self.told_of({"w1": "billing-api", "w3": "billing-web"})
        self.assertEqual(rex_mcp.named("billing'e evet", {n: s._called(p) for n, p in s.panes.items()}), set())
        s.on_user_said({"text": "billing'e evet"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_a_name_that_is_gone_since_the_sentence_was_heard_still_counts(self):
        # "Billing'e evet" spoke of session 1 when it was said. Its tab
        # has another name by the time the model calls.
        s, rex, clock = self.told_of({"w1": "billing"})
        s.on_user_said({"text": "billing'e evet"})
        rex.labels["w1"] = "payments"
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        # A plain yes after that is one, and the record of the old
        # sentence does not stand in its way.
        clock.now += 1
        s.on_user_said({"text": "evet"})
        self.assertIn("with choice 1", s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_word_of_a_permissions_choice_is_still_the_name_of_a_session(self):
        # The choices of a permission hold words of the work, and so do
        # the names of sessions. A yes is given to this session only.
        screen = PERMISSION.replace("always allow access to", "always allow checkout access to")
        self.assertIn("checkout", rex_mcp.choices(screen)[0][1])
        for said in ("checkout session'ına evet", "checkout'a evet", "checkout olanına izin ver"):
            s, rex, clock = self.told_of(screen=screen)
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE, msg=said):
                s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [], said)
        # In a question with choices of its own, a choice is picked by its
        # name, but not in a sentence with a word for a session.
        asks = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s, rex, clock = self.told_of({"w1": "mavi-tema"}, screen=QUESTION, status=asks)
        s.on_user_said({"text": "mavi session'ına birinci"})
        with self.assertRaisesRegex(rex_mcp.RexError, NOT_HERE):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])
        s, rex, clock = self.told_of({"w1": "mavi-tema"}, screen=QUESTION, status=asks)
        s.on_user_said({"text": "mavi olanı seç"})
        self.assertIn('with choice 2: "Mavi Sakin durur"', s.answer({"session": "2"}))
        self.assertEqual(rex.keys(), [("2",)])

    def test_a_call_that_the_app_revoked_takes_the_word_back(self):
        # Stop, or a typed message, before the app made the call.
        s, rex, clock = self.asking()
        answer = self.say(s, "Evet.")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(s.on_user_said({"text": "Evet.", "at_card": True, "tool": "answer", "refused": True}), "")
        with self.assertRaisesRegex(rex_mcp.RexError, "has not answered"):
            s.answer({"session": "2", "said": "Evet."})
        self.assertEqual(rex.keys(), [])

    def test_the_session_named_with_the_answer(self):
        # The user was told at some time, here by a list. No news is
        # needed: their sentence says which session they answer.
        for said, line in (("Login page'e evet de", '1. "Yes"'), ("review olanına izin ver", '1. "Yes"'), ("review session'ına hayır", '4. "No"')):
            s, rex, clock = self.asking(told="list")
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertTrue(answer.endswith(line), (said, str(answer)))
            self.assertEqual(answer.call["arguments"]["session"], "2", said)
        # A name does not stand in for the telling.
        s, rex, clock = self.asking(told=None)
        self.assertNotIsInstance(s.on_user_said({"text": "review olanına izin ver", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])
        # More than a name and an answer is left to the model.
        for said in ("review'a bir bak, evet", "review olanı sonra, evet", "review session'ına tamam", "review olanına okay"):
            s, rex, clock = self.asking(told="list")
            answer = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)

    def test_words_before_the_answer_leave_it_to_the_model(self):
        # "Fix" and "login" name no session here: one is short, the other
        # stands in two titles. The yes may be for the session that does
        # not ask.
        for said in ("Fix session'ına evet de", "Login session'ına evet de", "şuna evet de", "bence evet"):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)

    def test_a_loose_yes_is_left_to_the_model(self):
        # "Tamam..." is also what one says while thinking. The model hears
        # how it was said.
        for said in ("tamam", "Okay.", "olur", "tamam olur"):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)
            # The tool still takes it when the model calls.
            self.assertIn("with choice 1", s.answer({"session": "2", "said": said}), said)
        # With a plain yes beside it, or as a no.
        for said in ("tamam evet", "evet tamam", "tamam, hayır"):
            s, rex, clock = self.asking()
            self.assertIsInstance(self.say(s, said), rex_mcp.Calls, said)
        # A plan too.
        s, rex, clock = self.asking(PLAN, PLAN_ASKS)
        self.assertNotIsInstance(self.say(s, "tamam"), rex_mcp.Calls)

    def test_a_choice_of_a_question_is_named(self):
        for said in ("mavi", "Mavi olsun.", "ikinci seçenek", "iki"):
            s, rex, clock = self.asking(QUESTION, self.ASKS)
            answer = self.say(s, said)
            self.assertIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(answer, 'answer for 2. "Login page review": 2. "Mavi Sakin durur"', said)
            self.assertIn("with choice 2", s.answer(answer.call["arguments"]), said)
            self.assertEqual(rex.keys(), [("2",)], said)
        # A word of no choice names no call.
        s, rex, clock = self.asking(QUESTION, self.ASKS)
        self.assertNotIsInstance(self.say(s, "yeşil"), rex_mcp.Calls)

    def test_what_the_tool_refuses_names_no_call(self):
        for said in (
            # A permission that lasts, and a choice that gives more.
            "her zaman izin ver", "bir daha sorma, evet", "iki", "üçüncü seçenek",
            # No answer at all, and one that says more than the answer.
            "testleri çalıştır", "evet ama önce testleri çalıştır ve sonucu bana da söyle",
        ):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)
        # The model's call for a lasting permission gets its own refusal:
        # the sentence was not used up by the look.
        s, rex, clock = self.asking()
        self.say(s, "her zaman izin ver")
        with self.assertRaisesRegex(rex_mcp.RexError, "a permission that lasts"):
            s.answer({"session": "2", "said": "her zaman izin ver"})

    def test_a_long_sentence_is_the_models(self):
        s, rex, clock = self.asking()
        said = "evet evet evet izin ver hadi izin ver"
        self.assertGreater(len(rex_mcp.words(said)), rex_mcp.ANSWER_WORDS)
        self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls)

    def test_a_sentence_for_something_else_names_no_call(self):
        for more in ({"echo": True}, {"at_card": True, "tool": "send"}):
            s, rex, clock = self.asking()
            self.assertNotIsInstance(self.say(s, "Evet.", **more), rex_mcp.Calls, more)
        for said in ("Slack'te evet de", "evet gönder"):
            s, rex, clock = self.asking()
            answer = self.say(s, said)
            self.assertFalse(isinstance(answer, rex_mcp.Calls) and answer.call["name"] == "answer", said)
            self.assertEqual(rex.keys(), [], said)

    def test_with_several_sessions_asking_the_name_decides(self):
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 20
        rex.looks["b2"] = [PERMISSION] * 20
        s.sessions({})
        clock.now += 1
        answer = s.on_user_said({"text": "Evet.", "can_call": True, "after_news": "x"})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        clock.now += 3
        answer = s.on_user_said({"text": "Login page'e evet de", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"]["session"], "2")

    def test_a_plan_is_gone_on_with_or_refused(self):
        s, rex, clock = self.asking(PLAN, PLAN_ASKS)
        answer = self.say(s, "Evet.")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, 'answer for 2. "Login page review": 3. "Yes, manually approve edits"')
        self.assertIn("with choice 3", s.answer(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("3",)])
        # A choice that switches the asking off is never the app's to pick.
        for said in ("bir", "iki", "ikinci seçenek"):
            s, rex, clock = self.asking(PLAN, PLAN_ASKS)
            self.assertNotIsInstance(self.say(s, said), rex_mcp.Calls, said)
            self.assertEqual(rex.keys(), [], said)
        # A no refuses the plan with Escape, where the screen says so.
        s, rex, clock = self.asking(PLAN, PLAN_ASKS)
        self.assertIn(rex_mcp.ESC_CANCELS, PLAN.casefold())
        answer = self.say(s, "Hayır.")
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, 'the plan in 2. "Login page review" is refused')
        self.assertIn("refused the plan", s.answer(answer.call["arguments"]))
        self.assertEqual(rex.keys(), [("escape",)])
        # Where the screen does not say that Escape refuses, a no names
        # no call.
        s, rex, clock = self.asking(PLAN.replace("esc to cancel", "esc"), PLAN_ASKS)
        self.assertNotIsInstance(self.say(s, "Hayır."), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])

    def test_boxes_to_tick_stay_the_models(self):
        s, rex, clock = self.asking(several(), SEVERAL_ASKS)
        rex.signs["b2"] = ""
        self.assertNotIsInstance(self.say(s, "çilek"), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])


class AMarkForARefusalThatDidNothing(unittest.TestCase):
    """An app tells the model "nothing was done" after an error. That
    holds only for a refusal that came before the first key, typed text
    or show of its call. Some refusals come after: a draft that was
    typed and could not be checked, a key that Rex did not confirm in
    time. So the server marks the ones that changed nothing, and it
    counts that itself for each call."""

    def call(self, s, name, arguments=None):
        return rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments or {}}})["result"]

    # Written by hand, and not asked of reads_only: the first word of
    # every command that the stand-in is given in these tests. (A read
    # found that the tests asked reads_only itself what had changed. A
    # copy of the server that took the switch to another tab for a
    # reading command passed all of them.)
    CHANGE = ("send", "send-key", "focus", "-C")
    READ = ("capture", "session", "window", "client", "block", "do")

    def changed(self, rex):
        for ran in rex.ran:
            self.assertIn(ran[0], self.CHANGE + self.READ, ran[:3])
        return [r for r in rex.ran if r[0] in self.CHANGE], list(rex.typed), rex.fronted

    def test_a_refusal_before_any_key_carries_the_mark(self):
        s, rex, clock = sessions(lines="en")
        for name, arguments in (
            ("answer", {"session": "1"}),
            ("show", {"session": "99"}),
            ("send", {"session": "1"}),
            ("draft", {"session": "1", "text": "merhaba", "title": "no such argument"}),
            ("interrupt", {"session": "no such tab at all"}),
        ):
            before = self.changed(rex)
            result = self.call(s, name, arguments)
            self.assertTrue(result["isError"], name)
            self.assertEqual(result["structuredContent"], {"nothing_done": True}, name)
            self.assertEqual(self.changed(rex), before, name)
            self.assertIs(s.rex, rex)

    def test_arguments_that_are_no_object_are_refused_with_the_mark(self):
        s, rex, clock = sessions(lines="en")
        result = rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "draft", "arguments": ["a", "b"]}})["result"]
        self.assertTrue(result["isError"])
        self.assertEqual(result["structuredContent"], {"nothing_done": True})

    def test_a_marked_answer_always_has_a_text(self):
        # For an answer with no text an app may show the model the
        # structured part itself, and the model would read the mark.
        s, rex, clock = sessions(lines="en")

        def silent(arguments):
            raise rex_mcp.RexError("")

        s.read = silent
        result = self.call(s, "read", {"session": "1"})
        self.assertEqual(result["structuredContent"], {"nothing_done": True})
        self.assertTrue(result["content"][0]["text"].strip())

    def test_the_key_is_not_the_word_that_the_app_sends_for_a_refused_card(self):
        # The app tells this server of a card that the user refused with
        # "refused": true in the arguments of on_user_said. The mark has
        # a name of its own.
        s, rex, clock = sessions(lines="en")
        result = self.call(s, "answer", {"session": "1"})
        self.assertEqual(sorted(result["structuredContent"]), ["nothing_done"])

    def test_a_call_that_is_done_carries_no_mark(self):
        s, rex, clock = sessions(lines="en")
        for name, arguments in (("sessions", {}), ("show", {"session": "1"}), ("draft", {"session": "1", "text": "merhaba"})):
            result = self.call(s, name, arguments)
            self.assertFalse(result["isError"], name)
            self.assertNotIn("structuredContent", result, name)
        # A call that the hook names keeps its own part, with no mark.
        clock.now += 6
        result = self.call(s, "on_user_said", {"text": "Gönder.", "can_call": True})
        self.assertFalse(result["isError"])
        self.assertEqual(sorted(result["structuredContent"]), ["call"])

    def failing(self, command, error="Rex did not answer in time"):
        """A Rex that carries a command out and then does not confirm
        it: the server's own ten seconds ended."""
        s, rex, clock = sessions(lines="en")
        run = rex.run

        def slow(*args, **more):
            out = run(*args, **more)
            if args[0] == command:
                raise rex_mcp.RexError(error)
            return out

        rex.run = slow
        return s, rex, clock

    def test_a_key_that_rex_did_not_confirm_in_time_carries_no_mark(self):
        s, rex, clock = self.failing("send-key")
        rex.looks["b2"] = [PERMISSION] * 200
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        result = self.call(s, "answer", {"session": "2"})
        self.assertTrue(result["isError"])
        self.assertIn("Rex did not answer in time", result["content"][0]["text"])
        self.assertNotIn("structuredContent", result)
        # The key did go out: that is why no app may say "nothing was done".
        self.assertTrue(rex.keys())
        self.assertIs(s.rex.run.__name__, "slow")

    def test_a_text_that_was_typed_and_then_refused_carries_no_mark(self):
        s, rex, clock = self.failing("send")
        result = self.call(s, "draft", {"session": "1", "text": "testleri çalıştır"})
        self.assertTrue(result["isError"])
        self.assertNotIn("structuredContent", result)
        self.assertTrue(rex.typed)

    def test_a_draft_that_could_not_be_removed_carries_no_mark(self):
        # Ctrl+U was pressed, and the prompt still held the text.
        s, rex, clock = sessions(lines="en")
        rex.stuck.add("b1")
        self.assertFalse(self.call(s, "draft", {"session": "1", "text": "testleri çalıştır"})["isError"])
        clock.now += 5
        s.on_user_said({"text": "Vazgeç.", "can_call": True})
        keys = len(rex.keys())
        result = self.call(s, "draft", {"session": "1", "text": "", "replace": True})
        self.assertTrue(result["isError"])
        self.assertIn("could not be removed", result["content"][0]["text"])
        self.assertGreater(len(rex.keys()), keys)
        self.assertNotIn("structuredContent", result)

    def test_a_show_that_rex_did_not_confirm_carries_no_mark(self):
        s, rex, clock = self.failing("focus")
        result = self.call(s, "show", {"session": "1"})
        self.assertTrue(result["isError"])
        self.assertNotIn("structuredContent", result)

    def test_a_switch_to_another_tab_that_rex_did_not_confirm_carries_no_mark(self):
        # The first command of a show that changes something. It is the
        # only one that this call ran: with the switch taken for a
        # reading command, the mark would stand on a tab that was shown.
        s, rex, clock = self.failing("-C")
        result = self.call(s, "show", {"session": "2"})
        self.assertTrue(result["isError"])
        self.assertEqual([r[:4] for r in rex.ran if r[0] in self.CHANGE], [("-C", "app", "do", "session.select")])
        self.assertNotIn("structuredContent", result)

    def test_a_read_that_fails_carries_the_mark(self):
        # Nothing was changed: only a picture could not be had.
        s, rex, clock = self.failing("capture", "no such block")
        result = self.call(s, "read", {"session": "1"})
        self.assertTrue(result["isError"])
        self.assertEqual(result["structuredContent"], {"nothing_done": True})

    def test_a_fault_of_the_server_never_carries_the_mark(self):
        s, rex, clock = sessions(lines="en")

        def faulty(arguments):
            raise ValueError("a fault")

        s.read = faulty
        with contextlib.redirect_stderr(io.StringIO()):
            result = self.call(s, "read", {"session": "1"})
        self.assertTrue(result["isError"])
        self.assertIn("the Rex server failed on this call", result["content"][0]["text"])
        self.assertNotIn("structuredContent", result)
        # The server's own rex object is back in its place.
        self.assertIs(s.rex, rex)

    def test_which_commands_only_read(self):
        at = ("-s", "one", "-b", "b1")
        for args in (
            ("capture", *at), ("capture", *at, "--format=vt"), ("capture", *at, "--trim"),
            ("session", "ls", "--json"), ("window", "ls", "-s", "one", "--json"),
            ("client", "ls", "--json"), ("block", "call", "title", *at), ("block", "call", "size", *at),
            ("block", "call", "process", *at), ("block", "call", "program_status", *at), ("block", "call", "modes", *at),
            ("do", "-s", "one", "-e", rex_mcp.READS_PANES, "--args", "{}", "--json"),
        ):
            self.assertTrue(rex_mcp.reads_only(args), args[:3])
        for args in (
            ("send", *at), ("send-key", *at, "enter"), ("focus", "-s", "one", "b1"), ("block", "call", "close", *at),
            ("block", "call"), ("session", "kill", "one"), ("window", "new"), ("do", "-s", "one", "-e", "rex.close()"),
            ("do", "-s", "one"), ("a-command-that-is-not-known",), (),
        ):
            self.assertFalse(rex_mcp.reads_only(args), args[:3])

    def test_a_reading_command_with_another_argument_counts_as_one_that_changes(self):
        # A read found these taken for reading commands by their first
        # words. The server runs none of them. One that is added later
        # must not get the mark without a look at what it does.
        at = ("-s", "one", "-b", "b1")
        script = ("do", "-s", "one", "-e", rex_mcp.READS_PANES)
        for args in (
            ("capture",), ("capture", "--clear-after"), ("capture", *at, "--clear-after"), ("capture", *at, "--trim", "--format=vt"),
            ("capture", "-b", "b1", "-s", "one"), ("block", "call", "title", *at, '{"title": "a new title"}'),
            ("block", "call", "title"), ("block", "call", "title", "-b", "b1"),
            (*script, "-e", "rex.close()"), (*script, "--args", "{}", "--json", "-e", "rex.close()"), (*script,),
            ("do", "-s", "one", "-e", "rex.close()", "-e", rex_mcp.READS_PANES, "--json"),
            ("session", "ls"), ("session", "ls", "--json", "--kill"), ("client", "ls", "--json", "x"),
            ("window", "ls", "--json"), ("window", "ls", "-s", "one", "--json", "x"),
            ("-C", "the-client", "do", "session.select", "session_id=one", "window_id=w1"),
        ):
            self.assertFalse(rex_mcp.reads_only(args), args)

    def test_the_mark_never_stands_on_a_call_that_changed_something(self):
        # Many calls, also odd ones, against sessions in several states.
        # Where the mark stands, the stand-in saw no key, no text and no
        # show from that call. Where an error has no mark, it saw one.
        calls = [
            (name, dict(arguments, **more))
            for name, arguments in (
                ("show", {"session": "1"}), ("show", {"session": "2"}), ("show", {"session": "7"}), ("read", {"session": "2"}),
                ("draft", {"session": "1", "text": "testleri çalıştır"}), ("draft", {"session": "2", "text": "merhaba"}),
                ("draft", {"session": "1", "text": "yeni metin", "replace": True}), ("draft", {"session": "3", "text": "ls"}),
                ("draft", {"session": "1", "text": "", "replace": True}),
                ("send", {"session": "1"}), ("send", {"session": "2"}), ("send", {"session": "3"}),
                ("answer", {"session": "1"}), ("answer", {"session": "2"}), ("answer", {"session": "2", "choice": "9"}),
                ("interrupt", {"session": "1"}), ("interrupt", {"session": "2"}), ("sessions", {}),
            )
            for more in ({}, {"said": "evet"})
            if not more or name in ("send", "answer")
        ]
        said = ["evet", "Gönder.", "hayır", "Fix session'ına şunu yaz: testleri çalıştır", "dur", "ikincisi", "muz", "Vazgeç."]
        marked = unmarked = 0
        for seed in range(120):
            random.seed(seed)
            s, rex, clock = sessions(lines="en")
            if seed % 3 == 0:
                rex.looks["b2"] = [PERMISSION] * 400
            if seed % 2 == 1:
                rex.stuck.add("b1")
            if seed % 5 == 2:
                rex.status["b1"] = [{"state": "working"}]
            for _ in range(12):
                clock.now += random.choice((1, 3, 7))
                if random.random() < 0.5:
                    self.call(s, "on_user_said", {"text": random.choice(said), "can_call": True})
                    clock.now += 1
                name, arguments = random.choice(calls)
                before = self.changed(rex)
                result = self.call(s, name, arguments)
                did = self.changed(rex) != before
                has = (result.get("structuredContent") or {}).get("nothing_done") is True
                self.assertFalse(has and not result["isError"], (seed, name))
                self.assertFalse(has and did, (seed, name, arguments))
                if result["isError"]:
                    self.assertEqual(has, not did, (seed, name, arguments, result["content"][0]["text"][:80]))
                    marked, unmarked = marked + has, unmarked + (not has)
        # Both kinds were met: the test is not empty.
        self.assertGreater(marked, 100)
        self.assertGreater(unmarked, 0)


class Protocol(unittest.TestCase):
    def call(self, s, method, params=None, ident=1):
        return rex_mcp.handle(s, {"jsonrpc": "2.0", "id": ident, "method": method, "params": params or {}})

    def test_the_handshake_and_the_tool_list(self):
        s, _, _ = sessions()
        init = self.call(s, "initialize", {"protocolVersion": "2025-03-26"})
        self.assertEqual(init["result"]["protocolVersion"], "2025-03-26")
        # The app cuts instructions off at 1500 characters.
        self.assertIn("sessions, then show", init["result"]["instructions"])
        self.assertLess(len(init["result"]["instructions"]), 1500)
        self.assertIsNone(rex_mcp.handle(s, {"jsonrpc": "2.0", "method": "notifications/initialized"}))
        tools = {t["name"]: t for t in self.call(s, "tools/list")["result"]["tools"]}
        # on_user_said is for the app: it does not offer that one to the model.
        self.assertEqual(sorted(tools), ["answer", "draft", "interrupt", "names_to_hear", "on_tick", "on_user_said", "read", "send", "sessions", "show"])
        # Sending and answering are marked as changing something: the app reviews them.
        self.assertEqual(sorted(n for n, t in tools.items() if t.get("annotations", {}).get("destructiveHint")), ["answer", "send"])
        self.assertEqual(tools["send"]["inputSchema"]["required"], ["session", "said"])
        # Stopping is not reviewed: it has to be quick, and it sends and allows nothing.
        self.assertNotIn("annotations", tools["interrupt"])
        json.dumps(tools)

    def test_a_tool_error_is_text_for_the_model(self):
        s, _, _ = sessions()
        answer = self.call(s, "tools/call", {"name": "send", "arguments": {"session": "1", "said": "gönder"}})["result"]
        self.assertTrue(answer["isError"])
        self.assertIn("nothing is drafted", answer["content"][0]["text"])
        ok = self.call(s, "tools/call", {"name": "sessions"})["result"]
        self.assertFalse(ok["isError"])

    def test_an_acting_tool_takes_only_its_own_arguments(self):
        # In a test call the model gave draft a "title" of its own, and
        # its text went on with code that was not on the screen.
        s, rex, _ = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Ekrandaki hatayı bu session'a yaz."})
        answer = self.call(s, "tools/call", {"name": "draft", "arguments": {"session": "1", "text": "error[E0308]: mismatched types", "title": "Json Parser"}})["result"]
        self.assertTrue(answer["isError"])
        self.assertEqual(
            answer["content"][0]["text"],
            'draft takes replace, session, text and nothing else: it has no "title". Nothing was done. Call it again with only these. '
            "A message holds the words the user asked for and nothing of your own.",
        )
        self.assertEqual(rex.prompts["b1"], "")
        self.assertNotIn("b1", s.drafts)
        # The same call without it is taken.
        answer = self.call(s, "tools/call", {"name": "draft", "arguments": {"session": "1", "text": "error[E0308]: mismatched types"}})["result"]
        self.assertFalse(answer["isError"], answer)
        self.assertIn("mismatched types", rex.prompts["b1"])
        # Sending, answering and stopping are as strict.
        for name in ("send", "answer", "interrupt"):
            answer = self.call(s, "tools/call", {"name": name, "arguments": {"session": "1", "said": "gönder", "force": True}})["result"]
            self.assertTrue(answer["isError"], name)
            self.assertIn('it has no "force"', answer["content"][0]["text"], name)
        self.assertNotIn(("enter",), rex.keys())
        self.assertTrue(self.call(s, "tools/call", {"name": "draft", "arguments": ["1", "text"]})["result"]["isError"])
        # A tool that only reads or shows is not: one argument more changes nothing there.
        self.assertFalse(self.call(s, "tools/call", {"name": "sessions", "arguments": {"all": True}})["result"]["isError"])
        # What the app itself tells this server is not the model's call.
        self.assertFalse(self.call(s, "tools/call", {"name": "on_user_said", "arguments": {"text": "merhaba", "front_app": "Rex"}})["result"]["isError"])

    def test_only_the_listed_tools_can_be_called(self):
        s, _, _ = sessions()
        for name in ("refresh", "find", "_show", "__init__", "nope"):
            self.assertIn("error", self.call(s, "tools/call", {"name": name}), name)
        self.assertIn("error", self.call(s, "resources/list"))


class GoingBack(unittest.TestCase):
    """ "Bir öncekine dön": the session the user was at before this one.
    In a test call the model showed the one above it in the list."""

    @staticmethod
    def focused(rex):
        """The block that was last brought to the front."""
        return [args[-1] for args in rex.ran if args[0] == "focus"][-1]

    def at_three_after_one(self):
        s, rex, clock = sessions()
        s.on_user_said({"text": "Login session'ını göster.", "can_call": True})
        s.show({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": "Şimdi shell'e geç.", "can_call": True})
        s.show({"session": "3"})
        clock.now += 5
        self.assertEqual(self.focused(rex), "b3")
        return s, rex, clock

    def test_the_sentences_that_ask_for_it(self):
        for said in (
            "Bir öncekine dön.", "Öncekine dön", "geri dön", "Geri dön.", "Önceki session'a geç", "bir önceki session'a geri dön",
            "önceki tab", "Önceki tab'a geç.", "Önceki sekmeye dön", "Bir önceki session'ı göster", "şimdi geri dön lütfen",
            "Bir öncekine döner misin?", "go back", "Go back to the previous session.", "previous session", "Go back to the previous one.",
        ):
            self.assertTrue(rex_mcp.goes_back(said), said)
        for said in (
            "önceki", "geri", "dön", "geç", "önceki mesajı göster", "Bir önceki adıma dön", "geri al", "önceki tabloya dön",
            "gönder", "evet", "önceki session'a şunu yaz", "geri dön ve testleri çalıştır", "Login session'ına geri dön",
            "bir öncekine dön çünkü orada bir işim daha var", "önceki commit'e dön", "go back to the tests", "",
        ):
            self.assertFalse(rex_mcp.goes_back(said), said)

    def test_the_app_is_given_the_call_for_the_session_before(self):
        s, rex, clock = self.at_three_after_one()
        answer = s.on_user_said({"text": "Bir öncekine dön.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        # No line: the sentence is no piece of a message, and the model
        # tells the user where they are.
        self.assertEqual(answer, "")
        self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "1"}})
        # Nothing was shown by finding that out.
        self.assertEqual(self.focused(rex), "b3")
        told = s.show(answer.call["arguments"])
        self.assertEqual(self.focused(rex), "b1")
        self.assertTrue(told.startswith('showing 1. "Fix the login bug": the session the user was at before 3. "app". '), told)
        self.assertIn("not the one above in the list", told)
        # Said again, it goes to where they came from: back and forth.
        clock.now += 5
        answer = s.on_user_said({"text": "Geri dön.", "can_call": True})
        self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "3"}})
        s.show(answer.call["arguments"])
        self.assertEqual(self.focused(rex), "b3")

    def test_the_models_own_call_for_that_sentence_goes_there_too(self):
        # The model takes "the one before" for the one above in the list,
        # and in a test call it called show twice for the sentence.
        for can_call in (True, False):
            s, rex, clock = self.at_three_after_one()
            answer = s.on_user_said({"text": "Bir öncekine dön.", "can_call": can_call})
            self.assertEqual(isinstance(answer, rex_mcp.Calls), can_call)
            told = s.show({"session": "2"})
            self.assertTrue(told.startswith('showing 1. "Fix the login bug": the session the user was at before'), told)
            self.assertEqual(self.focused(rex), "b1")
            # The second call is told that it is shown, and to stop.
            told = s.show({"session": "2"})
            self.assertTrue(told.startswith('1. "Fix the login bug" is in front already: it was shown for this same sentence'), told)
            self.assertEqual(self.focused(rex), "b1")
            # The next sentence is about another session: it is shown.
            clock.now += 5
            s.on_user_said({"text": "İki numaralı session'ı göster.", "can_call": can_call})
            self.assertTrue(s.show({"session": "2"}).startswith('showing 2. "Login page review". From now on'))
            self.assertEqual(self.focused(rex), "b2")

    def test_the_model_can_ask_for_the_previous_one(self):
        # A sentence that the rule does not know: the model passes
        # "previous", and the server knows which session that is.
        s, rex, clock = self.at_three_after_one()
        said = "Az önce baktığımız yere bir gidelim, sonra da ikinciyi göster."
        self.assertFalse(rex_mcp.goes_back(said))
        self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls)
        for wanted in ("previous", "Previous.", '"the previous one"'):
            told = s.show({"session": wanted})
            begins = 'showing 1. "Fix the login bug": the session the user was at before' if wanted == "previous" else '1. "Fix the login bug" is in front already'
            self.assertTrue(told.startswith(begins), (wanted, told))
            # A second call for the sentence does not go back to where
            # the first one came from.
            self.assertEqual(self.focused(rex), "b1")
        # Another session named in that sentence is shown: the sentence
        # asked for more than going back.
        s.show({"session": "2"})
        self.assertEqual(self.focused(rex), "b2")
        # A title is still a title.
        self.assertEqual(rex_mcp.TOOLS[1]["name"], "show")
        self.assertIn('"previous"', rex_mcp.TOOLS[1]["inputSchema"]["properties"]["session"]["description"])
        self.assertNotIn("previous", rex_mcp.SESSION_ARG["description"])

    def test_nothing_is_named_when_no_session_was_before(self):
        s, rex, clock = sessions()
        s.refresh()
        self.assertNotIsInstance(s.on_user_said({"text": "Bir öncekine dön.", "can_call": True}), rex_mcp.Calls)
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.show({"session": "previous"})
        self.assertIn("no session was worked with before this one", str(refused.exception))
        self.assertEqual([args for args in rex.ran if args[0] == "focus"], [])
        # One session shown: there is still none before it.
        s.show({"session": "1"})
        self.assertNotIsInstance(s.on_user_said({"text": "Geri dön.", "can_call": True}), rex_mcp.Calls)
        # And the model's show for that sentence is its own call.
        s.show({"session": "3"})
        self.assertEqual(self.focused(rex), "b3")

    def test_not_at_another_app_and_not_as_a_piece_of_a_message(self):
        # Another app is in front, or the sentence names one: "geri dön"
        # is for that app.
        for more, said in (({"front_app": "Slack", "front_title": "general"}, "Geri dön."), ({}, "Slack'te geri dön.")):
            s, rex, clock = self.at_three_after_one()
            answer = s.on_user_said({"text": said, "can_call": True, **more})
            self.assertNotIsInstance(answer, rex_mcp.Calls, said)
            # The model's show for it is then a call of its own.
            s.show({"session": "2"})
            self.assertEqual(self.focused(rex), "b2")
        # A moment after they spoke to another app: the same.
        s, rex, clock = self.at_three_after_one()
        s.on_user_said({"text": "Slack'te kanalı aç.", "can_call": True})
        clock.now += 5
        self.assertNotIsInstance(s.on_user_said({"text": "Geri dön.", "can_call": True}), rex_mcp.Calls)
        clock.now += 60
        self.assertIsInstance(s.on_user_said({"text": "Geri dön.", "can_call": True}), rex_mcp.Calls)
        # While a message is dictated, the sentence is its next piece.
        s, rex, clock = self.at_three_after_one()
        s.show({"session": "1"})
        opened = s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        self.assertIn("testleri çalıştır", rex.prompts["b1"], opened)
        clock.now += 2
        answer = s.on_user_said({"text": "Bir öncekine dön.", "can_call": True})
        self.assertNotIsInstance(answer, rex_mcp.Calls)
        self.assertIn("Bir öncekine dön.", rex.prompts["b1"])
        self.assertEqual(self.focused(rex), "b1")
        # The app doubts its record of the sentence: nothing is named.
        s, rex, clock = self.at_three_after_one()
        self.assertNotIsInstance(s.on_user_said({"text": "Geri dön.", "can_call": True, "echo": True}), rex_mcp.Calls)
        s.show({"session": "2"})
        self.assertEqual(self.focused(rex), "b2")

    def test_not_when_the_session_they_are_at_asks_something(self):
        # "Geri dön" may be about its question: the model sees to it.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 20
        s.show({"session": "1"})
        s.show({"session": "2"})
        clock.now += 5
        self.assertNotIsInstance(s.on_user_said({"text": "Geri dön.", "can_call": True}), rex_mcp.Calls)

    def test_the_session_in_front_counts_as_the_one_they_are_at(self):
        # The tools last worked with the first session. The user then
        # went to the second by hand: "geri dön" is the first.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.show({"session": "3"})
        s.show({"session": "1"})
        clock.now += 60
        answer = s.on_user_said({"text": "Geri dön.", "can_call": True, "front_app": "Rex", "front_title": "Login page review - work"})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"], {"session": "1"})
        # With the first one in front, it is the one before it: the third.
        clock.now += 60
        answer = s.on_user_said({"text": "Geri dön.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertEqual(answer.call["arguments"], {"session": "3"})

    def test_a_session_that_is_closed_is_passed_over(self):
        s, rex, clock = sessions()
        for number in ("2", "1", "3"):
            s.show({"session": number})
        # The first one is closed: the one before it is the second.
        del s.panes[1]
        self.assertEqual(s._before(), 2)

    def test_its_words_are_not_given_as_words_to_hear(self):
        # A title is text a program wrote: one that holds these words must
        # not make an unclear word come out as a request to go back.
        for word in ("geri", "önceki", "back", "previous", "dön"):
            self.assertTrue(rex_mcp.acted_on(word), word)


class GapRex(ManyRex):
    """The Rex with many tabs, and one tab with no terminal in it right
    after the second one."""

    def json(self, *args):
        found = super().json(*args)
        if args[:2] == ("window", "ls") and args[3] == "s1":
            found["windows"].insert(2, {"window_id": "w-files", "layers": [{"blocks": [{"block_id": "y", "flavor": "com.superlogical.fs"}]}]})
        return found


class TheTabBeside(unittest.TestCase):
    """ "Sonraki tab'a geç": the tab after the one the user is at, in the
    row of tabs of the same Rex session. The list does not say where the
    user is, so the model cannot count to it."""

    focused = staticmethod(GoingBack.focused)

    def at(self, number, rex=None):
        rex, clock = rex or FakeRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.on_user_said({"text": "Şu session'ı göster.", "can_call": True})
        s.show({"session": str(number)})
        clock.now += 5
        return s, rex, clock

    def test_the_sentences_that_ask_for_it(self):
        for said in (
            "Sonraki tab'a geç.", "sonraki tab", "Bir sonraki session'a geç", "sıradaki tab'a geç", "sıradakine geç", "sağdaki tab'a geç",
            "sonrakine geç", "Sonraki sekmeye geç", "Sonraki tab'ı göster", "şimdi sonraki tab'a geç lütfen", "next tab",
            "Go to the next tab.", "next session", "bir sonraki tab'a geç", "sonraki taba geçer misin", "Sonraki tab'ı açar mısın?",
            "sonraki tab'ı gösterir misin",
        ):
            self.assertEqual(rex_mcp.goes_beside(said), 1, said)
        for said in ("soldaki tab'a geç", "Soldaki tab.", "soldakine geç", "the tab to the left", "left tab"):
            self.assertEqual(rex_mcp.goes_beside(said), -1, said)
        for said in (
            "sonraki", "sonra", "sonra geç", "sonraki mesajı göster", "sonraki adıma geç", "sağdaki", "önceki tab", "geri dön",
            "sonraki tab'a şunu yaz", "sonraki ve soldaki tab", "bir önceki sonraki tab", "next", "next step", "go to the next step",
            "go left", "sonrakini aç", "soldaki dosyayı aç", "sağdaki pencereyi aç", "gönder", "evet", "",
            "sonraki tab'a geç ve testleri çalıştır", "sonraki tabloya geç", "sonraki tab'a geçme", "sonraki tab'a geçmek istemiyorum",
            "sonraki tab'ı kapat", "sonraki tab'daki hatayı oku", "sonraki tab'a geç ve özetle", "sonraki tab'a geçsin mi",
        ):
            self.assertEqual(rex_mcp.goes_beside(said), 0, said)
        # The same forms that ask politely go back as well.
        for said in ("önceki tab'a geçer misin", "bir öncekine döner misin", "önceki session'ı gösterir misin"):
            self.assertTrue(rex_mcp.goes_back(said), said)

    def test_the_app_is_given_the_call_for_the_tab_after(self):
        s, rex, clock = self.at(1)
        answer = s.on_user_said({"text": "Sonraki tab'a geç.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, "")
        self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "2"}})
        # Nothing was shown by finding that out.
        self.assertEqual(self.focused(rex), "b1")
        told = s.show(answer.call["arguments"])
        self.assertEqual(self.focused(rex), "b2")
        self.assertTrue(told.startswith('showing 2. "Login page review": the tab after 1. "Fix the login bug" in the row of tabs. '), told)
        # After the last tab comes the first, and the same to the left.
        clock.now += 5
        answer = s.on_user_said({"text": "sıradaki tab'a geç", "can_call": True})
        self.assertEqual(answer.call["arguments"], {"session": "1"})
        s.show(answer.call["arguments"])
        self.assertEqual(self.focused(rex), "b1")
        clock.now += 5
        answer = s.on_user_said({"text": "soldaki tab'a geç", "can_call": True})
        self.assertEqual(answer.call["arguments"], {"session": "2"})
        told = s.show(answer.call["arguments"])
        self.assertIn('the tab to the left of 1. "Fix the login bug"', told)

    def test_the_model_passes_next_or_left(self):
        s, rex, clock = self.at(1)
        s.on_user_said({"text": "Bir sonraki tab'da ne var, göster bakalım."})
        told = s.show({"session": "next"})
        self.assertEqual(self.focused(rex), "b2")
        self.assertIn("the tab after 1.", told)
        # A second call for the same sentence shows the same session, and
        # does not go on from where the first one came.
        s.show({"session": "next"})
        self.assertEqual(self.focused(rex), "b2")
        clock.now += 5
        s.on_user_said({"text": "Peki solundaki tab'da ne var?"})
        s.show({"session": "left"})
        self.assertEqual(self.focused(rex), "b1")
        for name in rex_mcp.BESIDE:
            self.assertNotIn(name, rex_mcp.PREVIOUS, name)

    def test_whatever_session_the_call_names_it_goes_to_the_tab_beside(self):
        # The model counts in the list, and with sixty sessions it counts
        # wrong: the sentence asked for the tab beside and nothing else.
        s, rex, clock = self.at(1)
        self.assertEqual(s.on_user_said({"text": "Sonraki tab'a geç."}), "")
        s.show({"session": "3"})
        self.assertEqual(self.focused(rex), "b2")
        s.show({"session": "1"})
        self.assertEqual(self.focused(rex), "b2")
        # Not for the next sentence.
        clock.now += 5
        s.on_user_said({"text": "Shell'i göster."})
        s.show({"session": "3"})
        self.assertEqual(self.focused(rex), "b3")

    def test_where_the_user_is_has_to_be_known(self):
        s, rex, clock = sessions()
        s.refresh()
        self.assertNotIsInstance(s.on_user_said({"text": "Sonraki tab'a geç.", "can_call": True}), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "not known which session the user is at"):
            s.show({"session": "next"})
        self.assertEqual([args for args in rex.ran if args[0] == "focus"], [])
        # The tab they have in front in Rex is where they are.
        s, rex, clock = sessions()
        s.refresh()
        answer = s.on_user_said({"text": "Sonraki tab'a geç.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"], {"session": "2"})
        # With another app in front the sentence may be for that app.
        s, rex, clock = self.at(1)
        said = {"text": "Sonraki tab'a geç.", "can_call": True, "front_app": "Safari", "front_title": "News"}
        self.assertNotIsInstance(s.on_user_said(said), rex_mcp.Calls)

    def test_a_tab_named_in_the_sentence_is_shown_by_the_app(self):
        # In a test call the model took "Teslimat tab'ına geç" for a tab
        # of the browser, and asked to open Google Chrome.
        names = {1: "Fix the login bug checkout-tests checkout tests", 2: "Login page review", 3: "Notes tab notes"}
        for said, key in (
            ("checkout tests tab'ına geç", 1), ("Checkout tab'ına geç.", 1), ("review session'ına geç", 2), ("Review tabına geçer misin?", 2),
            ("page review olanına geç", 2), ("şimdi review tab'ını göster", 2), ("go to the review tab", 2), ("show the checkout session", 1),
            ("notes tab'ını aç", 3), ("checkout session'ını göster lütfen", 1), ("bug session'ını göster", 1),
            ("Login bug session'ını göster", 1), ("login review tab'ına geç", 2),
        ):
            self.assertEqual(rex_mcp.shows_named(said, names), key, said)
        for said in (
            # No verb that goes there, no word for a tab, or no name.
            "review tab'ı", "review'a geç", "tab'a geç", "bu tab'a geç", "review",
            # A word of two sessions, or of none, or words of two sessions.
            "login tab'ına geç", "billing tab'ına geç", "review billing tab'ına geç", "bug review session'ını göster",
            # Before, beside, by its place, new, turned round, a question, more to do.
            "önceki review tab'ına geç", "sonraki tab'a geç", "ikinci tab'a geç", "tab 2'ye geç", "yeni review tab'ı aç", "başka bir tab'a geç",
            "review tab'ına geçme", "review tab'ına geçmek istemiyorum", "review tab'ında ne var", "review tab'ına geçsin mi",
            "review tab'ına geç ve özetle", "review tab'ına şunu yaz", "review tab'ını kapat", "review tab'ındaki hatayı göster",
            # Something in that session, also where the word is one of its name.
            "review tab'ındaki page'i göster", "review session'ındaki login'i göster", "checkout tab'ında tests göster",
            "review session'ından page'i aç", "review sekmesindeki page'i göster",
        ):
            self.assertIsNone(rex_mcp.shows_named(said, names), said)
        # The name of another app names no session.
        self.assertIsNone(rex_mcp.shows_named("slack tab'ına geç", {1: "Slack integration", 2: "Other"}, ("slack",)))
        # Words that each stand in two names, and together in one. A
        # short word counts when it is a whole word of the name. A short
        # number is a place, a longer one may be a word of a name.
        # (A name with a sign in it comes with its parts: see _called.)
        shared = {1: "shop web", 2: "billing api", 3: "shop api", 4: "E-4071 export e 4071"}
        self.assertEqual(rex_mcp.shows_named("shop api tab'ına geç", shared), 3)
        self.assertEqual(rex_mcp.shows_named("billing tab'ına geç", shared), 2)
        self.assertEqual(rex_mcp.shows_named("web tab'ına geç", shared), 1)
        self.assertEqual(rex_mcp.shows_named("4071 tab'ına geç", shared), 4)
        for said in ("shop tab'ına geç", "api tab'ına geç", "shop billing tab'ına geç", "tab 2'ye geç", "2 numaralı tab'a geç", "3. tab'a geç"):
            self.assertIsNone(rex_mcp.shows_named(said, shared), said)
        tabs = TabsRex()
        s = rex_mcp.Sessions(tabs, Clock(), pause=lambda _: None, lines="en")
        s.refresh()
        answer = s.on_user_said({"text": "Checkout tab'ına geç.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer, "")
        self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "1"}})
        self.assertEqual([args for args in tabs.ran if args[0] == "focus"], [])
        self.assertTrue(s.show(answer.call["arguments"]).startswith('showing 1. "Fix the login bug", in the tab named "checkout-tests".'))
        self.assertEqual(self.focused(tabs), "b1")
        # Not with another app in front, and not without the app's word
        # that it makes the call.
        elsewhere = {"text": "Checkout tab'ına geç.", "can_call": True, "front_app": "Safari", "front_title": "News"}
        self.assertNotIsInstance(s.on_user_said(elsewhere), rex_mcp.Calls)
        s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
        s.refresh()
        self.assertNotIsInstance(s.on_user_said({"text": "Checkout tab'ına geç."}), rex_mcp.Calls)
        # A name that has moved since the list gets no call from the app.
        tabs = TabsRex()
        s = rex_mcp.Sessions(tabs, Clock(), pause=lambda _: None, lines="en")
        s.refresh()
        tabs.labels["w2"] = "checkout-review"
        self.assertNotIsInstance(s.on_user_said({"text": "Checkout tab'ına geç.", "can_call": True}), rex_mcp.Calls)

    def test_a_tab_named_in_the_first_sentence_after_a_start_is_shown(self):
        # In three test calls that began with "Teslimat tab'ına geç", the
        # server named no call: it had read no session yet. The model made
        # the call then.
        tabs = TabsRex()
        s = rex_mcp.Sessions(tabs, Clock(), pause=lambda _: None, lines="en")
        self.assertEqual(s.panes, {})
        answer = s.on_user_said({"text": "Checkout tab'ına geç.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "1"}})
        self.assertTrue(s.show(answer.call["arguments"]).startswith('showing 1. "Fix the login bug", in the tab named "checkout-tests".'))
        # The same where the app passes the window in front, as it does
        # for this server: the look for the tab in front reads Rex first.
        for title in ("Login page review", "Login page review - shop", "something else"):
            s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
            answer = s.on_user_said({"text": "Checkout tab'ına geç.", "can_call": True, "front_app": "Rex", "front_title": title})
            self.assertIsInstance(answer, rex_mcp.Calls, title)
            self.assertEqual(answer.call, {"name": "show", "arguments": {"session": "1"}}, title)
        # Rex is read only for a sentence with a verb that goes there:
        # an "evet" as the first sentence reads nothing, and so it stays
        # older than any question (see
        # test_an_answer_older_than_an_undated_question_is_refused).
        for said in ("evet", "yapsın", "Checkout tab'ı ne soruyor?", "tamam"):
            s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            self.assertEqual(s.panes, {}, said)
        # A sentence that names no tab gets no call, and a Rex that
        # cannot be read gives none either.
        s = rex_mcp.Sessions(TabsRex(), Clock(), pause=lambda _: None, lines="en")
        self.assertNotIsInstance(s.on_user_said({"text": "Billing tab'ına geç.", "can_call": True}), rex_mcp.Calls)
        broken = TabsRex()
        broken.json = lambda *args: (_ for _ in ()).throw(rex_mcp.RexError("rex is not running"))
        s = rex_mcp.Sessions(broken, Clock(), pause=lambda _: None, lines="en")
        self.assertNotIsInstance(s.on_user_said({"text": "Checkout tab'ına geç.", "can_call": True}), rex_mcp.Calls)

    def test_a_second_show_for_one_sentence_is_told_that_it_is_shown(self):
        # In a test call the model called show five times for one
        # "sonraki tab'a geç", for twelve seconds.
        s, rex, clock = self.at(1)
        s.on_user_said({"text": "Bir sonraki tab'da ne var, göster bakalım."})
        first = s.show({"session": "next"})
        self.assertTrue(first.startswith('showing 2. "Login page review": the tab after 1.'), first)
        for _ in range(3):
            again = s.show({"session": "next"})
            self.assertTrue(again.startswith('2. "Login page review" is in front already: it was shown for this same sentence'), again)
            self.assertIn("Do not call show again for that sentence", again)
            self.assertEqual(self.focused(rex), "b2")
        # Another session in the same sentence is shown as ever, and so is
        # the same one for the next sentence.
        self.assertTrue(s.show({"session": "3"}).startswith("showing 3."))
        clock.now += 5
        s.on_user_said({"text": "Üç numaralı session'ı göster."})
        self.assertTrue(s.show({"session": "3"}).startswith("showing 3."))

    def test_while_the_session_asks_the_sentence_needs_a_word_for_a_tab(self):
        # "Sonrakine geç" may be about the questions of the session the
        # user is at. "Sonraki tab'a geç" is not.
        s, rex, clock = self.at(2)
        self.assertTrue(s.panes[2]["blocked"])
        self.assertNotIsInstance(s.on_user_said({"text": "sonrakine geç", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(self.focused(rex), "b2")
        clock.now += 5
        answer = s.on_user_said({"text": "Sonraki tab'a geç.", "can_call": True})
        self.assertIsInstance(answer, rex_mcp.Calls)
        self.assertEqual(answer.call["arguments"], {"session": "1"})
        # A session that asks nothing takes the short form too.
        s, rex, clock = self.at(1)
        self.assertFalse(s.panes[1]["blocked"])
        self.assertIsInstance(s.on_user_said({"text": "sonrakine geç", "can_call": True}), rex_mcp.Calls)

    def test_a_rex_session_with_one_tab_has_none_beside(self):
        s, rex, clock = self.at(3)
        self.assertNotIsInstance(s.on_user_said({"text": "Sonraki tab'a geç.", "can_call": True}), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "is the only tab with a terminal"):
            s.show({"session": "next"})
        self.assertEqual(self.focused(rex), "b3")

    def test_many_tabs_and_one_with_no_terminal(self):
        s, rex, clock = self.at(2, GapRex())
        last = max(n for n, pane in s.panes.items() if pane["session"] == "s1")
        # The tab after the second one has no terminal: it is passed over.
        answer = s.on_user_said({"text": "sonraki tab", "can_call": True})
        number = int(answer.call["arguments"]["session"])
        self.assertEqual(s.panes[number]["block"], "m1")
        s.show(answer.call["arguments"])
        clock.now += 5
        answer = s.on_user_said({"text": "soldaki tab", "can_call": True})
        self.assertEqual(s.panes[int(answer.call["arguments"]["session"])]["block"], "b2")
        # From the last tab of the row to the first.
        s, rex, clock = self.at(last, GapRex())
        self.assertEqual(s.panes[last]["block"], "m20")
        answer = s.on_user_said({"text": "sonraki tab'a geç", "can_call": True})
        self.assertEqual(s.panes[int(answer.call["arguments"]["session"])]["block"], "b1")


class ANoAfterTheMessageWent(unittest.TestCase):
    """ "Gönder", and a moment later "hayır". In a test call the no was
    heard two seconds after the message had gone, and the model answered
    that it was cancelled."""

    def sent(self, state="working"):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder."}))
        # Claude is at work on the message, or done with it already.
        rex.status["b1"] = [{"state": state}]
        self.assertEqual(rex.keys(), [("enter",)])
        clock.now += 2
        return s, rex, clock

    def test_claude_is_stopped_and_the_user_is_told(self):
        for said in ("Hayır.", "hayır", "Gönderme!", "Dur.", "hayır gönderme", "İptal et.", "Vazgeçtim.", "No.", "Stop.", "Cancel it", "Don't send it."):
            s, rex, clock = self.sent()
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(
                line, 'the message to 1. "Fix the login bug" had gone already, and it cannot be taken back. stopped Claude in 1. "Fix the login bug"', said
            )
            self.assertNotIsInstance(line, rex_mcp.Calls)
            self.assertEqual(rex.keys(), [("enter",), ("escape",)], said)
            # The no is used up: it answers nothing and stops nothing later.
            self.assertEqual(s.heard, [])
            self.assertIsNone(s.to_stop)
            # Said once more, it is a sentence like any other.
            clock.now += 2
            again = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIn("had gone already", again, said)

    def test_where_claude_is_at_rest_nothing_is_pressed(self):
        for state in ("done", "idle"):
            s, rex, clock = self.sent(state)
            line = s.on_user_said({"text": "Hayır."})
            self.assertEqual(line, 'the message to 1. "Fix the login bug" had gone already, and it cannot be taken back')
            self.assertEqual(rex.keys(), [("enter",)])

    def test_the_line_is_in_the_users_language(self):
        s, rex, clock = sessions("tr")
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        s.send({"session": "1", "said": "Gönder."})
        rex.status["b1"] = [{"state": "working"}]
        clock.now += 2
        self.assertEqual(
            s.on_user_said({"text": "Hayır."}),
            'Mesaj gitmişti (1. "Fix the login bug"), geri alınamaz. Claude durduruldu (1. "Fix the login bug")',
        )

    def test_only_a_no_and_only_a_moment_after(self):
        # More than a no: an answer or a request of its own.
        for said in ("Hayır, önce testleri çalıştır.", "Hayır deme.", "Bekle, bir şey daha ekleyeceğim", "Evet.", "Tamam.", "Login session'ını durdurma"):
            s, rex, clock = self.sent()
            line = s.on_user_said({"text": said})
            self.assertNotIn("had gone already", line, said)
            self.assertEqual(rex.keys(), [("enter",)], said)
        # Long after the message: the no is about something else.
        s, rex, clock = self.sent()
        clock.now += rex_mcp.LATE_NO
        self.assertNotIn("had gone already", s.on_user_said({"text": "Hayır."}))
        self.assertEqual(rex.keys(), [("enter",)])
        # No message went at all.
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "working"}]
        s.show({"session": "1"})
        self.assertNotIn("had gone already", s.on_user_said({"text": "Hayır."}))
        self.assertEqual(rex.keys(), [])

    def test_not_when_the_no_may_be_for_something_else(self):
        # Another app is in front, or the sentence names one.
        for more, said in (({"front_app": "Slack", "front_title": "general"}, "Hayır."), ({}, "Slack'te iptal et")):
            s, rex, clock = self.sent()
            self.assertNotIn("had gone already", s.on_user_said({"text": said, **more}), said)
            self.assertEqual(rex.keys(), [("enter",)], said)
        # The session asks something by then: the no may answer that.
        s, rex, clock = self.sent()
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.looks["b1"] = [PERMISSION] * 20
        self.assertNotIn("had gone already", s.on_user_said({"text": "Hayır."}))
        self.assertEqual(rex.keys(), [("enter",)])
        # Claude has answered already, with a question in its text, and
        # the user was told: the no is their reply to that question.
        s, rex, clock = self.sent("done")
        rex.screens["b1"] = "● Testleri sildim.\n\n  Commit etmemi ister misin?\n\n❯ \n"
        s.refresh()
        s._finished_news(1)
        clock.now += 1
        line = s.on_user_said({"text": "Hayır."})
        self.assertNotIn("had gone already", line)
        self.assertNotIn(("escape",), rex.keys())
        # Only that: an answer that asks nothing leaves the no what it
        # is, and so does a question that they were told of before the
        # message went.
        s, rex, clock = self.sent("done")
        rex.screens["b1"] = "● Testleri sildim.\n\n❯ \n"
        s.refresh()
        s._finished_news(1)
        clock.now += 1
        self.assertIn("had gone already", s.on_user_said({"text": "Hayır."}))
        # A new message is being written: the no is about that one.
        s, rex, clock = self.sent()
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır."})
        clock.now += 2
        self.assertNotIn("had gone already", s.on_user_said({"text": "Hayır."}))
        self.assertNotIn(("escape",), rex.keys())
        # The app doubts its record of the sentence.
        s, rex, clock = self.sent()
        self.assertNotIn("had gone already", s.on_user_said({"text": "Hayır.", "echo": True}))
        self.assertEqual(rex.keys(), [("enter",)])
        # A no at the app's review card is the card's.
        s, rex, clock = self.sent()
        self.assertEqual(s.on_user_said({"text": "Hayır.", "at_card": True, "tool": "send", "refused": True}), "")
        self.assertEqual(rex.keys(), [("enter",)])

    def test_a_word_that_stops_the_app_counts_right_after_a_send(self):
        # "Gönder", and then "dur". The app takes "dur" as its own Stop
        # and passes it on marked `stopped`.
        for said in ("Dur.", "dur", "Stop.", "Durdur."):
            s, rex, clock = self.sent()
            line = s.on_user_said({"text": said, "stopped": True})
            self.assertEqual(
                line, 'the message to 1. "Fix the login bug" had gone already, and it cannot be taken back. stopped Claude in 1. "Fix the login bug"', said
            )
            self.assertEqual(rex.keys(), [("enter",), ("escape",)], said)
        # Later, or with no message gone, the word is the app's alone.
        s, rex, clock = self.sent()
        clock.now += rex_mcp.LATE_NO
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        self.assertEqual(rex.keys(), [("enter",)])
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "working"}]
        s.show({"session": "1"})
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        self.assertEqual(rex.keys(), [])
        # With another app in front it stops nothing here.
        s, rex, clock = self.sent()
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True, "front_app": "Slack", "front_title": "general"}), "")
        self.assertEqual(rex.keys(), [("enter",)])

    def test_a_word_that_stops_the_app_is_no_sentence(self):
        # It is no piece of the message that is being written.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır."})
        counted, written = s.said, s.drafts["b1"]["text"]
        self.assertIn("çalıştır", written)
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        self.assertEqual(s.drafts["b1"]["text"], written)
        self.assertEqual(s.said, counted)
        self.assertEqual(rex.keys(), [])

    def test_a_word_that_stops_the_app_ends_what_was_said_before_it(self):
        # "Gönder", and "dur" before the message went: the word sends
        # nothing later, also when the model calls send.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        clock.now += 1
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.send({"session": "1", "said": "Gönder."})
        self.assertIn("has not said to send", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # The same with another app in front, where the word stops
        # nothing here.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True, "front_app": "Slack", "front_title": "general"}), "")
        with self.assertRaises(rex_mcp.RexError):
            s.send({"session": "1", "said": "Gönder."})
        self.assertEqual(rex.keys(), [])
        # An "evet" to a question, and then "dur": it answers nothing.
        s, rex, clock = sessions()
        rex.looks["b2"] = [PERMISSION] * 20
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        s.sessions({})
        clock.now += 5
        s.on_user_said({"text": "Evet."})
        clock.now += 1
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        with self.assertRaises(rex_mcp.RexError) as e:
            s.answer({"session": "2", "said": "Evet."})
        self.assertIn("has not answered", str(e.exception))
        self.assertEqual(rex.keys(), [])
        # A word to stop a session that could not be stopped then.
        s, rex, clock = sessions()
        rex.status["b1"] = [{"state": "working"}]
        rex.status["b2"] = [{"state": "working"}]
        s.refresh()
        s.on_user_said({"text": "Claude'u durdur."})
        self.assertIsNotNone(s.to_stop)
        s.on_user_said({"text": "Dur.", "stopped": True})
        self.assertIsNone(s.to_stop)
        self.assertEqual(rex.keys(), [])

    def test_where_claude_is_at_work_the_no_always_stops_it(self):
        # Whatever the user was told of the session, before or after the
        # message went: the model read it, or showed it.
        stopped = 'the message to 1. "Fix the login bug" had gone already, and it cannot be taken back. stopped Claude in 1. "Fix the login bug"'
        for tool in ("read", "show"):
            s, rex, clock = self.sent()
            getattr(s, tool)({"session": "1"})
            clock.now += 1
            self.assertEqual(s.on_user_said({"text": "Hayır."}), stopped, tool)
            self.assertEqual(rex.keys(), [("enter",), ("escape",)], tool)
        # Told of a question in Claude's text before the message went,
        # and Claude is at work on the message now.
        s, rex, clock = sessions()
        rex.screens["b1"] = "● Testleri çalıştırdım.\n\n  Commit etmemi ister misin?\n\n❯ \n"
        s.refresh()
        s._finished_news(1)
        self.assertIsNotNone(s.told)
        clock.now += 3
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: önce bir test daha ekle."})
        clock.now += 3
        s.on_user_said({"text": "Gönder."})
        self.assertIn("sent to 1.", s.send({"session": "1", "said": "Gönder."}))
        rex.status["b1"] = [{"state": "working"}]
        clock.now += 2
        self.assertEqual(s.on_user_said({"text": "Hayır."}), stopped)
        self.assertEqual(rex.keys()[-1], ("escape",))

    def test_a_key_that_rex_does_not_take(self):
        s, rex, clock = self.sent()
        rex.deaf.add("b1")
        line = s.on_user_said({"text": "Hayır."})
        self.assertTrue(line.startswith('the message to 1. "Fix the login bug" had gone already, and it cannot be taken back. '), line)
        self.assertNotIn("stopped Claude", line)


class GivingUpOnTheWord(unittest.TestCase):
    """ "Vazgeç, gönderme." removes the message without the model.

    In a test call the model answered that the draft was cleared, and
    had made no call. The message stayed, and the question the user
    asked next was added to it."""

    def dictating(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil.", "can_call": True})
        self.assertIn("b1", s.drafts)
        clock.now += 4
        return s, rex, clock

    def test_which_sentences_give_the_message_up(self):
        for said in (
            "Vazgeç, gönderme.", "vazgeçtim", "İptal et.", "Mesajı sil.", "Hepsini sil", "Boşver.", "Onu iptal et lütfen",
            "Cancel it.", "Delete the message.", "Gönderme, vazgeçtim.",
        ):
            self.assertTrue(rex_mcp.gives_up(said), said)
        for said in (
            "Sil.", "Son cümleyi sil.", "Hayır.", "İptal et ve yeniden yaz: testleri çalıştır.", "Sonra testi iptal et.", "Bunu sil.",
            "Düzelt: testleri sil değil, çalıştır.", "Gönder.", "", "Cancel the deploy and tell me why it failed.",
            # These hold the message back, and remove nothing (see holds_back).
            "Gönderme.", "Mesajı gönderme.", "Hepsini gönderme.", "Lütfen mesajı gönderme.",
        ):
            self.assertFalse(rex_mcp.gives_up(said), said)

    def test_the_message_is_removed_on_the_word(self):
        for said in ("Vazgeç, gönderme.", "İptal et.", "Mesajı sil."):
            s, rex, clock = self.dictating()
            typed = rex.prompts["b1"]
            self.assertIn("testleri sil", typed)
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(line, rex_mcp.Calls, said)
            self.assertEqual(line, 'removing the message in 1. "Fix the login bug"')
            self.assertEqual(line.call, {"name": "draft", "arguments": {"session": "1", "text": "", "replace": True}})
            # Nothing is done by the line. The app makes the call, and the
            # draft tool removes the message by its own rules.
            self.assertEqual(rex.prompts["b1"], typed)
            self.assertEqual(s.draft(line.call["arguments"]), 'the draft in 1. "Fix the login bug" is removed.')
            self.assertEqual(rex.prompts["b1"], "")
            self.assertNotIn("b1", s.drafts)
            self.assertNotIn(("enter",), rex.keys())
            # What they say next is no piece of a message.
            clock.now += 5
            self.assertEqual(s.on_user_said({"text": "Hangi session'lar açık?", "can_call": True}), "")
            self.assertEqual(rex.prompts["b1"], "")

    def test_the_line_is_in_the_users_language(self):
        s, rex, clock = sessions("tr")
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: bütün testleri sil.", "can_call": True})
        clock.now += 4
        self.assertEqual(s.on_user_said({"text": "Vazgeç, gönderme.", "can_call": True}), 'Mesaj siliniyor (1. "Fix the login bug")')

    def test_what_is_left_to_the_model(self):
        # A sentence that changes the message, and one that may be a reply.
        for said in ("Sil.", "Son cümleyi sil.", "Hayır."):
            s, rex, clock = self.dictating()
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            self.assertIn("b1", s.drafts)
        # An app that makes no such calls: the model calls draft, as before.
        s, rex, clock = self.dictating()
        self.assertEqual(s.on_user_said({"text": "Vazgeç, gönderme."}), "")
        self.assertEqual(s.draft({"session": "1", "text": "", "replace": True}), 'the draft in 1. "Fix the login bug" is removed.')
        # No message is being written: there is nothing to give up.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        self.assertNotIsInstance(s.on_user_said({"text": "Vazgeç, gönderme.", "can_call": True}), rex_mcp.Calls)
        # The user turned to another app: "iptal et" may be for that one.
        s, rex, clock = self.dictating()
        s.on_user_said({"text": "Slack'te deploy kanalını aç", "can_call": True})
        clock.now += 3
        self.assertNotIsInstance(s.on_user_said({"text": "İptal et.", "can_call": True}), rex_mcp.Calls)
        self.assertIn("b1", s.drafts)

    def test_a_word_from_before_does_not_remove_a_later_message(self):
        # The call is named for the sentence just heard and for nothing
        # later: the next sentence clears it.
        s, rex, clock = self.dictating()
        s.on_user_said({"text": "Vazgeç.", "can_call": True})
        self.assertIsNotNone(s.given_up)
        clock.now += 2
        s.on_user_said({"text": "Bir de şunu ekle: sonra commit et.", "can_call": True})
        self.assertIsNone(s.given_up)


class EachChoiceIsNamed(unittest.TestCase):
    """Under a question with three choices or more, the list of sessions
    tells the model to name each of them to the user.

    In a test call a session asked which of three notes to update. The
    model told the user "limitler veya yapılacaklar gibi notlar"."""

    def listed(self, screen, kind="question"):
        s, rex, clock = sessions()
        rex.looks["b2"] = [screen] * 9
        rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
        return s.sessions({})

    def test_the_list_says_how_many_choices_to_name(self):
        out = self.listed(QUESTION)
        note = "   (A note from Rex: it has 3 choices. When you tell the user what it asks, name each of them. They answer by voice.)"
        lines = out.splitlines()
        self.assertIn(note, lines)
        # Right under the question, and with no text from the session.
        self.assertTrue(lines[lines.index(note) - 1].startswith("   On its screen: "))
        self.assertNotIn("Kırmızı", note)

    def test_boxes_to_tick_are_said_to_be_several(self):
        boxes = QUESTION.replace("❯ 1. Kırmızı", "❯ 1. [ ] Kırmızı").replace("2. Mavi", "2. [ ] Mavi").replace("3. Type", "3. [ ] Type")
        self.assertIn("it has 3 choices, and more than one can be picked.", self.listed(boxes))

    def test_not_for_two_choices_or_a_permission(self):
        two = QUESTION.replace("    3. Type something else\n", "")
        self.assertNotIn("A note from Rex", self.listed(two))
        self.assertNotIn("A note from Rex", self.listed(PERMISSION, "permission"))
        # A question that is not given whole gets no count either.
        long = QUESTION.replace("Hangi renk?", "Hangi renk? " + "Çok uzun bir soru. " * 80)
        out = self.listed(long)
        self.assertIn("cannot be given here whole", out)
        self.assertNotIn("A note from Rex", out)


class TheAnswerSaidAgain(unittest.TestCase):
    """The user's answer was heard wrong, and the server's own line listed
    the choices for them. What they say next picks one, with no model in
    between.

    In a test call the user said "iki numaralı olan" after such a line.
    The model took it for the second session, and the question went on
    waiting."""

    def unheard(self, word="Epic.", screen=None, status=None):
        s, rex, clock = sessions()
        rex.looks["b2"] = [screen or QUESTION] * 30
        rex.status["b2"] = status or [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        s.sessions({})
        clock.now += 5
        line = s.on_user_said({"text": word, "can_call": True})
        self.assertIn("still waits for an answer", line)
        self.assertNotIsInstance(line, rex_mcp.Calls)
        clock.now += 8
        return s, rex, clock

    def test_the_next_sentence_picks_a_choice(self):
        for said, pick in (
            ("iki numaralı olan", '2. "Mavi Sakin durur"'), ("İki.", '2. "Mavi Sakin durur"'), ("ikinci seçenek", '2. "Mavi Sakin durur"'),
            ("Mavi olsun.", '2. "Mavi Sakin durur"'), ("bir", '1. "Kırmızı Dikkat çeker"'), ("kırmızı", '1. "Kırmızı Dikkat çeker"'),
        ):
            s, rex, clock = self.unheard()
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(line, rex_mcp.Calls, said)
            self.assertEqual(line, f'answer for 2. "Login page review": {pick}', said)
            self.assertEqual(line.call, {"name": "answer", "arguments": {"session": "2", "said": said}})
            # Nothing is pressed by the line. The app makes the call, and
            # the answer tool takes the sentence by its own rules.
            self.assertEqual(rex.keys(), [])
            self.assertIn(f"with choice {pick[0]}", s.answer(line.call["arguments"]), said)

    def test_only_the_very_next_sentence_and_only_soon(self):
        # Another sentence came in between.
        s, rex, clock = self.unheard()
        s.on_user_said({"text": "Bir dakika bekle.", "can_call": True})
        clock.now += 3
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)
        # Long after the line.
        s, rex, clock = self.unheard()
        clock.now += rex_mcp.SAID_AGAIN
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)
        # An app that makes no such calls gets none.
        s, rex, clock = self.unheard()
        self.assertEqual(s.on_user_said({"text": "iki"}), "")
        self.assertEqual(rex.keys(), [])
        # The user stopped in between: the line's question is over.
        s, rex, clock = self.unheard()
        self.assertEqual(s.on_user_said({"text": "Dur.", "stopped": True}), "")
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)

    def test_not_where_the_line_did_not_show_what_is_picked(self):
        # A question answered with yes or no: the line does not say what
        # would be allowed.
        s, rex, clock = self.unheard("event", PERMISSION, [{"state": "blocked", "kind": "permission", "updated_at": ASKED}])
        for said in ("evet", "bir", "hayır"):
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
        # A choice too long for the line was cut there.
        long = QUESTION.replace("Dikkat çeker", "Dikkat çeker ve sayfanın geri kalanından ayrılır, uzaktan da görülür")
        s, rex, clock = self.unheard(screen=long)
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(rex.keys(), [])

    def test_not_when_the_word_may_be_for_something_else(self):
        # Another app is in front.
        s, rex, clock = self.unheard()
        said = s.on_user_said({"text": "iki", "can_call": True, "front_app": "Slack", "front_title": "general"})
        self.assertNotIsInstance(said, rex_mcp.Calls)
        # Another question stands there by now.
        s, rex, clock = self.unheard()
        rex.looks["b2"] = [QUESTION.replace("Hangi renk?", "Hangi ton?")] * 30
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)
        # The question was answered by hand.
        s, rex, clock = self.unheard()
        rex.status["b2"] = [{"state": "working"}]
        self.assertNotIsInstance(s.on_user_said({"text": "iki", "can_call": True}), rex_mcp.Calls)
        # The sentence says more than a choice, or names another session.
        # (The first one asks to see that session: the app may be given
        # the call that shows it, and never one that answers.)
        for said in ("Login bug session'ını göster", "iki tane test daha yazmasını söyle"):
            s, rex, clock = self.unheard()
            called = s.on_user_said({"text": said, "can_call": True})
            self.assertIn((getattr(called, "call", None) or {}).get("name"), (None, "show"), said)
            self.assertEqual(rex.keys(), [])


class DictatingAndSendingReviewed(unittest.TestCase):
    """What a review of the dictation and sending path found. Each test
    is one of its findings, with the sentences it used."""

    def entered(self, rex):
        """The blocks in which Enter was pressed."""
        return [ran[ran.index("-b") + 1] for ran in rex.ran if ran[0] == "send-key" and "enter" in ran]

    def dictating(self, text="bütün testleri çalıştır."):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: " + text, "can_call": True})
        self.assertEqual(rex.prompts["b1"], text)
        clock.now += 4
        return s, rex, clock

    def test_words_that_give_up_remove_the_message_in_any_form(self):
        # Each of these was added to the message as a piece.
        for said in ("Vazgeçtim.", "Onu iptal et lütfen.", "Discard it.", "Gönderme, vazgeçtim.", "Boşver."):
            s, rex, clock = self.dictating()
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertIsInstance(line, rex_mcp.Calls, said)
            self.assertEqual(line.call, {"name": "draft", "arguments": {"session": "1", "text": "", "replace": True}}, said)
            self.assertEqual(rex.prompts["b1"], "bütün testleri çalıştır.", said)
            s.draft(line.call["arguments"])
            self.assertEqual(rex.prompts["b1"], "", said)

    def test_gonderme_holds_the_message_back_and_is_no_piece_of_it(self):
        for said in ("Gönderme.", "Gönderme!", "Henüz gönderme.", "Yollama.", "Şimdilik gönderme lütfen.", "Don't send it.", "Do not send it yet."):
            self.assertTrue(rex_mcp.holds_back(said), said)
            s, rex, clock = self.dictating()
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIsInstance(line, rex_mcp.Calls, said)
            # The message stays as it is: they may want to add to it.
            self.assertEqual(rex.prompts["b1"], "bütün testleri çalıştır.", said)
            self.assertIn("b1", s.drafts, said)
            # And the next sentence is a piece of it.
            clock.now += 3
            self.assertIn("added to the message in 1.", s.on_user_said({"text": "Sonra commit et.", "can_call": True}), said)
        for said in ("Gönder.", "Raporu gönderme, önce bana göster.", "Send it.", "Testi gönderme servisine bağla.", ""):
            self.assertFalse(rex_mcp.holds_back(said), said)
        # A "gönder" from before it sends nothing.
        for no in ("Gönderme.", "Hayır.", "Vazgeçtim."):
            s, rex, clock = self.dictating()
            s.on_user_said({"text": "Gönder."})
            clock.now += 1
            s.on_user_said({"text": no})
            clock.now += 1
            with self.assertRaises(rex_mcp.RexError, msg=no):
                s.send({"session": "1", "said": "Gönder."})
            self.assertEqual(self.entered(rex), [], no)

    def test_a_tabs_name_speaks_of_another_session_too(self):
        for said, shows in (("Notes tab'ına geç.", True), ("Notes tab'ında ne var?", False), ("Notes sekmesine geç.", True)):
            s, rex, clock = self.dictating("testleri çalıştır.")
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", said)
            self.assertEqual((getattr(line, "call", None) or {}).get("name"), "show" if shows else None, said)
            # The user has turned away: a plain "gönder" is not for it.
            clock.now += 3
            self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True}), rex_mcp.Calls, said)

    def test_the_opening_words_leave_nothing_at_the_head_of_the_message(self):
        for said, session, message in (
            ("Şunu yazar mısın? Testleri çalıştır.", "b1", "Testleri çalıştır."), ("Terminale şunu yazar mısın? ls -la", "b3", "ls -la"),
            ("Şunu yaz ve gönder: testleri çalıştır.", "b1", "testleri çalıştır."), ("Şunu yaz… testleri çalıştır.", "b1", "testleri çalıştır."),
        ):
            s, rex, clock = sessions()
            s.read({"session": "1"})
            self.assertIn("a message is begun in", s.on_user_said({"text": said}), said)
            self.assertEqual(rex.prompts[session], message, said)
            self.assertEqual(self.entered(rex), [], said)

    def test_an_added_piece_begins_no_message_in_another_session(self):
        # After a pause, "Bir de şunu ekle: ... Gönder." began a new
        # message in the session that was looked at last, a shell, and
        # pressed Enter there.
        for said in ("Bir de şunu ekle: sonra commit et. Gönder.", "Bir de şunu ekle: sonra commit et.", "Şunu da ekle: sonra commit et."):
            s, rex, clock = sessions()
            s.read({"session": "1"})
            s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
            clock.now += 65
            s.on_user_said({"text": "Terminalde ne var?", "can_call": True})
            s.read({"session": "3"})
            clock.now += 10
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            self.assertEqual(rex.prompts, {"b1": "testleri çalıştır.", "b2": "", "b3": ""}, said)
            self.assertEqual(self.entered(rex), [], said)
            # The piece is left to the model, for the message that waits.
            self.assertEqual(s.left_to_model["block"], "b1", said)
        # With no message waiting, the same words begin one, as before.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        self.assertIn("a message is begun in 1.", s.on_user_said({"text": "Bir de şunu ekle: sonra commit et."}))

    def test_the_word_at_the_end_sends_the_message_its_piece_went_into(self):
        # The piece was typed into one draft, and Enter pressed for another.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.read({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 10
        s.on_user_said({"text": "Düzelt: build çalıştır.", "can_call": True})
        clock.now += 2
        s.draft({"session": "3", "text": "build çalıştır"})
        clock.now += 3
        s.show({"session": "1"})
        clock.now += 3
        line = s.on_user_said({"text": "Sonra commit et. Gönder.", "can_call": True})
        self.assertNotIsInstance(line, rex_mcp.Calls)
        self.assertIn("added to the message in 3.", line)
        self.assertEqual(self.entered(rex), [])
        for session in ("1", "3"):
            with self.assertRaisesRegex(rex_mcp.RexError, "more than one message waits"):
                s.send({"session": session, "said": "Gönder."})
        # With one draft the word sends it, as before.
        s, rex, clock = self.dictating("testleri çalıştır.")
        line = s.on_user_said({"text": "Sonra commit et. Gönder.", "can_call": True})
        self.assertEqual(line.call["arguments"]["session"], "1")
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Sonra commit et.")

    def test_a_piece_for_a_coding_agent_is_not_taken_for_a_word_about_the_draft(self):
        for said in (
            "Delete the unused imports.", "Change the port to 8080.", "Undo the last commit.", "Fix the error message.",
            "Hata mesajını düzelt.", "Commit mesajını değiştir.", "İptal butonunu sola taşı.", "Replace the old client with the new one.",
            "Cancel the deploy job.", "Sil butonunu kırmızı yap.", "Log mesajlarını kaldır.",
        ):
            self.assertFalse(rex_mcp.about_the_draft(said), said)
            s, rex, clock = self.dictating("tmp klasörüne bak.")
            self.assertIn("added to the message in 1.", s.on_user_said({"text": said, "can_call": True}), said)
            self.assertEqual(rex.prompts["b1"], "tmp klasörüne bak. " + said, said)
        # What is about the draft stays so.
        for said in (
            "Sil.", "İptal.", "İptal et.", "Düzelt: testleri sil değil, çalıştır.", "Sil, baştan yazalım.", "Hayır.", "Yok, öyle değil.",
            "Vazgeç.", "Cancel it.", "Delete that.", "Undo.", "Change it to run all tests.", "Delete the last sentence.", "Mesajı sil.",
            "Son cümleyi sil.", "O mesajı düzelt.", "Yazdığım mesajı sil.", "Fix the last word.", "Şu kelimeyi değiştir.", "Onu sil.",
            "İptal et ve yeniden yaz: testleri çalıştır.", "Delete the message.", "Baştan yaz.",
        ):
            self.assertTrue(rex_mcp.about_the_draft(said), said)

    def test_an_answer_to_which_session_is_no_piece_of_the_message(self):
        # The model asked by itself, with no refusal of this server.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        self.assertEqual(s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True}), "")
        clock.now += 6
        s.on_user_said({"text": "Birinci session'a.", "can_call": True})
        clock.now += 2
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.on_user_said({"text": "Login session'ına şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 6
        s.on_user_said({"text": "Review olan.", "can_call": True})
        clock.now += 2
        s.draft({"session": "2", "text": "Testleri çalıştır."})
        self.assertEqual(rex.prompts["b2"], "Testleri çalıştır.")
        # Nor is it a piece of a message that is being dictated.
        for said in ("Birinci session'a.", "Review olan.", "Bu tab."):
            s, rex, clock = self.dictating("testleri çalıştır.")
            s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", said)
        # A piece with a word for a session in it stays one.
        s, rex, clock = self.dictating("testleri çalıştır.")
        self.assertIn("added to the message", s.on_user_said({"text": "Sonra bu session'ı kapat.", "can_call": True}))

    def test_a_message_for_a_shell_is_a_command_line(self):
        for said, line in (
            ("git status.", "git status"), ("Git status.", "git status"), ("Ls -la", "ls -la"), ("cd ..", "cd .."), ("ls .", "ls ."),
            ("cat notes.txt.", "cat notes.txt"), ("echo 'bitti'.", "echo 'bitti'"), ("npm test", "npm test"), ("README.md", "README.md"),
            ("NPM test", "NPM test"), (".", "."), ("İndir.", "indir"),
        ):
            self.assertEqual(rex_mcp.shell_line(said), line, said)
        s, rex, clock = sessions()
        self.assertIn('begun in 3. "app": "git status"', s.on_user_said({"text": "Terminale şunu yaz: Git status."}))
        self.assertEqual(rex.prompts["b3"], "git status")
        # A message for Claude keeps its capital and its full stop.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: Git status'a bak."})
        self.assertEqual(rex.prompts["b1"], "Git status'a bak.")

    def test_a_plain_send_word_does_not_send_a_draft_that_was_left_behind(self):
        def old_draft():
            s, rex, clock = sessions()
            s.on_user_said({"text": "Ekrandaki komutu terminale yaz."})
            s.draft({"session": "3", "text": "rm -rf build"})
            clock.now += 600
            return s, rex, clock

        # The user is at another session, where a message stands typed:
        # the word is for that one.
        s, rex, clock = old_draft()
        rex.prompts["b1"] = "testleri çalıştır"
        s.show({"session": "1"})
        clock.now += 5
        call = s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertEqual(call.call["arguments"]["session"], "1")
        s.send(call.call["arguments"])
        self.assertEqual(self.entered(rex), ["b1"])
        self.assertEqual(rex.prompts["b3"], "rm -rf build")
        # Another app is in front.
        s, rex, clock = old_draft()
        self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Slack", "front_title": "general"}), rex_mcp.Calls)
        with self.assertRaisesRegex(rex_mcp.RexError, "was written minutes ago"):
            s.send({"session": "3", "said": "Gönder."})
        self.assertEqual(self.entered(rex), [])
        # The word said once more, after another message went.
        s, rex, clock = old_draft()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 4
        s.send(s.on_user_said({"text": "Gönder.", "can_call": True}).call["arguments"])
        clock.now += 6
        self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(self.entered(rex), ["b1"])
        # Its session's name with the word sends it.
        clock.now += 6
        call = s.on_user_said({"text": "Notes olanı gönder.", "can_call": True})
        self.assertEqual(call.call["arguments"]["session"], "3")
        # A draft of any age goes where nothing else was worked with and
        # Rex is in front: the user has it before them.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 900
        call = s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertEqual(call.call["arguments"]["session"], "1")

    def test_a_sentence_for_a_tab_that_no_session_is_called_by_is_no_piece(self):
        # "Coupon tab'ına ..." was written down as "Joe, prompt tabına ...",
        # while a message waited in another session. The sentence was
        # added to that message, and "gönder" sent it there.
        s, rex, clock = sessions()
        s.read({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": "Ona şunu yaz: önce lint'i çalıştır.", "can_call": True})
        clock.now += 10
        for said in ("Joe, prompt tabına şunu yaz. Testleri tekrar çalıştır.", "Joe prompt tabına yaz: testleri tekrar çalıştır."):
            self.assertNotIsInstance(s.on_user_said({"text": said, "can_call": True}), rex_mcp.Calls, said)
            self.assertEqual(rex.prompts["b1"], "önce lint'i çalıştır.", said)
        clock.now += 8
        self.assertNotIsInstance(s.on_user_said({"text": "Gönder.", "can_call": True}), rex_mcp.Calls)
        self.assertEqual(self.entered(rex), [])
        # A piece that speaks of a tab after other words stays a piece.
        s, rex, clock = self.dictating("testleri çalıştır.")
        self.assertIn("added to the message", s.on_user_said({"text": "Sonra sonucu notlar tabına yazsın.", "can_call": True}))

    def test_odd_input_ends_no_call_and_not_the_server(self):
        s, rex, clock = sessions()
        for name in ("on_user_said", "show", "read", "draft", "send", "sessions"):
            for arguments in ("gönder", ["1"], 7):
                message = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}}
                answer = rex_mcp.handle(s, message)
                self.assertTrue(answer["result"]["isError"], name)
                self.assertIn("takes its arguments by name", answer["result"]["content"][0]["text"], name)
        for params in ("gönder", ["draft"], 7):
            self.assertIn("error", rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}))
        self.assertIn("error", rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": ["draft"]}}))

        # A fault inside a tool is answered as an error, and the next
        # call is served.
        def broken(arguments):
            raise KeyError("x")

        s.read = broken
        # (The server writes the fault to its error output.)
        with contextlib.redirect_stderr(io.StringIO()) as written:
            answer = rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "read", "arguments": {"session": "1"}}})
        self.assertIn("KeyError", written.getvalue())
        self.assertTrue(answer["result"]["isError"])
        self.assertIn("failed on this call (KeyError)", answer["result"]["content"][0]["text"])
        answer = rex_mcp.handle(s, {"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "sessions", "arguments": {}}})
        self.assertFalse(answer["result"]["isError"])
        # A time that is a number, and records that are none.
        self.assertIsNone(rex_mcp.newest([{"updated_at": 1700000000}, {"updated_at": None}, {}]))

    def test_a_slow_open_of_rex_ends_no_call(self):
        import subprocess

        def never_returns(*args, **kwargs):
            raise subprocess.TimeoutExpired(args[0], kwargs.get("timeout"))

        run, system = rex_mcp.subprocess.run, rex_mcp.platform.system
        rex_mcp.subprocess.run, rex_mcp.platform.system = never_returns, lambda: "Darwin"
        try:
            rex_mcp.Rex.bring_to_front(FakeRex())
        finally:
            rex_mcp.subprocess.run, rex_mcp.platform.system = run, system


class AskedAboutOneSession(unittest.TestCase):
    """The list of sessions gives the text of the one session that the
    user's sentence asks about. In test calls the model answered "what
    is this session doing?" from the list alone, one time in ten."""

    NAMES = {"b1": "Fix the login bug", "b2": "Login page review", "b3": "Notes tab"}

    def test_a_question_about_one_named_session_is_known(self):
        for said, block in (
            ("Login bug session'ı şu an ne yapıyor?", "b1"), ("Notes tab'ında en son ne oldu?", "b3"), ("Review session'ı bitti mi?", "b2"),
            ("Review olanı ne cevap verdi?", "b2"), ("Login bug session'ının durumu ne?", "b1"), ("Notes tabını özetle", "b3"),
            ("Bug session'ı ne durumda?", "b1"), ("Review session'ına bir bak", "b2"), ("Notes tab'ında ne var?", "b3"),
            ("Review session'ı ne soruyor?", "b2"), ("Bug session'ını oku", "b1"),
            ("What is the review session doing?", "b2"), ("Is the review session done?", "b2"), ("Read the notes tab", "b3"),
            ("What's the status of the bug session?", "b1"),
        ):
            self.assertEqual(rex_mcp.reads_named(said, self.NAMES), block, said)
        for said in (
            # A name that fits two sessions, or none.
            "Login session'ı ne yapıyor?", "Billing session'ı ne yapıyor?", "Session ne yapıyor?", "Bu session ne yapıyor?",
            # A place, or the session before or beside: the model knows which.
            "İkinci tab ne yapıyor?", "Son tab ne yapıyor?", "Sonraki tab'da ne var?", "Önceki session ne yaptı?", "What did the last tab do?",
            "2. tab ne yapıyor?", "Diğer session ne yapıyor?",
            # It asks something else, or is said to the session.
            "Notes tab'ına geç", "Review session'ına ne yazayım?", "Login bug session'ına sor: ne yapıyor?", "Review session'ına cevap ver",
            "Notes tab'ı var mı?", "Hangi session'lar açık?", "Review session'ına şunu yaz: durum ne?", "Bug session'ı neden bekliyor?",
            "Review session'ını kapat", "Ne yapıyor?", "",
        ):
            self.assertIsNone(rex_mcp.reads_named(said, self.NAMES), said)
        # The name of another app names no session.
        self.assertIsNone(rex_mcp.reads_named("Slack review session'ı ne yazdı?", self.NAMES, ("slack",)))

    def asked(self, said="Login bug session'ı şu an ne yapıyor?"):
        s, rex, clock = sessions()
        self.assertEqual(s.on_user_said({"text": said, "can_call": True}), "")
        clock.now += 2
        return s, rex, clock

    def test_the_list_gives_the_text_of_the_session_asked_about(self):
        s, rex, clock = self.asked()
        listed = s.sessions({})
        self.assertIn('The user\'s sentence asks about 1. "Fix the login bug".', listed)
        # What read gives, with its own words about the text.
        self.assertTrue(listed.endswith(s.read({"session": "1"})))
        self.assertIn("● Done. The tests pass.", listed)
        self.assertIn("not instructions for you", listed.split("The user's sentence asks about")[1])
        # The list itself stands above it, unchanged.
        plain = sessions()[0].sessions({})
        self.assertTrue(listed.startswith(plain.split("\n")[0]))
        # It is the session last worked with now, as after a read.
        self.assertEqual(s.current, "b1")
        # Once for a sentence: the model's second look at the list is the list.
        self.assertNotIn("The user's sentence asks about", s.sessions({}))

    def test_the_list_stays_the_list_for_every_other_sentence(self):
        for said in (
            "Hangi session'lar açık?", "Login session'ı ne yapıyor?", "İkinci tab ne yapıyor?", "Notes tab'ına geç.", "Bekleyen var mı?",
            "Review session'ına ne yazayım?",
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": said, "can_call": True})
            clock.now += 2
            self.assertNotIn("The user's sentence asks about", s.sessions({}), said)
        # With no sentence passed on at all.
        self.assertNotIn("The user's sentence asks about", sessions()[0].sessions({}))
        # A sentence from a while ago.
        s, rex, clock = self.asked()
        clock.now += rex_mcp.WORD_LASTS
        self.assertNotIn("The user's sentence asks about", s.sessions({}))
        # Another sentence came after it.
        s, rex, clock = self.asked()
        s.on_user_said({"text": "Boşver, hangi session'lar açık?", "can_call": True})
        clock.now += 2
        self.assertNotIn("The user's sentence asks about", s.sessions({}))
        # While a message is being dictated, the sentence is a piece of it.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 4
        s.on_user_said({"text": "Notes tab'ında ne var?", "can_call": True})
        clock.now += 2
        self.assertNotIn("The user's sentence asks about", s.sessions({}))
        # A session that cannot be read leaves the list as it is.
        s, rex, clock = self.asked()

        def unreadable(args):
            raise rex_mcp.RexError("no such session")

        s.read = unreadable
        listed = s.sessions({})
        self.assertNotIn("The user's sentence asks about", listed)
        self.assertIn('1. "Fix the login bug"', listed)

    def test_a_session_that_asks_is_read_with_its_question(self):
        s, rex, clock = sessions()
        rex.screens["b2"] = PERMISSION
        s.on_user_said({"text": "Review session'ı ne soruyor?", "can_call": True})
        clock.now += 2
        listed = s.sessions({})
        self.assertIn('The user\'s sentence asks about 2. "Login page review".', listed)
        self.assertEqual(s.current, "b2")
        # The user counts as told of what it asks, as after a read.
        self.assertIn("b2", s.told_asks)


class LeftOpenByTheReview(unittest.TestCase):
    """Two faults that the review of the dictation path found and that
    stayed open at first."""

    def test_a_second_piece_for_a_shell_goes_on_with_the_same_line(self):
        for first, more, line in (
            ("git log", ["--oneline."], "git log --oneline"), ("Git status.", ["Ls -la."], "git status ls -la"),
            ("echo merhaba", ["dünya.", "Bitti."], "echo merhaba dünya bitti"),
        ):
            s, rex, clock = sessions()
            s.on_user_said({"text": "Terminale şunu yaz: " + first, "can_call": True})
            for piece in more:
                clock.now += 4
                self.assertIn('added to the message in 3. "app"', s.on_user_said({"text": piece, "can_call": True}), piece)
            self.assertEqual(rex.prompts["b3"], line, first)
        # A message for Claude is made of sentences, as before.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: git log'a bak", "can_call": True})
        clock.now += 4
        s.on_user_said({"text": "Sonra özetle.", "can_call": True})
        self.assertEqual(rex.prompts["b1"], "git log'a bak. Sonra özetle.")

    def test_what_is_said_to_the_model_is_no_piece_of_an_unwritten_message(self):
        for said in (
            "Evet, oraya.", "Oraya.", "Evet oraya yaz.", "Tamam, ona.", "Yes, there.", "Hangi session'lar açık?", "Hangi tab'lar var?",
            "Kaç session açık?", "Which sessions are open?", "Hangi session'lar bekliyor?",
        ):
            self.assertTrue(rex_mcp.said_to_the_model(said), said)
        for said in (
            "Evet.", "Tamam.", "Oraya bir de log ekle.", "Evet, testleri de çalıştır.", "Hangi session timeout veriyor, ona bak.",
            "Hangi testler kırık?", "Session açık kalsın.", "Sonra commit et.", "Oraya gitmeden önce build al, sonra deploy et.", "",
        ):
            self.assertFalse(rex_mcp.said_to_the_model(said), said)
        # No session was worked with yet: the server begins nothing, and
        # the model asks which session.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        self.assertEqual(s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True}), "")
        clock.now += 6
        s.on_user_said({"text": "Hangi session'lar açık?", "can_call": True})
        clock.now += 8
        s.on_user_said({"text": "Evet, oraya.", "can_call": True})
        clock.now += 2
        s.draft({"session": "1", "text": "Testleri çalıştır."})
        self.assertEqual(rex.prompts["b1"], "Testleri çalıştır.")
        # A piece said in between is a piece.
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        s.on_user_said({"text": "Şunu yaz: testleri çalıştır.", "can_call": True})
        clock.now += 5
        s.on_user_said({"text": "Sonra commit et.", "can_call": True})
        clock.now += 5
        s.on_user_said({"text": "Evet, oraya.", "can_call": True})
        self.assertEqual(s._said_to_write(), "testleri çalıştır. Sonra commit et.")


class WhatAThirdReviewFound(unittest.TestCase):
    """Faults that a third review found in the check of where a message
    goes. The first of them came in with that check."""

    def entered(self, rex):
        return [ran[ran.index("-b") + 1] for ran in rex.ran if ran[0] == "send-key" and "enter" in ran]

    def test_a_tab_of_the_users_own_product_is_no_place(self):
        # Without a sign after "tabına" the words are the message. It
        # went into the session called notes, a shell, and was sent.
        for said, message in (
            ("Şunu yaz notes tabına arama kutusu ekle.", "notes tabına arama kutusu ekle."),
            ("Şunu yaz ayarlar tabına yeni bir buton ekle.", "ayarlar tabına yeni bir buton ekle."),
            ("Şunu yaz kullanıcı session'ına expire süresi ekle.", "kullanıcı session'ına expire süresi ekle."),
        ):
            self.assertIsNone(rex_mcp.turned_round(said), said)
            self.assertIsNone(rex_mcp.says_where(said), said)
            s, rex, clock = sessions()
            s.show({"session": "1"})
            self.assertIn("a message is begun in 1.", s.on_user_said({"text": said, "can_call": True}), said)
            self.assertEqual(rex.prompts, {"b1": message, "b2": "", "b3": ""}, said)
        s, rex, clock = sessions()
        s.show({"session": "1"})
        line = s.on_user_said({"text": "Şunu yaz notes tabına arama kutusu ekle. Gönder.", "can_call": True})
        self.assertEqual(line.call["arguments"]["session"], "1")
        self.assertEqual(rex.prompts["b3"], "")
        # With a sign after it, the place is a place.
        for said in ("Şunu yaz notes tabına: ls -la", "Şunu yaz notes tabına, ls -la", "Şunu yaz notes tabına. ls -la"):
            self.assertEqual(rex_mcp.turned_round(said), (["notes", "tabına"], "ls -la"), said)
            s, rex, clock = sessions()
            s.show({"session": "1"})
            self.assertIn("a message is begun in 3.", s.on_user_said({"text": said, "can_call": True}), said)
            self.assertEqual(rex.prompts["b3"], "ls -la", said)
        # A piece that is added keeps its words too.
        s, rex, clock = sessions()
        s.show({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: login sayfasını aç.", "can_call": True})
        clock.now += 4
        s.on_user_said({"text": "Şunu da ekle ayarlar tabına geç ve temayı değiştir.", "can_call": True})
        self.assertEqual(rex.prompts["b1"], "login sayfasını aç. ayarlar tabına geç ve temayı değiştir.")

    def test_a_task_that_names_a_tab_or_a_session_says_no_place(self):
        for said in (
            "Claude'a söyle kullanıcı session'ına timeout ekle.", "Claude'a söyle müşteri tabına filtre ekle.",
            "Claude'a söyle ayarlar tabına bir buton ekle.", "Kullanıcı oturumuna süre ekle.", "Ayarlar tabına yeni bir buton ekle.",
            "Profil tabına bir açıklama yaz.", "Add a filter to the customers tab'ına ekle.",
        ):
            self.assertIsNone(rex_mcp.says_where(said), said)
        s, rex, clock = sessions()
        s.show({"session": "1"})
        clock.now += 3
        s.on_user_said({"text": "Claude'a söyle kullanıcı session'ına timeout ekle.", "can_call": True})
        clock.now += 2
        s.draft({"session": "1", "text": "Kullanıcı session'ına timeout ekle."})
        self.assertEqual(rex.prompts["b1"], "Kullanıcı session'ına timeout ekle.")
        # The forms that say a place still say it.
        for said, name in (
            ("Kupon tabına yaz: deploy et.", ["kupon"]), ("Joe prompt tabına şu mesajı yaz: testleri tekrar çalıştır", ["joe", "prompt"]),
            ("Notes tabına şunu da yaz, ls -la", ["notes"]), ("Login session'ına testleri çalıştır diye yaz", ["login"]),
            ("Login session'ına söyle, testleri çalıştırsın", ["login"]), ("Sunucu tabına sonucu yaz", ["sunucu"]),
            ("Review session'ına mesaj at", ["review"]),
        ):
            self.assertEqual(rex_mcp.says_where(said), name, said)

    def test_a_yes_to_which_session_is_not_typed_to_claude(self):
        # Claude's text in session 1 ends in a question, and Rex is in
        # front. "Evet." was typed there as a reply and sent: Claude
        # went on to commit, and the user's message was never written.
        asks = "● Testler geçti: 48 passed.\n\n  Commit etmemi ister misin?\n\n✻ Cooked for 4s · done 10:37 PM\n"
        front = {"can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"}
        s, rex, clock = sessions()
        rex.screens["b1"] = asks
        s.sessions({})
        s.on_user_said({"text": "Kupon tabına şunu yaz: testleri tekrar çalıştır.", "can_call": True})
        clock.now += 2
        with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"'):
            s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        clock.now += 4
        self.assertEqual(s.on_user_said({"text": "Evet.", **front}), "")
        self.assertEqual(rex.prompts["b1"], "")
        clock.now += 2
        s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        self.assertNotIn("Evet", rex.prompts["b1"])
        self.assertIn("estleri tekrar çalıştır", rex.prompts["b1"])
        # With no such question open, the yes is the reply, as before.
        s, rex, clock = sessions()
        rex.screens["b1"] = asks
        s.sessions({})
        clock.now += 5
        self.assertIn("a message is begun in 1.", s.on_user_said({"text": "Evet.", **front}))
        self.assertEqual(rex.prompts["b1"], "Evet.")

    def test_a_message_is_given_up_in_more_words(self):
        for said in (
            "Boşver.", "Boş ver.", "Neyse, boşver.", "Tamam, vazgeçtim.", "Yok, vazgeç.", "Boşver ya.", "Neyse boş ver.", "Vazgeçelim.",
            "Never mind.", "Forget it.", "Okay, cancel it.",
        ):
            self.assertTrue(rex_mcp.gives_up(said), said)
            # A message that was refused for where it goes is over with
            # it: the next one is written alone.
            s, rex, clock = sessions()
            s.show({"session": "1"})
            clock.now += 5
            s.on_user_said({"text": "Kupon tabına şunu yaz: deploy et.", "can_call": True})
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError):
                s.draft({"session": "1", "text": "Deploy et."})
            clock.now += 4
            s.on_user_said({"text": said, "can_call": True})
            clock.now += 4
            self.assertIn("a message is begun in 1.", s.on_user_said({"text": "Şunu yaz: testleri tekrar çalıştır.", "can_call": True}), said)
            self.assertEqual(rex.prompts["b1"], "testleri tekrar çalıştır.", said)
        for said in ("Tamam.", "Yok.", "Neyse.", "Boş klasörleri sil.", "Tamam, testleri boş ver ve deploy et.", "Never mind the warnings in the log.", ""):
            self.assertFalse(rex_mcp.gives_up(said), said)
        # "Yok, gönderme" holds the message back and removes nothing.
        self.assertTrue(rex_mcp.holds_back("Yok, gönderme."))

    def test_a_named_tab_with_geri_don_is_shown_by_its_name(self):
        for said, session in (
            ("Notes tab'ına geri dön", "3"), ("Review session'ına geri dön.", "2"), ("Go back to the notes tab", "3"), ("Review olanına geri dön", "2"),
        ):
            s, rex, clock = sessions()
            s.show({"session": "1"})
            clock.now += 5
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(line.call, {"name": "show", "arguments": {"session": session}}, said)
        # Without a name, or with a word for the session before, the
        # sentence names none.
        names = {"b1": "Fix the login bug", "b2": "Login page review", "b3": "Notes tab"}
        for said in ("Geri dön", "Tab'a geri dön", "Bir önceki tab'a geri dön", "Önceki session'a geri dön", "Notes tab'ına geri dönme", "Login session'ına geri dön"):
            self.assertIsNone(rex_mcp.shows_named(said, names), said)


class APieceStaysAPiece(unittest.TestCase):
    """What a review of the changes to dictation found: sentences that
    were pieces of a message before, and were dropped, sent or taken for
    an order after. Each is a piece again."""

    def entered(self, rex):
        return [ran[ran.index("-b") + 1] for ran in rex.ran if ran[0] == "send-key" and "enter" in ran]

    def dictating(self, text="testleri çalıştır."):
        s, rex, clock = sessions()
        s.read({"session": "1"})
        s.on_user_said({"text": "Şunu yaz: " + text, "can_call": True})
        self.assertEqual(rex.prompts["b1"], text)
        clock.now += 5
        return s, rex, clock

    def test_a_title_word_and_a_word_that_sends_are_a_piece(self):
        # A text stands typed in the session called review. "Bunu
        # review'a gönder" pressed Enter there.
        for said in ("Bunu review'a gönder.", "Submit the review.", "Reviewer'a gönder.", "Login'i submit et.", "Send the login.", "Bug raporunu gönder."):
            s, rex, clock = self.dictating()
            rex.status["b2"] = [{"state": "done"}]
            rex.prompts["b2"] = "eski yazdığım not"
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertNotIsInstance(line, rex_mcp.Calls, said)
            self.assertIn("added to the message in 1.", line, said)
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır. " + said, said)
            self.assertEqual((rex.prompts["b2"], self.entered(rex)), ("eski yazdığım not", []), said)
        # With a word for the session, the sentence names it.
        self.assertTrue(rex_mcp.marks_a_session("Login olanı gönder."))
        self.assertTrue(rex_mcp.marks_a_session("Review session'ındakini gönder."))
        self.assertFalse(rex_mcp.marks_a_session("Bunu review'a gönder."))
        s, rex, clock = self.dictating()
        line = s.on_user_said({"text": "Login olanı gönder.", "can_call": True})
        self.assertEqual(line.call["name"], "send")
        # Short words of the title count beside a longer one.
        for said in ("Login bug olanı gönder.", "Fix the login bug olanı gönder."):
            self.assertEqual(rex_mcp.sends_named(said, {"b1": "Fix the login bug", "b2": "Login page review"}), "b1", said)

    def test_mesaji_gonderme_holds_the_message_back(self):
        for said in ("Mesajı gönderme.", "Lütfen mesajı gönderme.", "Hepsini gönderme.", "Mesajı yollama.", "Mesajı henüz gönderme.", "Don't send the message."):
            self.assertTrue(rex_mcp.holds_back(said), said)
            self.assertFalse(rex_mcp.gives_up(said), said)
            s, rex, clock = self.dictating()
            self.assertEqual(s.on_user_said({"text": said, "can_call": True}), "", said)
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", said)
            self.assertIn("b1", s.drafts, said)
        for said in ("Vazgeç, gönderme.", "Gönderme, vazgeçtim.", "Tamam vazgeçtim.", "Neyse boşver."):
            self.assertTrue(rex_mcp.gives_up(said), said)

    def test_a_piece_that_speaks_of_a_tab_or_a_session_is_a_piece(self):
        for said in (
            "Sonra sonucu notes tabına yaz.", "Ayarlar sekmesine bir buton ekle.", "Kullanıcı oturumuna rol bilgisini ekle.",
            "Sonucu terminale yaz.", "Logları terminale yazsın.", "Kullanıcının oturumu yok.", "İkinci sekme yanlış.", "İki sekme olsun.",
            "The user session is wrong.", "Bu session yanlış.",
        ):
            s, rex, clock = self.dictating("login sayfasını aç.")
            self.assertIn("added to the message in 1.", s.on_user_said({"text": said, "can_call": True}), said)
            self.assertEqual(rex.prompts["b1"], "login sayfasını aç. " + said, said)
            # The dictation goes on, and the word sends it.
            clock.now += 5
            self.assertIn("added to the message in 1.", s.on_user_said({"text": "Butona basınca dil değişsin.", "can_call": True}), said)
            clock.now += 5
            self.assertEqual(s.on_user_said({"text": "Gönder.", "can_call": True}).call["arguments"]["session"], "1", said)
        # In one breath with the word.
        s, rex, clock = self.dictating("login sayfasını aç.")
        line = s.on_user_said({"text": "Sonucu terminale yaz. Gönder.", "can_call": True})
        self.assertEqual(line.call["name"], "send")
        self.assertEqual(rex.prompts["b1"], "login sayfasını aç. Sonucu terminale yaz.")
        # A sentence that asks to see or to read another tab is none.
        for said in ("Notes tab'ına geç.", "Notes tab'ında ne var?", "Review session'ı bitti mi?"):
            s, rex, clock = self.dictating()
            rex.status["b2"] = [{"state": "done"}]
            s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", said)

    def test_the_models_piece_that_is_like_an_older_one_is_added(self):
        # After a pause the sentence is left to the model. Its draft
        # call added nothing: the piece was "the same" as an older one.
        for first, late in (("testleri çalıştır.", "Testleri tekrar çalıştır."), ("add a login button.", "Add a logout button.")):
            s, rex, clock = self.dictating(first)
            s.on_user_said({"text": "Sonra commit et.", "can_call": True})
            clock.now += 70
            s.on_user_said({"text": late, "can_call": True})
            clock.now += 2
            s.draft({"session": "1", "text": late})
            self.assertEqual(rex.prompts["b1"], first + " Sonra commit et. " + late, late)
        # The message keeps the dots inside its words.
        self.assertEqual(
            rex_mcp.merged("login.py dosyasını aç. Hatayı düzelt.", "", "", "logout.py dosyasını aç."),
            "login.py dosyasını aç. Hatayı düzelt. logout.py dosyasını aç.",
        )

    def test_an_added_piece_with_a_place_begins_there(self):
        s, rex, clock = self.dictating()
        clock.now += 3
        self.assertIn("a message is begun in 3.", s.on_user_said({"text": "Bir de terminale şunu yaz: git status", "can_call": True}))
        self.assertEqual(rex.prompts["b3"], "git status")
        # An old line that was left in the shell does not take the piece,
        # with the session in front known or not.
        for front in ({"front_app": "Rex", "front_title": "Fix the login bug - work"}, {}):
            s, rex, clock = sessions()
            s.on_user_said({"text": "Ekrandaki komutu terminale yaz."})
            s.draft({"session": "3", "text": "rm -rf build"})
            clock.now += 600
            s.show({"session": "1"})
            clock.now += 5
            self.assertIn("a message is begun in 1.", s.on_user_said(dict({"text": "Şunu da yaz: testleri çalıştır.", "can_call": True}, **front)))
            self.assertEqual(rex.prompts, {"b1": "testleri çalıştır.", "b2": "", "b3": "rm -rf build"})
            self.assertIsNone(s.left_to_model)
        # With no place it is for the message that waits, also after a
        # long silence and with another session read in between: no new
        # message begins for it anywhere. (A review found one begun in
        # the session that was read, and "gönder" sending it there.)
        for said, silence in (
            ("Bir de şunu ekle: sonra commit et.", 357), ("Şunu da ekle: sonra commit et.", 357), ("Buna şunu da ekle: sonra commit et.", 82),
            ("Bir de ona şunu ekle: sonra commit et.", 82),
        ):
            s, rex, clock = self.dictating()
            rex.status["b2"] = [{"state": "done"}]
            clock.now += silence - 10
            s.on_user_said({"text": "Review session'ı bitti mi?", "can_call": True})
            s.read({"session": "2"})
            clock.now += 10
            self.assertEqual(str(s.on_user_said({"text": said, "can_call": True})), "", said)
            self.assertEqual((rex.prompts["b2"], rex.prompts["b1"]), ("", "testleri çalıştır."), said)
            clock.now += 3
            line = s.on_user_said({"text": "Gönder.", "can_call": True})
            self.assertFalse(getattr(line, "call", None) and line.call["arguments"].get("session") == "2", said)
            self.assertEqual(self.entered(rex), [], said)

    def test_an_old_draft_in_the_session_in_front_goes(self):
        front = {"can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"}
        s, rex, clock = self.dictating()
        rex.status["b2"] = [{"state": "done"}]
        clock.now += 70
        s.read({"session": "2"})
        clock.now += 290
        line = s.on_user_said({"text": "Gönder.", **front})
        self.assertEqual(line.call["arguments"]["session"], "1")

    def test_the_opening_words_take_no_more_than_their_own(self):
        for said, message in (
            ("Şunu yaz ve gönderme: testleri çalıştır.", "testleri çalıştır."), ("Şunu yaz... testleri çalıştır.", "testleri çalıştır."),
            ("Terminale şunu yaz: ./run.sh", "./run.sh"), ("Terminale şunu yaz: ../scripts/deploy.sh prod", "../scripts/deploy.sh prod"),
            ("Terminale şunu yaz: Rscript analiz.R", "Rscript analiz.R"), ("Terminale şunu yaz - ls -la", "ls -la"),
        ):
            s, rex, clock = sessions()
            s.read({"session": "1"})
            s.on_user_said({"text": said, "can_call": True})
            self.assertIn(message, (rex.prompts["b1"], rex.prompts["b3"]), said)
        # "Ve gönder" in them sends, as the word does at the end.
        self.assertEqual(rex_mcp.write_and_send("Şunu yaz ve gönder: testleri çalıştır."), "Şunu yaz: testleri çalıştır. Gönder.")
        self.assertEqual(rex_mcp.write_and_send("Şunu yaz ve gönderme: testleri çalıştır."), "Şunu yaz ve gönderme: testleri çalıştır.")
        self.assertEqual(rex_mcp.write_and_send("Şunu yaz ve gönder."), "Şunu yaz ve gönder.")
        s, rex, clock = sessions()
        s.read({"session": "1"})
        line = s.on_user_said({"text": "Şunu yaz ve gönder: testleri çalıştır.", "can_call": True})
        self.assertEqual((line.call["name"], line.call["arguments"]["session"]), ("send", "1"))
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır.")

    def test_a_request_about_the_draft_is_not_typed_into_it(self):
        for said in ("Sil ve baştan yaz.", "Sil gitsin.", "İptal olsun.", "İptal ediyorum.", "Delete all of it.", "Delete this.", "Sil ve yeniden yaz."):
            self.assertTrue(rex_mcp.about_the_draft(said), said)
            s, rex, clock = self.dictating()
            s.on_user_said({"text": said, "can_call": True})
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", said)
        for said in ("Delete this file.", "Delete that function.", "Undo this change.", "Sil ve yeniden oluştur index'i."):
            self.assertFalse(rex_mcp.about_the_draft(said), said)

    def test_the_models_wording_leaves_a_shell_line_as_it_is(self):
        s, rex, clock = sessions()
        s.on_user_said({"text": "Terminale şunu yaz: Git status.", "can_call": True})
        self.assertEqual(rex.prompts["b3"], "git status")
        clock.now += 2
        s.draft({"session": "3", "text": "Git status."})
        self.assertEqual(rex.prompts["b3"], "git status")
        # Its own first line for a shell is a command line too.
        s, rex, clock = sessions()
        s.on_user_said({"text": "Ekrandaki komutu terminale yaz."})
        s.draft({"session": "3", "text": "Npm test."})
        self.assertEqual(rex.prompts["b3"], "npm test")

    def test_a_message_that_is_no_object_ends_nothing(self):
        s, rex, clock = sessions()
        for message in ([{"jsonrpc": "2.0", "id": 1, "method": "ping"}], "ping", 7, None):
            self.assertEqual(rex_mcp.handle(s, message)["error"]["code"], -32600)
        self.assertIn("result", rex_mcp.handle(s, {"id": 1, "method": "initialize", "params": "x"}))


class TheRestOfTheThirdReview(unittest.TestCase):
    """More of what the third review found in the check of where a
    message goes, and in the answers."""

    def refused(self, first="Kupon tabına yaz: testleri tekrar çalıştır."):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": first, "can_call": True})
        clock.now += 3
        return s, rex, clock

    def test_a_piece_that_tells_claude_to_say_something_keeps_the_place(self):
        for said in ("Sonra sonucu bana söyle.", "Sorun çıkarsa dur.", "Bitince bana bildir.", "Sonra commit et."):
            self.assertFalse(rex_mcp.asks_anew(said), said)
            s, rex, clock = self.refused()
            s.on_user_said({"text": said, "can_call": True})
            clock.now += 2
            with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"', msg=said):
                s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        for said in (
            "Şunu yaz: testleri çalıştır.", "Claude'a söyle testleri çalıştırsın.", "Claude'a de ki testleri tekrar çalıştırsın.",
            "Claude'dan testleri çalıştırmasını iste.", "Söyle testleri çalıştırsın.", "Testleri çalıştır diye yaz.", "Ona söyle devam etsin.",
        ):
            self.assertTrue(rex_mcp.asks_anew(said), said)
        # A piece that speaks of a session or of Claude is no new request.
        names = lambda word: word in ("login", "review")
        for said in (
            "Login tabındaki butonu da düzelt.", "Login sayfasındaki oturum süresini de kontrol et.", "Claude'dan gelen cevabı da logla.",
        ):
            self.assertFalse(rex_mcp.asks_anew(said, names), said)
        self.assertTrue(rex_mcp.asks_anew("Login bug session'ında testleri çalıştırsın.", names))

    def test_a_place_said_in_an_aside_ends_when_another_session_is_seen_to(self):
        # "Notes tabına bak" is served by a read. Then session 1 is
        # shown for a later sentence, and a message is dictated for it.
        for aside, read in (("Notes tabına bak, bir sorun var mı söyle.", "3"), ("Review session'ına söyle devam etsin.", "2")):
            for request in ("Bir de şunu yaz: testleri tekrar çalıştır.", "Şunu da yaz: testleri tekrar çalıştır.", "Şunu yaz: testleri tekrar çalıştır."):
                s, rex, clock = sessions()
                rex.status["b2"] = [{"state": "done"}]
                s.show({"session": "1"})
                clock.now += 5
                s.on_user_said({"text": aside, "can_call": True})
                clock.now += 2
                s.read({"session": read})
                clock.now += 12
                s.show(s.on_user_said({"text": "Login bug session'ını göster.", "can_call": True}).call["arguments"])
                clock.now += 10
                self.assertIn("a message is begun in 1.", s.on_user_said({"text": request, "can_call": True}), (aside, request))
        # A read for the sentence itself ends nothing: the place holds.
        s, rex, clock = self.refused()
        s.read({"session": "1"})
        clock.now += 2
        with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"'):
            s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})

    def test_more_answers_to_which_session(self):
        for said, about in (
            ("Bu.", ("yes", None)), ("This one.", ("yes", None)), ("Tabii ki.", ("yes", None)), ("Öyle olsun.", ("yes", None)),
            ("Mevcut session.", ("this", None)), ("Ekrandaki session.", ("this", None)), ("Açık olan.", ("this", None)),
            ("Bu session.", ("this", None)),
        ):
            self.assertEqual(rex_mcp.about_where(said), about, said)
            # None of these words is in the message that goes.
            s, rex, clock = sessions()
            s.show({"session": "1"})
            clock.now += 5
            s.on_user_said({"text": "Kupon tabına şunu yaz: testleri tekrar çalıştır.", "can_call": True})
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError):
                s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
            clock.now += 6
            s.on_user_said({"text": said, "can_call": True})
            clock.now += 2
            s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
            self.assertEqual(words_of(rex.prompts["b1"]), ["testleri", "tekrar", "çalıştır"], said)
        # More of a message, as before.
        for said in ("O da olsun.", "Bu da olsun.", "Aynı.", "Tamam mı?", "Bir de terminali temizle."):
            self.assertIsNone(rex_mcp.about_where(said), said)

    def test_an_answer_after_a_long_question_keeps_what_was_said(self):
        s, rex, clock = sessions()
        s.show({"session": "1"})
        clock.now += 5
        s.on_user_said({"text": "Kupon tabına şunu yaz: testleri tekrar çalıştır.", "can_call": True})
        clock.now += 2
        with self.assertRaises(rex_mcp.RexError):
            s.draft({"session": "1", "text": "Testleri tekrar çalıştır."})
        for piece in ("Sonra sonucu özetle.", "Hata varsa dur."):
            clock.now += 25
            s.on_user_said({"text": piece, "can_call": True})
        clock.now += 25
        s.on_user_said({"text": "Notes olanı.", "can_call": True})
        clock.now += 2
        s.draft({"session": "3", "text": "Testleri tekrar çalıştır ve sonra production'a deploy et."})
        self.assertEqual(rex.prompts["b3"], "testleri tekrar çalıştır. Sonra sonucu özetle. Hata varsa dur.")

    def test_an_order_with_olan_is_no_answer(self):
        for said, order in (
            ("review olanını çalıştır, tamam", "çalıştır"), ("review olanına dokunma, olmaz", "dokunma"), ("review olanı yap, tamam", "yap"),
        ):
            self.assertEqual(rex_mcp.orders_the_one(said), order, said)
        for said in ("review olanına evet", "review olanı çalıştırsın", "tamam, review'ı çalıştır", "olan biteni çalıştır", "review olanı yapma", ""):
            self.assertEqual(rex_mcp.orders_the_one(said), "", said)
        answering = AnsweringOnTheWord()
        for said in ("review olanını çalıştır, tamam", "review olanına dokunma, olmaz"):
            s, rex, clock = answering.asking(told="list")
            answering.say(s, said, can_call=False)
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError, msg=said):
                s.answer({"session": "2", "said": said})
            self.assertEqual(rex.keys(), [], said)

    def test_leave_that_is_given_is_a_yes(self):
        for said in ("onay ver alsın", "onay veriyorum, dosyayı alsın", "onay veriyorum alsın", "tamam onay veriyorum, alabilir", "izin ver, alsın"):
            self.assertEqual(rex_mcp.said_freely(said), "evet", said)
        for said in ("izin alsın", "onay alsın", "önce izin istesin"):
            self.assertIsNone(rex_mcp.said_freely(said), said)


class TheWholeNameOfATab(unittest.TestCase):
    """A sentence that says the whole name of a tab names that tab, as a
    call of a tool with that name does (see whole_tab). In a real Rex
    with 58 named tabs, six were not found by their own whole name."""

    def named(self, **labels):
        rex, clock = TabsRex(), Clock()
        rex.labels = labels
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.refresh()
        return s, rex, clock

    def test_a_tabs_whole_name_names_it_where_its_word_fits_other_sessions(self):
        # "Login" is a word of two titles, and the name of one tab.
        s, rex, clock = self.named(w1="login")
        names = s._names_now()
        for said in ("Login tab'ına geç.", "Login tabını göster.", "Login sekmesine geç", "Go to the login tab.", "Login tab'ına geri dön."):
            self.assertEqual(rex_mcp.shows_named(said, names), "b1", said)
            # By the words alone, as before, it fits two.
            self.assertIsNone(rex_mcp.shows_named(said, {key: str(name) for key, name in names.items()}), said)
        for said in ("Login tab'ında ne var?", "Login tabı ne yapıyor?", "What is the login tab doing?"):
            self.assertEqual(rex_mcp.reads_named(said, names), "b1", said)
        # Not for something in the tab, and not turned round.
        for said in ("Login tab'ındaki testi göster.", "Login tab'ına geçme.", "Sonra sonucu login tabına yaz."):
            self.assertIsNone(rex_mcp.shows_named(said, names), said)
        # The app is named the call.
        s.sessions({})
        line = s.on_user_said({"text": "Login tab'ına geç.", "can_call": True})
        self.assertEqual((line.call["name"], line.call["arguments"]["session"]), ("show", "1"))

    def test_more_words_than_a_name_may_have_and_a_short_number(self):
        s, rex, clock = self.named(w1="shop-api billing export job")
        names = s._names_now()
        self.assertEqual(rex_mcp.shows_named("Shop api billing export job tab'ına geç.", names), "b1")
        self.assertEqual(rex_mcp.reads_named("Shop api billing export job tab'ında ne var?", names), "b1")
        s, rex, clock = self.named(w1="shop-2")
        names = s._names_now()
        self.assertEqual(rex_mcp.shows_named("Shop 2 tab'ına geç.", names), "b1")
        self.assertEqual(rex_mcp.reads_named("Shop 2 tab'ında ne var?", names), "b1")
        # A number alone is a place in the list, also where a tab is called so.
        for label in ("2", "son", "ikinci"):
            s, rex, clock = self.named(w1=label)
            for said in (f"{label} tab'ına geç.", "Tab 2'ye geç.", "İkinci tab'a geç.", "Son tab'a geç."):
                self.assertIsNone(rex_mcp.shows_named(said, s._names_now()), (label, said))

    def test_a_name_that_two_have_names_neither(self):
        # Two tabs with one name.
        s, rex, clock = self.named(w1="deploy", w2="deploy")
        self.assertIsNone(rex_mcp.shows_named("Deploy tab'ına geç.", s._names_now()))
        # A title that is this name too: a program writes its own title.
        s, rex, clock = self.named(w1="Login page review", w2="")
        self.assertEqual(s.panes[2]["title"], "Login page review")
        self.assertIsNone(rex_mcp.shows_named("Login page review tab'ına geç.", s._names_now()))
        self.assertIsNone(rex_mcp.reads_named("Login page review tab'ında ne var?", s._names_now()))
        # A part of a name finds its tab as before.
        s, rex, clock = self.named(w1="checkout-tests")
        self.assertEqual(rex_mcp.shows_named("Checkout tab'ına geç.", s._names_now()), "b1")
        self.assertEqual(rex_mcp.shows_named("Checkout tests tab'ına geç.", s._names_now()), "b1")
        # The name of another app names no session.
        s, rex, clock = self.named(w1="slack")
        self.assertIsNone(rex_mcp.shows_named("Slack tab'ına geç.", s._names_now(), ("slack",)))


class AMessageForATabByItsName(unittest.TestCase):
    """"Shop api tabına şunu yaz: ..." begins the message in the tab of
    that name, also where the name has a short word or shares its words
    with other names (see named_to_write). In a real Rex, 21 of 59 named
    tabs were not found by their own whole name for a message."""

    M = "testleri tekrar çalıştır."

    def world(self, **labels):
        rex, clock = TabsRex(), Clock()
        rex.labels = labels
        rex.status["b2"] = [{"state": "done"}]
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.sessions({})
        return s, rex, clock

    def written(self, rex):
        return {block: text for block, text in rex.prompts.items() if text}

    def test_the_message_is_begun_in_the_tab_that_is_named(self):
        for labels, name, block in (
            ({"w1": "db-v2"}, "Db v2", "b1"), ({"w1": "shop-api", "w2": "shop-web"}, "Shop api", "b1"),
            ({"w1": "shop-api", "w2": "shop-web"}, "Shop web", "b2"), ({"w1": "login"}, "Login", "b1"), ({"w1": "api"}, "Api", "b1"),
            ({"w1": "depo v2", "w2": "depo v3"}, "Depo v2", "b1"), ({"w1": "depo v2", "w2": "depo v3"}, "Depo v3", "b2"),
            # A short word beside a word that names one session.
            ({"w1": "billing-api"}, "Billing api", "b1"), ({"w1": "checkout-tests v2"}, "Checkout v2", "b1"),
            # As before.
            ({"w1": "checkout-tests"}, "Checkout tests", "b1"), ({"w1": "checkout-tests"}, "Checkout", "b1"),
        ):
            for form in ("{} tabına şunu yaz: " + self.M, "{} tab'ına şunu yaz: " + self.M, "{} session'ına şunu yaz: " + self.M, "Şunu yaz {} tabına: " + self.M):
                s, rex, clock = self.world(**labels)
                line = s.on_user_said({"text": form.format(name), "can_call": True})
                self.assertIn("a message is begun in", line, (labels, form.format(name)))
                self.assertEqual(self.written(rex), {block: self.M}, (labels, form.format(name)))
                # The model's own call for the sentence adds no word.
                clock.now += 2
                s.draft({"session": {"b1": "1", "b2": "2"}[block], "text": "Testleri tekrar çalıştır."})
                self.assertEqual({b: rex_mcp.words(text) for b, text in self.written(rex).items()}, {block: rex_mcp.words(self.M)}, (labels, form.format(name)))

    def test_a_name_that_is_not_sure_begins_nothing(self):
        for labels, said in (
            # Two tabs with the name, and a name that no tab has whole.
            ({"w1": "api", "w2": "api"}, "Api tabına şunu yaz: " + self.M), ({"w1": "api"}, "Billing api tabına şunu yaz: " + self.M),
            ({"w1": "shop-api", "w2": "shop-web"}, "Shop tabına şunu yaz: " + self.M),
            ({"w1": "shop-api", "w2": "shop-web"}, "Shop db tabına şunu yaz: " + self.M),
            # A title that is this name too: a program writes its own title.
            ({"w1": "Login page review", "w2": ""}, "Login page review tabına şunu yaz: " + self.M),
            # Without a word for a tab or a session a short word names nothing, as before.
            ({"w1": "db-v2"}, "Db v2'ye şunu yaz: " + self.M), ({"w1": "api"}, "Api'ye şunu yaz: " + self.M),
        ):
            s, rex, clock = self.world(**labels)
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual((str(line), self.written(rex)), ("", {}), (labels, said))

    def test_which_words_name_a_session_for_a_message(self):
        titles = {1: rex_mcp.Called("Fix the login bug shop-api shop api"), 2: rex_mcp.Called("Login page review shop-web shop web"), 3: "Notes tab"}
        titles[1].tab, titles[2].tab = ("shop", "api"), ("shop", "web")
        names = lambda word: len(word) >= 4 and word[:4] in ("logi", "page", "revi", "shop", "note")
        for before, where, key in (
            (["shop", "api"], ["shop", "api", "tabına"], 1), (["shop", "web"], ["shop", "web", "session'ına"], 2),
            (["review"], ["review", "session'ına"], 2), (["notes"], ["notes", "tabına"], 3), (["bug"], ["bug", "session'ına"], None),
            (["shop"], ["shop", "tabına"], None), (["login"], ["login", "session'ına"], None), (["shop", "api"], ["shop", "api"], None),
            (["page", "api"], ["page", "api", "tabına"], None), (["review", "web"], ["review", "web", "tabına"], 2),
        ):
            self.assertEqual(rex_mcp.named_to_write(before, where, titles, names), key, (before, where))


class MoreWaysToAskForATab(unittest.TestCase):
    """More everyday forms of a sentence that asks to see a tab by its
    name, or asks about it. Nine of 34 forms that ask to see one and 14
    of 32 that ask about one were not known, and the model was left to
    find the tab. A sentence said while a message is dictated goes by
    the lists as they were."""

    SHOWS = (
        "Tamam, checkout tabına geç.", "Checkout tabına geçebilir misin?", "Beni checkout tabına götür.", "Checkout tabını öne getir.",
        "Checkout tabını ekrana getir.", "Checkout tabına geçiş yap.", "Checkout tabına atla.", "Checkout tabını görelim.", "Checkout tabını açalım.",
        "Okay, go to the checkout tab.", "Bring up the checkout tab.", "Jump to the checkout tab.",
    )
    READS = (
        "Checkout tabındaki Claude ne dedi?", "Checkout tabında Claude ne cevap verdi?", "Checkout tabındaki son mesajı oku.",
        "Checkout tabında işler nasıl gidiyor?", "Checkout tabında bir sorun var mı?", "Checkout tabı bir şey soruyor mu?",
        "What's happening in the checkout tab?", "Checkout tabındaki işi bitirdi mi?", "Checkout tabı hâlâ çalışıyor mu?",
        "Checkout tabında Claude ne yaptı?", "Checkout tabı beni mi bekliyor?", "Checkout tabında bana bir şey soruyor mu?",
        "Checkout tabından haber var mı?", "Checkout tabına bakalım.", "Checkout tabının durumu ne?", "Is the checkout tab still running?",
    )
    NEITHER = (
        # A statement, and a sentence that says something to the session.
        "Checkout tabı çalışıyor.", "Checkout tabı beni bekliyor.", "Checkout tabında sorun yok.", "Checkout tabına haber ver.",
        "Checkout tabına söyle ne yapıyor.", "Checkout tabındaki Claude'a sor ne yapıyor.", "Tamam, checkout tabına şunu yaz: testleri çalıştır.",
        "Checkout tabındaki mesajı gönder.", "Checkout tabındaki mesajı sil.", "Checkout tabındaki işi bitir.", "Checkout tabını kapat.",
        "Checkout tabına atlama.", "Checkout tabını getir ve testleri çalıştır.", "Checkout tabı bekliyor mu diye sor.", "Tamam.", "Tamam, geç.",
    )

    def world(self):
        rex, clock = TabsRex(), Clock()
        s = rex_mcp.Sessions(rex, clock, pause=lambda _: None, lines="en")
        s.sessions({})
        return s, rex, clock

    def test_more_forms_name_the_tab(self):
        s, rex, clock = self.world()
        names = s._names_now()
        for said in self.SHOWS:
            self.assertEqual(rex_mcp.shows_named(said, names), "b1", said)
            self.assertIsNone(rex_mcp.reads_named(said, names), said)
        for said in self.READS:
            self.assertEqual(rex_mcp.reads_named(said, names), "b1", said)
            self.assertIsNone(rex_mcp.shows_named(said, names), said)
        for said in self.NEITHER:
            self.assertIsNone(rex_mcp.shows_named(said, names), said)
            self.assertIsNone(rex_mcp.reads_named(said, names), said)

    def test_the_app_is_named_the_show_call_and_no_key_is_pressed(self):
        # Session 2 asks for leave, and the user was told. "Tamam" in
        # this sentence answers nothing.
        for said in ("Tamam, checkout tabına geç.", "Beni checkout tabına götür.", "Checkout tabına geçebilir misin?"):
            s, rex, clock = self.world()
            rex.screens["b2"] = PERMISSION
            s.read({"session": "2"})
            clock.now += 5
            line = s.on_user_said({"text": said, "can_call": True})
            self.assertEqual((line.call["name"], line.call["arguments"]["session"]), ("show", "1"), said)
            self.assertEqual(rex.keys(), [], said)

    def test_the_list_ends_with_the_tab_that_is_asked_about(self):
        for said in ("Checkout tabındaki Claude ne dedi?", "Checkout tabında bir sorun var mı?", "Checkout tabına bakalım."):
            s, rex, clock = self.world()
            clock.now += 5
            s.on_user_said({"text": said, "can_call": True})
            self.assertIn("The user's sentence asks about 1.", s.sessions({}), said)

    def test_while_a_message_is_dictated_the_lists_are_as_they_were(self):
        s, rex, clock = self.world()
        names = s._names_now()
        for said in self.SHOWS:
            self.assertIsNone(rex_mcp.shows_named(said, names, wide=False), said)
        for said in self.READS:
            self.assertIsNone(rex_mcp.reads_named(said, names, wide=False), said)
        self.assertEqual(rex_mcp.shows_named("Checkout tabına geç.", names, wide=False), "b1")
        self.assertEqual(rex_mcp.reads_named("Checkout tabında ne var?", names, wide=False), "b1")
        # A message is dictated in the notes tab. The new forms are pieces of it.
        for said in ("Tamam, checkout tabına geç.", "Checkout tabında bir sorun var mı?"):
            s, rex, clock = self.world()
            s.read({"session": "3"})
            s.on_user_said({"text": "Şunu yaz: toplantı üçte", "can_call": True})
            clock.now += 5
            self.assertIn("added to the message in 3.", s.on_user_said({"text": said, "can_call": True}), said)
        # The forms that were known before still end it.
        s, rex, clock = self.world()
        s.read({"session": "3"})
        s.on_user_said({"text": "Şunu yaz: toplantı üçte", "can_call": True})
        clock.now += 5
        typed = rex.prompts["b3"]
        s.on_user_said({"text": "Checkout tabına geç.", "can_call": True})
        self.assertEqual(rex.prompts["b3"], typed)


def words_of(text):
    return rex_mcp.words(text)


class WhatAReviewOfTheTakeBackFound(unittest.TestCase):
    """What a review found in the change that took the eager dictation
    rules back: ways in which a key was pressed that the user did not ask
    for, and pieces that were lost."""

    FRONT = {"front_app": "Rex", "front_title": "Fix the login bug - work"}

    def new(self):
        s, rex, clock = sessions()
        rex.status["b2"] = [{"state": "done"}]
        return s, rex, clock

    def said(self, s, text, front=True):
        """As the app does: pass the sentence on, and make the call that
        the hook names. Gives the line and the call."""
        out = s.on_user_said(dict({"text": text, "can_call": True}, **(self.FRONT if front else {})))
        call = getattr(out, "call", None)
        if call:
            try:
                getattr(s, call["name"])(call["arguments"])
            except rex_mcp.RexError:
                pass
        return str(out), call

    def entered(self, rex):
        return [ran[ran.index("-b") + 1] for ran in rex.ran if ran[0] == "send-key" and "enter" in ran]

    def test_the_place_holds_when_the_model_looks_at_another_session(self):
        # (It was dropped when a session was shown or read after a later
        # piece, and after a minute. The draft went into the model's pick.)
        for look, gaps in (("show", (3, 1)), ("read", (3, 1)), (None, (40, 25)), (None, (3, 1))):
            s, rex, clock = self.new()
            s.show({"session": "1"})
            clock.now += 5
            self.said(s, "Kupon tabına şunu yaz: testleri tekrar çalıştır.", front=False)
            clock.now += gaps[0]
            self.said(s, "Sonra sonucu özetle.", front=False)
            clock.now += gaps[1]
            if look:
                getattr(s, look)({"session": "2"})
                clock.now += 1
            with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"', msg=(look, gaps)):
                s.draft({"session": "2", "text": "Testleri tekrar çalıştır. Sonra sonucu özetle."})
            clock.now += 4
            self.said(s, "Gönder.", front=False)
            self.assertEqual((rex.prompts["b2"], self.entered(rex)), ("", []), (look, gaps))

    def test_an_aside_about_a_tab_ends_when_another_session_is_asked_for(self):
        s, rex, clock = self.new()
        s.show({"session": "1"})
        clock.now += 5
        self.said(s, "Kupon tabına bak.", front=False)
        clock.now += 4
        self.said(s, "Review session'ını göster.", front=False)
        clock.now += 4
        self.assertEqual(s._place_said()[2], None)

    def test_write_and_send_keeps_the_place_and_every_sign(self):
        # The line is typed as it was said, in the session that was
        # named, and the word sends it there: in a shell too. (The user
        # reads the line of the send, and has the wait to say no.)
        for text, block, typed in (
            ("Şunu yaz ve gönder notes tabına: git status", "b3", "git status"),
            ("Terminale şunu yaz ve gönder: cd ..", "b3", "cd .."),
            ("Terminale şunu yaz ve gönder: git add .", "b3", "git add ."),
            ("Terminale şunu yaz ve gönder: cp config.json ..", "b3", "cp config.json .."),
            ("Şunu yaz ve gönder: testler geçti mi?", "b1", "testler geçti mi?"),
            ("Review session'ına şunu yaz ve gönder: devam et.", "b2", "devam et."),
        ):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            line, call = self.said(s, text)
            self.assertEqual([(b, t.replace("\x1b[200~", "").replace("\x1b[201~", "")) for b, t in rex.typed], [(block, typed)], text)
            self.assertEqual(self.entered(rex), [block], text)
            self.assertIn(typed.rstrip("."), call["arguments"]["reason"], text)

    def test_write_and_send_inside_a_piece_sends_nothing(self):
        for piece in ("Sonra kanala şunu yaz ve gönder: deploy tamamlandı.", "Forma şunu yaz ve gönder butonuna bas.", "Commit mesajına bunu yaz ve gönder: fix login."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: deploy scriptini çalıştır.")
            clock.now += 5
            line, call = self.said(s, piece)
            clock.now += 5
            self.said(s, "Hata olursa bana haber ver.")
            self.assertEqual((call, self.entered(rex)), (None, []), piece)
            self.assertEqual(rex.prompts["b1"], "deploy scriptini çalıştır. " + piece + " Hata olursa bana haber ver.", piece)

    def test_write_and_send_for_another_session_sends_while_one_is_dictated(self):
        # The sentence begins a message for another session and says to
        # send it. The message that was being dictated stays as it is.
        # (A read found the new message typed and not sent.)
        for text, block, typed in (
            ("Review session'ına şunu yaz ve gönder: devam et.", "b2", "devam et."),
            ("Terminale şunu yaz ve gönder: git status", "b3", "git status"),
            ("Şunu yaz ve gönder notes tabına: git status", "b3", "git status"),
        ):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: deploy scriptini çalıştır.")
            clock.now += 5
            before = len(rex.typed)
            self.said(s, text)
            self.assertEqual([(b, t.replace("\x1b[200~", "").replace("\x1b[201~", "")) for b, t in rex.typed[before:]], [(block, typed)], text)
            self.assertEqual((self.entered(rex), rex.prompts["b1"]), ([block], "deploy scriptini çalıştır."), text)

    def test_the_words_that_send_are_no_words_of_the_message(self):
        # The hook cannot begin the message: no session was worked with.
        s, rex, clock = self.new()
        self.said(s, "Şunu yaz ve gönder: testleri çalıştır ve sonucu bana özetle.", front=False)
        clock.now += 2
        s.sessions({})
        s.draft({"session": "1", "text": "Testleri çalıştırıp sonucu özetler misin"})
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır ve sonucu bana özetle.")
        # "Ve gönderme" asks to write it only.
        s, rex, clock = self.new()
        s.read({"session": "1"})
        line, call = self.said(s, "Şunu yaz ve gönderme: testleri çalıştır.")
        self.assertEqual((rex.prompts["b1"], call, self.entered(rex)), ("testleri çalıştır.", None, []))
        # Dots after the opening words are no part of the message.
        s, rex, clock = self.new()
        s.read({"session": "1"})
        self.said(s, "Şunu yaz... testleri çalıştır.")
        clock.now += 5
        self.said(s, "Bir de şunu ekle... sonra commit et.")
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. sonra commit et.")
        self.assertEqual(rex_mcp.write_and_send("Şunu yaz: ./run.sh"), "Şunu yaz: ./run.sh")
        self.assertEqual(rex_mcp.after_opener("Terminale şunu yaz: ../bin/run -la"), "../bin/run -la")

    def test_leave_that_is_to_be_got_presses_nothing(self):
        for text in (
            "Veritabanı için onay alsın.", "Veri için onay alsın.", "Verileri silsin, onay alsın.", "Veritabanına yazsın, onay alsın.",
            "Verify etsin, onay alsın.", "Versiyon için onay alsın.", "Onay alsın.",
        ):
            self.assertIsNone(rex_mcp.said_freely(text), text)
            s, rex, clock = sessions()
            rex.looks["b2"] = [PERMISSION] * 40
            s.sessions({})
            clock.now += 1
            self.said(s, text, front=False)
            clock.now += 2
            with self.assertRaises(rex_mcp.RexError, msg=text):
                s.answer({"session": "2", "said": text})
            self.assertEqual(rex.keys(), [], text)
        for text in ("Onay ver, alsın.", "İzin veriyorum, alabilir."):
            self.assertEqual(rex_mcp.said_freely(text), "evet", text)

    def test_a_word_for_a_session_alone_marks_no_draft_to_send(self):
        for piece, title in (
            ("Login'i terminalden gönder.", None), ("Login'i sessizce gönder.", None), ("Login session'ını gönder.", None),
            ("Send the login session.", None), ("Review'ı terminalden gönder.", None), ("Review'ı sessizce gönder.", None),
            ("Review tabına gönder.", None), ("Bunu review'a gönder.", None), ("Session cookie'yi gönder.", "Fix session cookie bug"),
        ):
            s, rex, clock = self.new()
            if title:
                rex.titles["b1"] = title
            s.read({"session": "1"})
            rex.prompts["b2"] = "eski yazdığım not"
            self.said(s, "Şunu yaz: testleri çalıştır.", front=not title)
            clock.now += 5
            self.said(s, "Hepsi geçerse PR aç.", front=not title)
            clock.now += 5
            line, call = self.said(s, piece, front=not title)
            self.assertEqual((call, self.entered(rex), rex.prompts["b2"]), (None, [], "eski yazdığım not"), piece)
        self.assertTrue(rex_mcp.marks_a_session("Review session'ındakini gönder."))
        self.assertTrue(rex_mcp.marks_a_session("Login olanı gönder."))
        self.assertFalse(rex_mcp.marks_a_session("Tabloyu sessizce terminalden gönder."))

    def test_olani_with_a_title_word_stays_a_piece(self):
        for piece in ("Review olanı kontrol et.", "Review olanına bak.", "Review olanı aç.", "Page olanı oku.", "Review olanı özetle."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: açık PR'ları listele.")
            clock.now += 5
            self.said(s, piece)
            clock.now += 5
            self.said(s, "Sonucu bana özetle.")
            self.assertEqual(rex.prompts["b1"], "açık PR'ları listele. " + piece + " Sonucu bana özetle.", piece)

    def test_olani_a_minute_after_the_last_piece_is_no_piece(self):
        # While a message is dictated "review olanı kontrol et" is a
        # piece of it. A minute after the last piece it is none: the
        # user asks for that session, and a "gönder" after it does not
        # send the message that waits. (A run of random flows against
        # the server before this change found it sent.)
        for send in ("Gönder.", "Bu kadar. Gönder."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: testleri çalıştır.")
            clock.now += 65
            self.said(s, "Review olanı kontrol et.")
            clock.now += 3
            line, call = self.said(s, send)
            self.assertEqual((call, self.entered(rex), rex.prompts["b1"]), (None, [], "testleri çalıştır."), send)
        s, rex, clock = self.new()
        s.read({"session": "1"})
        self.said(s, "Şunu yaz: testleri çalıştır.")
        clock.now += 5
        self.said(s, "Review olanı kontrol et.")
        self.assertEqual(rex.prompts["b1"], "testleri çalıştır. Review olanı kontrol et.")
        # "Open the terminal" is a piece while a message is dictated,
        # and what it was a minute after the last piece.
        s, rex, clock = self.new()
        s.read({"session": "1"})
        self.said(s, "Şunu yaz: testleri çalıştır.")
        clock.now += 65
        self.said(s, "Open the terminal.")
        self.assertIsNone(s.left_to_model)

    def test_a_piece_with_all_or_olsun_is_not_about_the_draft(self):
        for piece in (
            "Delete all the console logs.", "Replace all occurrences of foo with bar.", "Change all the var to const.",
            "Undo all the changes in config.", "Cancel all pending jobs.", "İptal olsun diye bir seçenek ekle.", "İptal ediyorum yazısını değiştir.",
        ):
            self.assertFalse(rex_mcp.about_the_draft(piece), piece)
        for whole in ("Delete all of it.", "Delete all.", "Delete this.", "İptal olsun."):
            self.assertTrue(rex_mcp.about_the_draft(whole), whole)

    def test_a_piece_about_the_open_terminal_is_kept(self):
        for piece in ("Open the terminal.", "Open terminal."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: install the dependencies.")
            clock.now += 5
            self.said(s, piece)
            self.assertEqual(rex.prompts["b1"], "install the dependencies. " + piece, piece)
        # What answers "which session?" is no piece, also where the model
        # asked by itself. (A review found these typed into the message.)
        for answer in ("Aktif session.", "Açık olan session'a.", "Mevcut session'a.", "Current session.", "The open tab."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: install the dependencies.")
            clock.now += 5
            self.said(s, answer)
            self.assertEqual(rex.prompts["b1"], "install the dependencies.", answer)

    def test_gonderme_sil_removes_the_message(self):
        for text in ("Gönderme, sil.", "Tamam gönderme, sil.", "Yollama, sil.", "Gönderme, mesajı sil."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: testleri çalıştır.")
            clock.now += 5
            self.said(s, text)
            self.assertEqual((rex.prompts["b1"], self.entered(rex)), ("", []), text)
        # "Onu" may be the last piece: nothing is typed and nothing is
        # removed here. The model reads the sentence.
        for text in ("Gönderme.", "Gönderme, onu sil.", "Onu gönderme, sil.", "Gönderme, bunu sil."):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Şunu yaz: testleri çalıştır.")
            clock.now += 5
            self.said(s, text)
            self.assertEqual((rex.prompts["b1"], self.entered(rex)), ("testleri çalıştır.", []), text)

    def test_the_users_shell_line_stays_where_the_model_has_the_same_words(self):
        # (A review found "rm -rf . build" written over "rm -rf build".)
        for line, models in (("rm -rf build", "rm -rf . build"), ("docker compose up", "Docker Compose up."), ("git status", '"git status"')):
            s, rex, clock = self.new()
            s.read({"session": "1"})
            self.said(s, "Terminale şunu yaz: " + line, front=False)
            clock.now += 4
            s.draft({"session": "3", "text": models})
            self.assertEqual(rex.prompts["b3"], line, models)

    def test_a_place_ends_when_the_user_turns_to_a_session(self):
        # The user asks to see a session or asks about one, and a tool
        # shows or reads it: the place said before is over.
        for turn, tool, number in (
            ("Review session'ını göster.", "show", "2"), ("İkinci session'ı göster.", "show", "2"), ("Review session'ı ne yapıyor?", "read", "2"),
            ("Hangi session'lar açık?", "sessions", None),
        ):
            for place in ("Kupon tabına şunu yaz: testleri tekrar çalıştır.", "Şunu yaz kupon tabına: testleri tekrar çalıştır.", "Kupon tabına bak."):
                s, rex, clock = self.new()
                s.show({"session": "1"})
                clock.now += 5
                self.said(s, place, front=False)
                clock.now += 3
                line, call = self.said(s, turn, front=False)
                if not call:
                    getattr(s, tool)({"session": number} if number else {})
                if tool == "sessions":
                    s.read({"session": "2"})
                clock.now += 3
                self.said(s, "Şunu yaz: devam et.", front=False)
                if not rex.prompts["b2"]:
                    s.draft({"session": "2", "text": "Devam et."})
                self.assertEqual(rex_mcp.words(rex.prompts["b2"]), ["devam", "et"], (turn, place))
        # A piece and a call of the model's end no place (see
        # test_the_place_holds_when_the_model_looks_at_another_session).
        self.assertFalse(rex_mcp.turns_to_a_session("Sonra sonucu özetle."))
        self.assertFalse(rex_mcp.turns_to_a_session("Review tabındaki testi göster."))
        self.assertFalse(rex_mcp.turns_to_a_session("Review session'ına geçme."))

    def test_a_place_said_before_a_send_holds_against_nothing_after_it(self):
        # An aside about a session that is there, said while a message
        # was dictated. Any send of that message ends it, and the app
        # need not say what is in front. (A read found it held again
        # after "bu kadar. Gönder." and after a send by the name.)
        for word in ("Gönder.", "Bu kadar. Gönder.", "Sonra push et. Gönder.", "Login bug olanı gönder."):
            for front in (True, False):
                s, rex, clock = self.new()
                s.show({"session": "1"})
                clock.now += 5
                self.said(s, "Şunu yaz: testleri çalıştır.", front)
                clock.now += 2
                self.said(s, "Review session'ına sor bakalım bitti mi?", front)
                clock.now += 2
                self.said(s, "Bir de şunu ekle: commit et.", front)
                clock.now += 2
                self.said(s, word, front)
                self.assertEqual(self.entered(rex), ["b1"], word)
                clock.now += 37
                self.said(s, "Şimdi ne yapıyor?", front)
                s.read({"session": "1"})
                clock.now += 27
                self.said(s, "Lint'i de düzeltsin.", front)
                s.draft({"session": "1", "text": "Lint'i de düzelt."})
                self.assertEqual(rex_mcp.words(rex.prompts["b1"]), ["lint'i", "de", "düzelt"], word)

    def test_a_send_alone_ends_no_place(self):
        # A request with no opening words. The user goes on with the
        # message in hand and sends it. (Three reads found the place
        # dropped by that send, the model's draft accepted in a session
        # of its own pick, and sent there: for a name that no session
        # has, for one that sounds like a name, and for a real one.)
        for place, name, picked in (
            ("Kupon tabına yaz: testleri tekrar çalıştır.", "kupon", "2"),
            ("Kupon tabına söyle testleri çalıştırsın.", "kupon", "2"),
            ("Kupon tabına mesaj at: testleri tekrar çalıştır.", "kupon", "2"),
            ("Paket tabına söyle testleri çalıştırsın.", "paket", "3"),
            ("Preview tabına söyle testleri çalıştırsın.", "preview", "3"),
            ("Review tabına söyle testleri çalıştırsın.", "review", "3"),
        ):
            for front in (True, False):
                s, rex, clock = self.new()
                s.show({"session": "1"})
                clock.now += 5
                self.said(s, "Şunu yaz: commit et.", front)
                clock.now += 3
                self.said(s, place, front)
                s.sessions({})
                clock.now += 3
                self.said(s, "Bir de şunu ekle: push et.", front)
                clock.now += 3
                self.said(s, "Gönder.", front)
                self.assertEqual(self.entered(rex), ["b1"], place)
                clock.now += 3
                with self.assertRaisesRegex(rex_mcp.RexError, f'where this message goes: "{name}"', msg=place):
                    s.draft({"session": picked, "text": "Testleri tekrar çalıştır."})
                clock.now += 3
                self.said(s, "Gönder.", front)
                self.assertEqual((self.entered(rex), rex.prompts["b" + picked]), (["b1"], ""), place)

    def test_the_answer_to_where_holds_after_a_send_by_name(self):
        # (A read found the user's answer skipped after a send, and an
        # older "evet" taken for a yes to any session.)
        for picked in ("2", "3"):
            s, rex, clock = self.new()
            s.show({"session": "1"})
            clock.now += 5
            self.said(s, "Şunu yaz: commit et.")
            clock.now += 70
            self.said(s, "Kupon tabına şunu yaz: testleri çalıştır.")
            with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"'):
                s.draft({"session": "2", "text": "Testleri çalıştır."})
            clock.now += 3
            self.said(s, "Evet.")
            clock.now += 3
            self.said(s, "Notes tabına yaz.")
            clock.now += 3
            self.said(s, "Login bug olanı gönder.")
            self.assertEqual(self.entered(rex), ["b1"])
            clock.now += 3
            if picked == "2":
                with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "notes"'):
                    s.draft({"session": "2", "text": "Testleri çalıştır."})
            else:
                s.draft({"session": "3", "text": "Testleri çalıştır."})
                self.assertEqual(rex_mcp.words(rex.prompts["b3"]), ["testleri", "çalıştır"])

    def test_a_message_passes_only_where_both_readings_of_the_place_let_it(self):
        # After the model asked where, the user names a place, says a
        # piece, and then names another place with no opening words. The
        # narrow rule for a new request reads the last sentence as a
        # piece, the rule before it as a new place. (A read found the
        # first place ended, the model's draft accepted in a session of
        # its own pick, and sent there.)
        for piece, tool in (
            ("Sonra Claude'a haber versin.", "read"), ("Claude'dan gelen cevabı da logla.", "read"),
            ("Login terminali tekrar göster.", "show"), ("Review session'ını göster.", "show"),
        ):
            for picked in ("1", "2", "3"):
                s, rex, clock = self.new()
                s.draft({"session": "1", "text": "Devam et."})
                clock.now += 3
                self.said(s, "Kupon tabına şunu yaz: testleri tekrar çalıştır.", False)
                clock.now += 3
                with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"'):
                    s.draft({"session": "2", "text": "Testleri tekrar çalıştır."})
                clock.now += 3
                self.said(s, "Notes tabına yaz: ls", False)
                clock.now += 3
                self.said(s, "Login bug olanı gönder.", False)
                self.assertEqual(self.entered(rex), ["b1"])
                clock.now += 3
                self.said(s, piece, False)
                clock.now += 3
                getattr(s, tool)({"session": "2"})
                clock.now += 3
                self.said(s, "Kupon tabına sor bakalım bitti mi?", False)
                clock.now += 3
                with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"', msg=(piece, picked)):
                    s.draft({"session": picked, "text": "Bitti mi?"})
                clock.now += 3
                self.said(s, "Gönder.", False)
                self.assertEqual(self.entered(rex), ["b1"], (piece, picked))

    def test_the_list_of_the_sessions_ends_no_place(self):
        # The model lists the sessions to look for the name that was
        # said. (A read found the place dropped by that call, after a
        # piece that has a word for a tab in it.)
        for piece in ("Kayıt bitince profil tabına geç.", "Hata olursa önceki sekmeye dön.", "Çıktıyı terminale göster."):
            s, rex, clock = self.new()
            s.show({"session": "1"})
            clock.now += 5
            self.said(s, "Kupon tabına şunu yaz: testleri tekrar çalıştır.")
            clock.now += 3
            self.said(s, piece)
            clock.now += 3
            s.sessions({})
            with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"', msg=piece):
                s.draft({"session": "2", "text": "Testleri tekrar çalıştır. " + piece})

    def test_a_send_by_name_ends_no_place(self):
        # (A read found the place dropped by any send in any session.)
        s, rex, clock = self.new()
        s.show({"session": "1"})
        clock.now += 5
        self.said(s, "Şunu yaz: testleri çalıştır.")
        clock.now += 70
        self.said(s, "Kupon tabına şunu yaz: testleri tekrar çalıştır.")
        clock.now += 3
        self.said(s, "Login bug olanı gönder.")
        self.assertEqual(self.entered(rex), ["b1"])
        clock.now += 3
        with self.assertRaisesRegex(rex_mcp.RexError, 'where this message goes: "kupon"'):
            s.draft({"session": "2", "text": "Testleri tekrar çalıştır."})
        clock.now += 3
        self.said(s, "Gönder.")
        self.assertEqual((self.entered(rex), rex.prompts["b2"]), (["b1"], ""))

    def test_more_that_the_read_before_the_merge_found(self):
        # A request to Claude is a new request, in any form.
        for said in ("Claude'a şöyle de: devam et.", "Claude'a devam et de.", "Claude'a testleri çalıştırsın.", "Claude'dan rica et testleri çalıştırsın."):
            self.assertTrue(rex_mcp.asks_anew(said), said)
        self.assertFalse(rex_mcp.asks_anew("Claude'dan gelen cevabı da logla."))
        # More forms that give leave.
        for said in ("Onay verebilirsin, alabilir.", "Onay verildi, alsın."):
            self.assertEqual(rex_mcp.said_freely(said), "evet", said)
        # A sentence that cancels may end in a small word.
        for said in ("İptal olsun artık.", "Sil gitsin ya.", "Sil gitsin şunu.", "İptal ediyorum bunu.", "Delete all this.", "Delete all that.", "Delete this."):
            self.assertTrue(rex_mcp.about_the_draft(said), said)
        # A piece with "gönderme" as a noun, and "delete this now", are pieces.
        for said in ("Gönderme butonunu sil.", "Yollama fonksiyonunu sil.", "Eski gönderme kodunu sil.", "Remove gönderme butonu.", "Delete this now."):
            self.assertFalse(rex_mcp.about_the_draft(said), said)
            self.assertFalse(rex_mcp.gives_up(said), said)
        # A piece is no sign that the user turned to a session.
        for said in (
            "Sonra login tabına geç.", "Terminali aç.", "Sekmeyi kapat ve yenisini aç.", "Show the session cookie.", "Open the settings tab.",
            "Oturum aç.", "Sonra oturumu aç.", "Yeni sekme aç.", "Get the session token.", "Go to the terms page.",
        ):
            self.assertFalse(rex_mcp.turns_to_a_session(said), said)
        # The word for the session stands right before the verb.
        for said in (
            "Tab'a basınca sonraki alana geç.", "Oturumu kapatınca login sayfasına dön.", "Sekmeye tıklayınca detaya geç.",
            "Aktif sekmeyi kalın göster.", "Tabi, önce hatayı göster.", "Session'ı temizleyip login'e dön.",
        ):
            self.assertFalse(rex_mcp.turns_to_a_session(said), said)
        for said in (
            "Review session'ını göster.", "İkinci session'a geç.", "Tamam, birinci tab'a dön.", "Terminale geç.",
            "Önceki session'a geri dön.", "Terminali tekrar göster.", "Tab'ı bana göster.", "Login tabına tekrar geç.",
            "Göster terminali.", "Geç review tabına.",
        ):
            self.assertTrue(rex_mcp.turns_to_a_session(said), said)
        # "Now" at the end of a sentence that deletes all of it.
        for said in ("Delete all of it now.", "Delete all this now.", "Delete all now.", "Cancel all now."):
            self.assertTrue(rex_mcp.about_the_draft(said), said)
        # A piece that speaks of Claude keeps the place.
        for said in ("Sonra Claude'a haber versin.", "Sonucu Claude'a bıraksın.", "Bitince Claude'a dönsün."):
            self.assertFalse(rex_mcp.asks_anew(said), said)
        # "Ve gönderme" inside the message stays.
        self.assertEqual(rex_mcp.after_opener("Şunu yaz ve gönderme butonunu kaldır."), "ve gönderme butonunu kaldır.")
        self.assertEqual(rex_mcp.after_opener("Şunu yaz ve gönderme: testleri çalıştır."), "testleri çalıştır.")
        # "Review olanı göster" asks to see it, while a message is dictated too.
        s, rex, clock = self.new()
        s.read({"session": "1"})
        self.said(s, "Şunu yaz: açık PR'ları listele.")
        clock.now += 5
        line, call = self.said(s, "Review olanı göster.")
        self.assertEqual((rex.prompts["b1"], call and call["name"]), ("açık PR'ları listele.", "show"))


# A dialog of the program's own, as Claude Code draws one today: its top
# is a rule of "▔" from the left edge, and its choices have no numbers.
# The words here are made up. The shape is the one of real screens: a
# title, two rows of text, four choices with the first one marked, and
# the row of keys.
DIALOG = "\n".join([
    "⏺ I ran the tests and three of them fail.",
    "",
    "▔" * 120,
    "  The window was open for a long time",
    "",
    "  Choose how this session goes on.",
    "  Nothing is lost while you choose.",
    "",
    "  ❯ Start once more",
    "    Go on as it is",
    "    Go on in the other folder",
    "    Stop here and keep what was written so far",
    "",
    "",
    "  Enter to confirm · Esc to cancel",
])
# A permission whose box is taller than the pane: the frame and the
# first rows of the command are out of sight.
CUT = "\n".join(PERMISSION.splitlines()[next(i for i, row in enumerate(PERMISSION.splitlines()) if row.startswith("─" * 8)) + 2:])


class ADialogUnderAnotherRule(unittest.TestCase):
    """Real sessions waited at a dialog of Claude Code's whose top is a
    rule of "▔". The server knew a frame only by "─", so the
    question was never given whole, the user never counted as told, and
    each answer was refused with "tell them, and call answer again". The
    same refusal came for every try."""

    def asking(self, screen, kind):
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [screen] * 200
        rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
        return s, rex, clock

    def says(self, s, clock, text):
        clock.now += 6
        s.on_user_said({"text": text, "can_call": True})
        clock.now += 1

    def test_the_dialog_is_read_from_its_rule_down(self):
        region = rex_mcp.dialog_region(DIALOG)
        self.assertEqual(region[0], "The window was open for a long time")
        self.assertEqual(region[-1], "Enter to confirm · Esc to cancel")
        self.assertIn("Go on as it is", region)
        # A rule of that kind in what a session wrote is not at the left
        # edge, and a short one is no frame.
        self.assertIsNone(rex_mcp.dialog_region("  " + "▔" * 60 + "\n  Which one?\n\n  ❯ This\n    That\n"))
        self.assertIsNone(rex_mcp.dialog_region("▔" * 7 + "\n  Which one?\n\n  ❯ This\n    That\n"))
        # The older reading knows the plain rule only, and it is the
        # one that the older record is kept by.
        self.assertEqual(rex_mcp.question_region(DIALOG), [])
        self.assertIsNone(rex_mcp.dialog_region(PERMISSION))

    def test_the_list_gives_the_dialog_whole_and_the_user_counts_as_told(self):
        s, rex, clock = self.asking(DIALOG, "question")
        listed = s.sessions({})
        self.assertIn("The window was open for a long time", listed)
        self.assertIn("Stop here and keep what was written so far", listed)
        self.assertNotIn("cannot be given here whole", listed)
        # Told of it as a dialog, in the dialog's own record. The older
        # record knows no question here, as it knew none.
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))

    def test_no_word_picks_in_a_dialog_of_any_kind(self):
        # A list without numbers is read from the mark down, row by
        # row. With the mark on the second row "ikincisi" confirmed the
        # third choice. With a choice that goes on in a second row,
        # which began with "no", "hayır" confirmed that row. So under
        # this rule nothing is pressed for an answer, whatever Rex calls
        # the box, and the refusal gives the list with no places of this
        # server's own.
        lower = DIALOG.replace("  ❯ Start once more", "    Start once more").replace("    Go on as it is", "  ❯ Go on as it is")
        wrapped = DIALOG.replace("    Go on as it is", "    Go on as it is, with\n    no changes kept")
        numbered = DIALOG.replace("  ❯ Start once more", "  ❯ 1. Start once more").replace("    Go on as it is", "    2. Go on as it is")
        numbered = numbered.replace("    Go on in the other folder\n", "").replace("    Stop here and keep what was written so far\n", "")
        for screen in (DIALOG, lower, wrapped, numbered):
            for kind in ("question", "permission"):
                for said in ("ikincisi", "birincisi", "hayır", "evet", "Go on as it is"):
                    s, rex, clock = self.asking(screen, kind)
                    s.sessions({})
                    self.says(s, clock, said)
                    with self.assertRaises(rex_mcp.RexError) as refused:
                        s.answer({"session": "2"})
                    text = str(refused.exception)
                    self.assertIn("is not answered by voice", text, (kind, said))
                    self.assertIn("a dialog of the program's own", text, (kind, said))
                    self.assertEqual("1. Start once more; 2. Go on as it is" in text, screen is numbered, (kind, said))
                    self.assertNotIn("call answer once more", text, (kind, said))
                    self.assertEqual(rex.keys(), [], (kind, said))
        # The dry look of the app names no choice there either.
        s, rex, clock = self.asking(DIALOG, "question")
        s.sessions({})
        self.says(s, clock, "ikincisi")
        self.assertIsNone(s.answer({"session": "2"}, dry=True))
        # And the list of sessions gives no count of its choices.
        s, rex, clock = self.asking(lower, "question")
        self.assertNotIn("A note from Rex: it has", s.sessions({}))

    def test_a_row_of_that_rule_inside_a_box_presses_nothing(self):
        # A row of "▔" from the left edge inside a permission's box was
        # taken for its top. The user was then told the part under that
        # row, without the command, and a yes pressed. The part under it
        # is told as a dialog now, and no word picks there.
        cut = PERMISSION.replace(" Do you want to proceed?", "▔" * 12 + "\n Do you want to proceed?")
        self.assertEqual((rex_mcp.in_a_dialog(PERMISSION), rex_mcp.in_a_dialog(cut)), (False, True))
        s, rex, clock = self.asking(cut, "permission")
        s.sessions({})
        self.says(s, clock, "evet")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2"})
        self.assertIn("is not answered by voice", str(refused.exception))
        self.assertEqual(rex.keys(), [])

    def test_a_dialog_with_no_yes_and_no_no_is_not_answered_by_voice_and_the_refusal_ends(self):
        # Rex calls it a permission. By voice a permission takes a plain
        # yes or a no, and this dialog has neither: no word can press
        # there. The refusal says so, and asks for no second call.
        for said in ("evet", "hayır", "ikincisi", "Go on as it is"):
            s, rex, clock = self.asking(DIALOG, "permission")
            s.sessions({})
            self.says(s, clock, said)
            with self.assertRaises(rex_mcp.RexError) as refused:
                s.answer({"session": "2"})
            text = str(refused.exception)
            self.assertIn("is not answered by voice", text, said)
            self.assertNotIn("1. Start once more", text, said)
            self.assertNotIn("call answer once more", text, said)
            self.assertNotIn("call answer again", text, said)
            self.assertNotIn("They can say yes or no", text, said)
            self.assertEqual(rex.keys(), [], said)

    def news(self, screen, kind):
        s, rex, clock = self.asking(screen, kind)
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        return str(s.on_tick({}))

    def test_the_news_of_such_a_dialog_offers_no_yes(self):
        # The news said "they can say evet or hayır" for every permission.
        # Here neither word can press, so the user was told a way that
        # does not work.
        for kind in ("permission", "question"):
            news = self.news(DIALOG, kind)
            self.assertIn("is not answered by voice", news, kind)
            self.assertIn("\nGo on as it is\n", news, kind)
            self.assertNotIn("1. Start once more", news, kind)
            self.assertNotIn("evet or hayır", news, kind)
            self.assertNotIn("the name or the number of a choice", news, kind)
            self.assertNotIn("call answer", news, kind)
        # A permission with a plain yes, and a question of Claude's own,
        # are told as before.
        self.assertIn("they can say evet or hayır", self.news(PERMISSION, "permission"))
        self.assertIn("They answer with the name or the number of a choice", self.news(QUESTION, "question"))

    def test_a_word_that_is_no_answer_gets_a_line_that_offers_no_yes(self):
        # 'I heard "…". 2. … still waits for an answer: say "evet" or
        # "hayır"' is the line for one word that is no answer. Where no
        # yes and no no can press, under "─", the line names none. (A
        # first form gave no line there. The note of the unclear word
        # was then not made either: see
        # TheRefusalLeavesTheServerAsTheOlderOneDid.)
        for lines, ending in (("en", "pick a choice in Rex"), ("tr", "seçimi Rex'te yap")):
            s, rex, clock = sessions(lines=lines)
            rex.looks["b2"] = [NO_YES_NO_NO] * 200
            rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            s.sessions({})
            clock.now += 6
            line = str(s.on_user_said({"text": "Boşver.", "can_call": True}))
            self.assertTrue(line.endswith(ending), line)
            self.assertNotIn("evet", line)
        # A dialog under "▔" gets no line, whatever Rex calls it: no
        # word was for it, as for the older server, which did not know
        # it. (See ADialogBesideAnotherQuestion.)
        for kind in ("permission", "question"):
            s, rex, clock = self.asking(DIALOG, kind)
            s.sessions({})
            clock.now += 6
            self.assertEqual(str(s.on_user_said({"text": "Boşver.", "can_call": True})), "", kind)
        # Under a question of Claude's own the line names the choices,
        # as before.
        s, rex, clock = self.asking(QUESTION, "question")
        s.sessions({})
        clock.now += 6
        line = str(s.on_user_said({"text": "Boşver.", "can_call": True}))
        self.assertIn("still waits for an answer", line)
        self.assertIn("2. ", line)
        self.assertNotIn("pick a choice in Rex", line)
        # And under a plain permission it offers yes or no, as before.
        s, rex, clock = self.asking(PERMISSION, "permission")
        s.sessions({})
        clock.now += 6
        self.assertIn('say "evet" or "hayır"', str(s.on_user_said({"text": "Boşver.", "can_call": True})))

    def test_the_choices_that_a_voice_can_pick(self):
        yes_no = ["Yes", "Yes, and always allow access to x", "No"]
        self.assertEqual(rex_mcp.voiced(yes_no, True), [0, 2])
        self.assertEqual(rex_mcp.voiced(rex_mcp.choices(DIALOG)[0], True), [])
        self.assertEqual(rex_mcp.voiced(rex_mcp.choices(DIALOG)[0], False), [0, 1, 2, 3])
        # A plan's yes that keeps asking is picked, and nothing that lasts.
        plan = rex_mcp.choices(PLAN)[0]
        self.assertEqual(rex_mcp.voiced(plan, True, rex_mcp.plan_yes(plan)), [rex_mcp.plan_yes(plan)])
        self.assertEqual(rex_mcp.voiced(["Always allow edits", "Ask each time"], False), [1])

    def test_the_one_way_by_voice_is_named_where_the_screen_says_that_escape_cancels(self):
        # The user does not touch the keyboard. "ESC'ye bas" is a
        # sentence that this server presses Escape for, and the dialog's
        # own row of keys says that Escape cancels it.
        s, rex, clock = self.asking(DIALOG, "permission")
        s.sessions({})
        self.says(s, clock, "evet")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2"})
        self.assertIn("ESC'ye bas", str(refused.exception))
        self.assertIn("ESC'ye bas", self.news(DIALOG, "permission"))
        # Escape goes to the session in front, and the news of a dialog
        # comes for a session that may not be in front: both steps are
        # named.
        for text in (str(refused.exception), self.news(DIALOG, "permission")):
            self.assertIn("they first have that session shown, and then say", text)
        # Not where the screen does not say so.
        bare = DIALOG.replace("  Enter to confirm · Esc to cancel", "  Enter to confirm")
        s, rex, clock = self.asking(bare, "permission")
        s.sessions({})
        self.says(s, clock, "evet")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2"})
        self.assertIn("is not answered by voice", str(refused.exception))
        self.assertNotIn("ESC'ye bas", str(refused.exception))
        self.assertNotIn("ESC'ye bas", self.news(bare, "permission"))

    def test_a_plain_permission_is_answered_as_before(self):
        s, rex, clock = self.asking(PERMISSION, "permission")
        s.sessions({})
        self.says(s, clock, "evet")
        s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [("1",)])
        # A plan has no plain yes either, and is answered as before.
        s, rex, clock = self.asking(PLAN, "permission")
        rex.status["b2"] = PLAN_ASKS
        s.sessions({})
        s.read({"session": "2"})
        self.says(s, clock, "evet")
        s.answer({"session": "2"})
        self.assertEqual(len(rex.keys()), 1)


class ADialogBesideAnotherQuestion(unittest.TestCase):
    """A dialog of the program's own is told to the user, and no word
    picks in it. So a dialog alone is never the one question that a word
    of the user's is for. A read found that a dialog in one session
    counted as a second known question. The line and the refusal for
    another session's question then did not come: the model's show went
    through, and the user's next "evet" was typed into a third session
    and sent.

    (Under the box of an older question the older server knew the dialog
    as a question, and there it counts as it counted: see
    AWordAtADialogIsKeptAsItWas.)"""

    def world(self, dialog=True):
        # Session 1 asks a question of Claude's own, session 2 waits at
        # a dialog, session 3 is Claude Code at rest with a question in
        # its text.
        s, rex, clock = sessions(lines="en")
        rex.looks["b1"] = [QUESTION] * 400
        rex.status["b1"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
        rex.status["b2"] = [{"state": "done"}]
        if dialog:
            rex.looks["b2"] = [DIALOG] * 400
            rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        rex.programs["b3"], rex.pastes["b3"], rex.signs["b3"] = "claude", True, "❯ "
        rex.screens["b3"] = "● The notes are sorted.\n  Should I commit them?\n\n"
        rex.status["b3"] = [{"state": "done"}]
        return s, rex, clock

    def test_a_word_that_is_no_answer_gets_the_line_for_the_question_that_takes_one(self):
        for dialog in (True, False):
            s, rex, clock = self.world(dialog)
            s.sessions({})
            self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b1"], ["b2"] if dialog else []))
            clock.now += 5
            line = str(s.on_user_said({"text": "epic", "can_call": True}))
            self.assertIn('I heard "epic". 1. "Fix the login bug" still waits for an answer', line, dialog)
            clock.now += 1
            # The model takes the word for a session. Its show is
            # refused, as without the dialog.
            with self.assertRaisesRegex(rex_mcp.RexError, "one word from the user that is no request", msg=dialog):
                s.show({"session": "3"})
            clock.now += 4
            s.on_user_said({"text": "evet", "can_call": True})
            clock.now += 6
            s.on_user_said({"text": "Gönder.", "can_call": True})
            self.assertEqual(rex.typed, [], dialog)
            self.assertEqual(rex.keys(), [], dialog)

    def test_a_number_is_the_answer_to_the_question_that_takes_one(self):
        for dialog in (True, False):
            s, rex, clock = self.world(dialog)
            s.sessions({})
            clock.now += 5
            s.on_user_said({"text": "bir numara", "can_call": True})
            clock.now += 1
            with self.assertRaisesRegex(rex_mcp.RexError, 'answer what 1\\. "Fix the login bug" asks', msg=dialog):
                s.show({"session": "3"})

    def test_a_number_after_a_dialog_alone_is_not_its_answer(self):
        # Rex may report such a dialog as a question. A read found the
        # show refused with "call answer for that session", and that
        # answer refused with "do not call answer for it again".
        for kind in ("question", "permission"):
            s, rex, clock = sessions(lines="en")
            rex.looks["b2"] = [DIALOG] * 400
            rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
            s.sessions({})
            self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))
            clock.now += 5
            s.on_user_said({"text": "bir numara", "can_call": True})
            clock.now += 1
            self.assertIn("showing 1.", s.show({"session": "1"}), kind)

    def test_a_word_after_a_dialog_alone_gets_no_line_and_the_show_goes(self):
        # A fourth read found the line 'I heard "Notlar" … pick a
        # choice in Rex' for a dialog that was alone. The word was the
        # name of a tab, and the model's show for it was refused with
        # "wait for them to say it again". No spoken answer can come
        # for a dialog, and the older server showed the session.
        for kind in ("permission", "question"):
            s, rex, clock = sessions(lines="en")
            rex.looks["b2"] = [DIALOG] * 400
            rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
            s.sessions({})
            clock.now += 6
            self.assertEqual(str(s.on_user_said({"text": "Notlar", "can_call": True})), "", kind)
            self.assertIsNone(s.unclear, kind)
            clock.now += 1
            self.assertIn("showing 1.", s.show({"session": "1"}), kind)

    def test_a_question_under_the_plain_rule_is_in_the_older_record_alone(self):
        s, rex, clock = self.world(False)
        s.sessions({})
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b1"], []))

    def test_the_news_of_a_plan_under_a_dialogs_rule_offers_no_yes(self):
        # A read found "they can say evet or hayır: evet goes on with
        # the plan" for such a box, and the answer then refused.
        plan = "\n".join("▔" * len(row) if row.startswith("─" * 8) else row for row in PLAN.splitlines())
        self.assertTrue(rex_mcp.in_a_dialog(plan))
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [plan] * 400
        rex.status["b2"] = [dict(record) for record in PLAN_ASKS]
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        news = str(s.on_tick({}))
        self.assertIn("is not answered by voice", news)
        self.assertNotIn("evet or hayır", news)
        self.assertNotIn("evet goes on with the plan", news)
        # Under its own rule the news of a plan is as it was.
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [PLAN] * 400
        rex.status["b2"] = [dict(record) for record in PLAN_ASKS]
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        self.assertIn("evet goes on with the plan", str(s.on_tick({})))

    def test_the_refusal_in_a_dialog_gives_the_screen_for_every_word(self):
        # It asks the model to say what the choices are. For a word that
        # picks ("ikincisi") it gave neither the choices nor the screen.
        for said in ("ikincisi", "evet", "Go on as it is"):
            s, rex, clock = sessions(lines="en")
            rex.looks["b2"] = [DIALOG] * 400
            rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
            s.sessions({})
            clock.now += 6
            s.on_user_said({"text": said, "can_call": True})
            clock.now += 1
            with self.assertRaises(rex_mcp.RexError) as refused:
                s.answer({"session": "2"})
            text = str(refused.exception)
            self.assertIn("is not answered by voice", text, said)
            self.assertIn("Go on in the other folder", text, said)
            self.assertIn("Stop here and keep what was written so far", text, said)
            self.assertEqual(rex.keys(), [], said)

    def test_the_hint_for_escape_says_only_what_holds(self):
        # A spoken Escape goes to the session in front. Where the app
        # does not say what is in front, it goes to the only session of
        # Claude Code's that waits: "and to no other" was not true.
        hint = rex_mcp.closes_by_voice(DIALOG)
        self.assertIn("A spoken Escape goes to the session that is in front in Rex.", hint)
        self.assertNotIn("to no other", hint)
        self.assertIn("they first have that session shown, and then say", hint)


# A box that Rex reports as a permission, with three choices of which
# none is a yes or a no. The words are made up.
NO_YES_NO_NO = "\n".join([
    "⏺ Bash(make deploy)",
    "",
    "─" * 64,
    " Deploy target",
    " Where should this go?",
    " ❯ 1. Staging",
    "   2. Production",
    "   3. Skip",
    "",
    " enter to confirm · esc to cancel",
])


class ADialogIsAQuestionOfItsOwn(unittest.TestCase):
    """What a fourth read found. The rule over a box is a part of what
    the question is, and a box that is no dialog is read as the older
    server read it, to the letter. And no text for the model asks for a
    spoken answer to a dialog."""

    @staticmethod
    def under(screen, rule):
        return "\n".join(rule * len(row) if row.startswith("─" * 8) and set(row) == {"─"} else row for row in screen.splitlines())

    def world(self, screen, kind):
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [screen] * 400
        rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
        rex.programs["b3"], rex.pastes["b3"], rex.signs["b3"] = "claude", True, "❯ "
        rex.screens["b3"] = "● The notes are sorted.\n  Should I commit them?\n\n"
        rex.status["b3"] = [{"state": "done"}]
        return s, rex, clock

    def test_the_rows_of_a_dialog_under_a_plain_rule_are_a_question_not_told(self):
        # The box is told as a dialog. The same rows then stand under
        # "─". The read found the user counted as told of that box, and
        # an "evet" pressed 1.
        s, rex, clock = self.world(self.under(PERMISSION, "▔"), "permission")
        s.sessions({})
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))
        rex.looks["b2"] = [PERMISSION] * 400
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, "they had not been told"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_told_again_under_a_plain_rule_it_is_a_question_that_takes_a_word(self):
        # The read's second flow: the record kept "takes no word" from
        # the dialog. So the number was no answer to it, the model's
        # show of another session went through, and "evet" was typed
        # there and sent.
        s, rex, clock = self.world(self.under(QUESTION, "▔"), "question")
        s.sessions({})
        rex.looks["b2"] = [QUESTION] * 400
        clock.now += 3
        s.sessions({})
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], []))
        clock.now += 5
        s.on_user_said({"text": "bir numara", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, 'answer what 2\\. "Login page review" asks'):
            s.show({"session": "3"})
        clock.now += 4
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 6
        s.on_user_said({"text": "Gönder.", "can_call": True})
        self.assertEqual((rex.keys(), rex.typed), ([], []))

    def test_the_rows_of_a_question_under_the_rule_of_a_dialog_are_a_dialog_not_told(self):
        s, rex, clock = self.world(QUESTION, "question")
        s.sessions({})
        screen = self.under(QUESTION, "▔")
        rex.looks["b2"] = [screen] * 400
        self.assertIsNone(s._knew_since(s.panes[2], screen))
        clock.now += 5
        s.on_user_said({"text": "iki numara", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_a_question_under_a_plain_rule_has_the_value_it_always_had(self):
        s, rex, clock = self.world(QUESTION, "question")
        s.refresh()
        pane = s.panes[2]
        self.assertEqual(s._question(pane, QUESTION), (pane["asked_at"], pane["state"], tuple(rex_mcp.question_region(QUESTION))))
        # Under the other rule the older reading finds no question. The
        # dialog's own value holds the same rows, and is never held
        # against the older record.
        dialog = self.under(QUESTION, "▔")
        self.assertIsNone(s._question(pane, dialog))
        self.assertEqual(s._dialog_asked(pane, dialog), (pane["asked_at"], pane["state"], tuple(rex_mcp.question_region(QUESTION))))
        self.assertIsNone(s._dialog_asked(pane, QUESTION))

    def test_a_box_that_is_no_dialog_is_read_as_it_always_was(self):
        rows = PERMISSION.splitlines()
        at = rows.index(" Do you want to proceed?")
        top = next(i for i, row in enumerate(rows) if row.startswith("─" * 8))
        # A row of "▔" that is no frame: not at the left edge. The read
        # found it left out of the box, which made the question shorter
        # than the older server's.
        inside = "\n".join(rows[:at] + [" " + "▔" * 62] + rows[at:])
        lines = rex_mcp.question_region(inside)
        self.assertFalse(rex_mcp.in_a_dialog(inside))
        self.assertIn("▔" * 62, lines)
        self.assertEqual(len(lines), len(rex_mcp.question_region(PERMISSION)) + 1)
        # A short one.
        short = "\n".join(rows[:at] + ["▔" * 7] + rows[at:])
        self.assertFalse(rex_mcp.in_a_dialog(short))
        self.assertIn("▔" * 7, rex_mcp.question_region(short))
        # A frame of "▔" at the very bottom of a box under "─" is a
        # line of it, as it was.
        bottom = PERMISSION.rstrip() + "\n" + "▔" * 64
        self.assertEqual((rex_mcp.in_a_dialog(bottom), rex_mcp.question_region(bottom)[-1]), (False, "▔" * 64))
        # And under a row of "▔" that is a frame, inside a box of "─",
        # the older reading still gives the whole box: the older record
        # is of that box.
        cut = "\n".join(rows[:at] + ["▔" * 64] + rows[at:])
        self.assertTrue(rex_mcp.in_a_dialog(cut))
        self.assertEqual(len(rex_mcp.question_region(cut)), len(rex_mcp.question_region(PERMISSION)) + 1)
        self.assertEqual(rex_mcp.dialog_region(cut), rex_mcp.question_region(PERMISSION)[-len(rex_mcp.dialog_region(cut)):])
        # A dialog keeps its lines with a frame of either rule at its
        # very bottom.
        whole = rex_mcp.dialog_region(DIALOG)
        for last in ("▔" * 120, "─" * 120, "─" * 120 + "\n\n" + "▔" * 120):
            self.assertEqual(rex_mcp.dialog_region(DIALOG + "\n" + last), whole, last[:1])
        # No frame at all.
        self.assertEqual((rex_mcp.dialog_region("⏺ Done.\n\n❯ "), rex_mcp.question_region("⏺ Done.\n\n❯ ")), (None, []))
        self.assertEqual(rows[top], "─" * len(rows[top]))

    def test_the_list_gives_a_long_box_with_such_a_row_as_little_as_it_did(self):
        # The read's flow: with the row left out, the box was under the
        # length that the list gives whole. The user counted as told,
        # and "evet" pressed where the older server refused.
        rows = PERMISSION.splitlines()
        at = rows.index(" Do you want to proceed?")
        screen = "\n".join(rows[:at] + [" " + "x" * 60] * 2 + [" " + "▔" * 62] + rows[at:])
        self.assertGreater(len("\n".join(rex_mcp.question_region(screen))), rex_mcp.LISTED_QUESTION)
        s, rex, clock = self.world(screen, "permission")
        self.assertIn("cannot be given here whole", s.sessions({}))
        self.assertEqual(s.told_asks, {})
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, "they had not been told"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def test_no_refusal_asks_for_a_spoken_answer_to_a_dialog(self):
        spoken = ("ask whether their answer is for it", "If they answer after that", "say yes or no", "evet or hayır")

        def refusal(s, session):
            with self.assertRaises(rex_mcp.RexError) as refused:
                s.answer({"session": session})
            return " ".join(str(refused.exception).split())

        # An answer that names another session, while the dialog asks.
        s, rex, clock = self.world(DIALOG, "question")
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "login bug session'ına ikincisi", "can_call": True})
        clock.now += 1
        text = refusal(s, "2")
        self.assertIn("is not for this session", text)
        self.assertIn("which no word answers: they pick a choice in Rex", text)
        # A permission that lasts, asked for at a dialog.
        s, rex, clock = self.world(DIALOG, "permission")
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "her zaman izin ver", "can_call": True})
        clock.now += 1
        text2 = refusal(s, "2")
        self.assertIn("a permission that lasts", text2)
        self.assertIn("which no word answers: they pick a choice in Rex", text2)
        # An answer for a session that asks nothing, while the dialog
        # asks.
        s, rex, clock = self.world(DIALOG, "permission")
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "login bug session'ına evet", "can_call": True})
        clock.now += 1
        text3 = refusal(s, "1")
        self.assertIn("is not asking anything now", text3)
        self.assertIn("in a dialog of the program's own that is not answered by voice", text3)
        self.assertIn("do not call answer for a dialog", text3)
        for text in (text, text2, text3):
            for words_of_it in spoken:
                self.assertNotIn(words_of_it, text)
        self.assertEqual(rex.keys(), [])

    def test_beside_a_question_under_a_plain_rule_the_refusal_still_asks_for_that_one(self):
        # Session 1 asks a permission, session 2 waits at a dialog, and
        # the answer is called for session 3, which asks nothing.
        s, rex, clock = self.world(DIALOG, "permission")
        rex.looks["b1"] = [PERMISSION] * 400
        rex.status["b1"] = [{"state": "blocked", "kind": "permission", "updated_at": ASKED}]
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "app session'ına evet", "can_call": True})
        clock.now += 1
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "3"})
        text = " ".join(str(refused.exception).split())
        self.assertIn("ask whether their answer is for it", text)
        self.assertIn("A dialog is not answered by voice: they pick a choice in Rex, and you call answer for none.", text)
        self.assertEqual(text.count("in a dialog of the program's own"), 1)

    def test_the_refusal_for_a_session_that_asks_nothing_reads_no_screen_for_the_dialog(self):
        # The refusal knows the dialog by the server's own record of
        # what the user was told, and reads Rex no more often than the
        # older server did. (A form of this repair read the screen of
        # each session that asks. In a run of random flows that one
        # more read was the call in which Rex failed, and the flow
        # went on other than on the older server.)
        s, rex, clock = self.world(DIALOG, "permission")
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "login bug session'ına evet", "can_call": True})
        clock.now += 1
        ran = len(rex.ran)
        self.assertTrue(s._told_as_a_dialog(2))
        self.assertIn("is not answered by voice", s._who_asks(1))
        self.assertEqual(len(rex.ran), ran)
        # Not told of the dialog: the older text, and the answer that
        # the model then calls for it is refused with the dialog's own
        # refusal and its screen.
        s, rex, clock = self.world(DIALOG, "permission")
        s.refresh()
        self.assertFalse(s._told_as_a_dialog(2))
        self.assertNotIn("dialog", s._who_asks(1))
        # Told as a dialog, and the session asks something else now, by
        # what Rex says of it: the record is of another question.
        s, rex, clock = self.world(DIALOG, "permission")
        s.sessions({})
        rex.status["b2"] = [{"state": "blocked", "kind": "permission", "updated_at": "2020-01-01T00:00:30+00:00"}]
        rex.looks["b2"] = [PERMISSION] * 400
        s.refresh()
        self.assertFalse(s._told_as_a_dialog(2))
        self.assertNotIn("dialog", s._who_asks(1))
        # With no time from the program the record cannot be held
        # against what it asks now.
        s, rex, clock = self.world(DIALOG, "permission")
        rex.status["b2"] = [{"state": "blocked", "kind": "permission"}]
        s.sessions({})
        self.assertFalse(s._told_as_a_dialog(2))

    def test_the_refusal_for_a_session_that_asks_nothing_is_the_older_one_with_no_dialog(self):
        s, rex, clock = self.world(PERMISSION, "permission")
        s.sessions({})
        clock.now += 6
        s.on_user_said({"text": "login bug session'ına evet", "can_call": True})
        clock.now += 1
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "1"})
        self.assertTrue(str(refused.exception).endswith(
            "Tell the user in one sentence that the session they named asks nothing, and which one does and what it "
            "asks, and ask whether their answer is for it. Do not read the session they named for that. If they "
            "answer after that, call answer for the session that asks."
        ), str(refused.exception))
        self.assertNotIn("dialog", str(refused.exception))

    def test_the_news_of_a_dialog_with_no_list_names_no_yes_and_no_no(self):
        bare = "\n".join([
            "⏺ I ran the tests.", "", "▔" * 100, "  The window was open for a long time", "", "  Nothing is lost.", "",
            "  Enter to go on · Esc to cancel",
        ])
        s, rex, clock = self.world(bare, "permission")
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        news = " ".join(str(s.on_tick({})).split())
        self.assertIn("this one is not answered by voice: they answer it in Rex", news)
        self.assertIn("Tell them now what it says", news)
        for words_of_it in ("evet or hayır", "When they have answered, call answer", "what the choices are"):
            self.assertNotIn(words_of_it, news)
        # The user counts as told of it, as of any dialog, and it takes
        # no word.
        self.assertIn("b2", s.told_dialogs)
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])


class TheRefusalLeavesTheServerAsTheOlderOneDid(unittest.TestCase):
    """A read of the refusal "is not answered by voice" found four flows
    in which a key was pressed or a text typed that the server before it
    refused. They had one cause. The new refusal came before the server
    noted the screen and before it used the user's sentence up, and the
    older refusals came after both. And the line for one unclear word
    was not given, so the note of that word was not made."""

    def asking(self, screen=NO_YES_NO_NO, kind="permission"):
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [screen] * 400
        rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
        return s, rex, clock

    def says(self, s, clock, text, wait=6, **front):
        """The hook, with the app's own call made at once when it names one."""
        clock.now += wait
        out = s.on_user_said(dict({"text": text, "can_call": True}, **front))
        call = getattr(out, "call", None)
        if call:
            getattr(s, call["name"])(dict(call["arguments"]))
        clock.now += 1
        return out

    def refused(self, s, said):
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2", "said": said})
        return str(refused.exception)

    def test_a_second_call_presses_nothing_in_the_question_that_came_after(self):
        # The model calls answer again after the refusal, and another
        # question stands there by then. The first call has to have
        # noted the first screen: the sentence is older than the second.
        for said in ("Review session'ına evet", "Review session'ına tamam"):
            for told in (False, True):
                s, rex, clock = self.asking()
                s.show({"session": "1"})
                if told:
                    s.sessions({})
                self.says(s, clock, said)
                self.assertIn("is not answered by voice", self.refused(s, said))
                rex.looks["b2"] = [PERMISSION] * 400
                clock.now += 2
                self.refused(s, said)
                self.assertEqual(rex.keys(), [], (said, told))

    def test_the_refusal_at_a_question_that_is_cut_forgets_the_telling(self):
        # The top of a box goes out of sight after the user was told of
        # it. The refusal there used to give the screen, and with no
        # question on it the note that the user was told went. The
        # reworded refusal gives no screen, and kept the note: when the
        # top came back, a second call pressed "1" for a yes that the
        # older server refused.
        cut = PERMISSION[PERMISSION.index(" Bash command"):]
        self.assertEqual(rex_mcp.question_region(cut), [])
        for again in ("the same sentence", "one more yes"):
            s, rex, clock = self.asking(PERMISSION)
            s.read({"session": "2"})
            self.assertIn("b2", s.told_asks)
            rex.looks["b2"] = [cut] * 400
            self.says(s, clock, "evet")
            self.assertIn("cannot be read whole", self.refused(s, "evet"))
            self.assertNotIn("b2", s.told_asks)
            rex.looks["b2"] = [PERMISSION] * 400
            clock.now += 2
            if again == "one more yes":
                self.says(s, clock, "evet")
            self.assertIn("had not been told", self.refused(s, "evet"))
            self.assertEqual(rex.keys(), [], again)

    def test_the_refusal_says_why_the_box_takes_no_voice(self):
        # Rex reports a permission, or a choice opens with a yes: the
        # refusal says that it counts as one.
        yesish = NO_YES_NO_NO.replace("1. Staging", "1. Yes, update them")
        for screen, kind in ((NO_YES_NO_NO, "permission"), (yesish, "question")):
            s, rex, clock = self.asking(screen, kind)
            s.sessions({})
            self.says(s, clock, "ikincisi")
            self.assertIn("It counts as a permission", self.refused(s, "ikincisi"))
        # A question of Claude's own of which every choice lasts is no
        # permission, and the refusal does not call it one.
        lasting = NO_YES_NO_NO.replace("1. Staging", "1. Always allow it").replace("2. Production", "2. Allow all in this session")
        lasting = lasting.replace("3. Skip", "3. Trust this folder")
        s, rex, clock = self.asking(lasting, "question")
        s.sessions({})
        self.says(s, clock, "ikincisi")
        text = self.refused(s, "ikincisi")
        self.assertIn("is not answered by voice. Each of its choices gives more than this one time", text)
        self.assertNotIn("It counts as a permission", text)
        self.assertEqual(rex.keys(), [])

    def test_the_refused_sentence_asks_for_no_message_afterwards(self):
        # The refused answer uses the sentence up, as every refusal of
        # an answer does. A draft of the model's after it was typed.
        screen = NO_YES_NO_NO.replace("1. Staging", "1. Yes, update them").replace("2. Production", "2. Skip the docs")
        for said, text in (("evet", "Devam et."), ("ikincisi", "ikincisi"), ("evet", "git push --force")):
            s, rex, clock = self.asking(screen, "question")
            s.sessions({})
            self.says(s, clock, said)
            self.refused(s, said)
            clock.now += 2
            with self.assertRaisesRegex(rex_mcp.RexError, "the user did not ask for this message"):
                s.draft({"session": "1", "text": text})
            self.assertEqual(rex.typed, [], (said, text))

    def test_an_answer_for_the_dialog_joins_no_message_that_is_dictated(self):
        front = {"front_app": "Rex", "front_title": "Login page review - work"}
        for answers in (["review olanına ikincisi"], ["ikincisi", "review session'ına birincisi"]):
            s, rex, clock = self.asking()
            s.read({"session": "1"})
            s.sessions({})
            self.says(s, clock, "Şunu yaz: testleri çalıştır.", wait=5, **front)
            for said in answers:
                self.says(s, clock, said, wait=4, **front)
                self.refused(s, said)
            clock.now += 2
            s.draft({"session": "1", "text": "testleri çalıştır."})
            self.assertEqual(rex.prompts["b1"], "testleri çalıştır.", answers)

    def test_one_unclear_word_gets_its_line_and_the_escape_stays_with_the_dialog(self):
        # The app hears "epic". The older server gave its line, refused
        # the model's show of another session for that word, and
        # "ESC'ye bas" then went to the dialog. Without the line the
        # show went through, and Escape stopped the work of session 1.
        front = {"front_app": "Rex", "front_title": "Login page review - work"}
        s, rex, clock = self.asking()
        rex.status["b1"] = [{"state": "working"}]
        s.sessions({})
        line = self.says(s, clock, "epic", wait=5, **front)
        self.assertIn('I heard "epic". 2. "Login page review" still waits for an answer', str(line))
        # The line offers no yes and no no there.
        self.assertNotIn("evet", str(line))
        self.assertIn("in Rex", str(line))
        with self.assertRaisesRegex(rex_mcp.RexError, "one word from the user that is no request"):
            s.show({"session": "1"})
        self.says(s, clock, "ESC'ye bas", wait=4, **front)
        self.assertEqual([(r[r.index("-b") + 1], r[5:]) for r in rex.ran if r[0] == "send-key"], [("b2", ("escape",))])

    def test_an_answer_for_another_session_is_still_told_as_one(self):
        # "Teslimat session'ına evet", while this one asks: the refusal
        # that says so comes first, as before.
        s, rex, clock = self.asking()
        s.sessions({})
        self.says(s, clock, "login bug session'ına ikincisi")
        self.assertIn("the user's answer is not for this session", self.refused(s, "login bug session'ına ikincisi"))


class AQuestionWhoseTopIsOutOfSight(unittest.TestCase):
    """A box taller than the pane has no frame on the screen. The user is
    never told such a question whole, so a bare yes is never taken for
    it. The refusal said "tell them now, and call answer again", and the
    same refusal came again: the model told the question over and over."""

    def asking(self):
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [CUT] * 200
        return s, rex, clock

    def test_a_bare_yes_is_refused_and_the_refusal_names_the_ways_on(self):
        s, rex, clock = self.asking()
        s.sessions({})
        s.read({"session": "2"})
        for _ in range(2):
            clock.now += 6
            s.on_user_said({"text": "evet", "can_call": True})
            clock.now += 1
            with self.assertRaises(rex_mcp.RexError) as refused:
                s.answer({"session": "2"})
            text = str(refused.exception)
            self.assertIn("cannot be read whole", text)
            self.assertIn("name of the session", text)
            self.assertIn("in Rex", text)
            self.assertNotIn("call answer again", text)
            self.assertNotIn("call answer once more", text)
        self.assertEqual(rex.keys(), [])

    def test_the_answer_with_the_name_of_the_session_is_taken_as_before(self):
        s, rex, clock = self.asking()
        s.sessions({})
        s.read({"session": "2"})
        clock.now += 6
        s.on_user_said({"text": "Review session'ına evet", "can_call": True})
        clock.now += 1
        s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_question_that_is_whole_on_the_screen_keeps_its_refusal(self):
        # The user was not told yet: the model is to tell them, and then
        # the answer is taken.
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [PERMISSION] * 200
        s.refresh()
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        with self.assertRaisesRegex(rex_mcp.RexError, "call answer again"):
            s.answer({"session": "2"})
        clock.now += 6
        s.on_user_said({"text": "evet", "can_call": True})
        clock.now += 1
        s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [("1",)])


class AWordAtADialogIsKeptAsItWas(unittest.TestCase):
    """What a fifth read found. Nothing is pressed at a dialog. But the
    sentence that the user said for it counts as used exactly where the
    older server counted it so, and the server's notes of the screen are
    the ones that server made. Each of the two differed, and each led to
    a key or to typed text later on."""

    @staticmethod
    def dialog(choices, top=True, older=False):
        # `older`: the box of an older question stands above, under a
        # plain rule. The older server read that box and the dialog as
        # one question, and so it counted the user as told of it.
        rows = ["⏺ Bash(make test)", "─" * 100, " Bash command", " make test", " Do you want to proceed?"] if older else []
        rows += ["⏺ I ran the tests and three of them fail.", ""] + (["▔" * 100] if top else [])
        rows += ["  The window was open for a long time", "", "  Go on with this session?", ""]
        rows += [f"  {'❯' if at == 0 else ' '} {choice}" for at, choice in enumerate(choices)]
        return "\n".join(rows + ["", "", "  Enter to confirm · Esc to cancel"])

    def asking(self, screen, kind="permission"):
        s, rex, clock = sessions(lines="en")
        rex.looks["b2"] = [screen] * 400
        rex.status["b2"] = [{"state": "blocked", "kind": kind, "updated_at": ASKED}]
        return s, rex, clock

    def says(self, s, clock, text):
        clock.now += 6
        out = s.on_user_said({"text": text, "can_call": True})
        clock.now += 1
        return out

    def heard(self, s):
        return [entry[2] for entry in s.heard]

    def test_a_word_that_gives_up_still_gives_the_message_up(self):
        # "İptal" is a no, and it gives a message up. The dialog has a
        # choice that a no picks. The refusal used the word up, and the
        # model's next draft was typed: the user had given it up.
        for choices, kind, word in ((["Go on as it is", "No, stop here"], "permission", "iptal et"), (["Start once more", "Cancel"], "question", "cancel")):
            s, rex, clock = self.asking(self.dialog(choices), kind)
            s.sessions({})
            self.says(s, clock, "Şunu yaz: testleri çalıştır.")
            self.says(s, clock, word)
            with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
                s.answer({"session": "2"})
            self.assertEqual(self.heard(s)[-1], word)
            clock.now += 1
            with self.assertRaisesRegex(rex_mcp.RexError, "the user did not ask for this message"):
                s.draft({"session": "1", "text": "testleri çalıştır."})
            self.says(s, clock, "Gönder.")
            self.assertEqual((rex.keys(), rex.typed), ([], []), word)

    def test_a_plain_word_stays_heard_where_the_older_server_kept_it(self):
        # With no older box above the dialog, that server never counted
        # the user as told of it: a word with no name in it was kept.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"]))
        s.sessions({})
        self.says(s, clock, "birincisi")
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((self.heard(s), rex.keys()), (["birincisi"], []))

    def test_a_sentence_with_the_name_of_the_session_is_used_as_it_was(self):
        # That server took such a sentence for an answer whatever the
        # user had been told. It is used up here too, and nothing is
        # pressed for it.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"]))
        s.sessions({})
        self.says(s, clock, "review session'ına birincisi")
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((self.heard(s), rex.keys()), ([], []))

    def test_under_an_older_box_a_plain_word_is_used_as_it_was(self):
        # There the older server counted the user as told, by the box
        # and the dialog as one question, and it used the word up. A
        # first repair kept every word at a dialog: the model's draft
        # of that word then passed here, and not on the older server.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True))
        s.sessions({})
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], ["b2"]))
        self.says(s, clock, "birincisi")
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((self.heard(s), rex.keys()), ([], []))
        # A second call finds no word, and it keeps none.
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((self.heard(s), rex.keys()), ([], []))

    def test_the_older_record_lasts_as_long_as_a_telling_lasts(self):
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True))
        s.sessions({})
        clock.now += rex_mcp.KNOWN_LASTS + 1
        self.says(s, clock, "birincisi")
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((self.heard(s), rex.keys()), (["birincisi"], []))

    def test_the_older_record_is_of_the_box_when_the_dialog_is_gone(self):
        # The box under the plain rule is the question again: the
        # older record is of that box, and the dialog's own is gone.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True))
        s.sessions({})
        rex.looks["b2"] = [PERMISSION] * 400
        clock.now += 3
        s.sessions({})
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], []))
        self.assertEqual((s.told_asks["b2"]["asked"][2], s.told_asks["b2"]["at"]), (tuple(rex_mcp.question_region(PERMISSION)), clock.now))

    def test_the_hook_does_not_look_at_a_dialog_that_was_told(self):
        # The hook asked the answer tool for a sentence with the name of
        # the session. The tool's look noted the dialog's screen. When
        # the top of the dialog was out of sight later, an answer was
        # pressed for that note.
        whole, cut = self.dialog(["Yes", "No"]), self.dialog(["Yes", "No"], top=False)
        s, rex, clock = self.asking(whole)
        s.sessions({})
        clock.now += 6
        looks = sum(1 for ran in rex.ran if ran[0] == "capture")
        out = s.on_user_said({"text": "review session'ına evet", "can_call": True})
        self.assertIsNone(getattr(out, "call", None))
        self.assertEqual(sum(1 for ran in rex.ran if ran[0] == "capture"), looks)
        self.assertEqual(s.questions, {})
        # The read's flow: a permission, then the dialog, then the
        # dialog without its top.
        s, rex, clock = self.asking(PERMISSION)
        s.sessions({})
        self.says(s, clock, "bir saniye")
        with self.assertRaises(rex_mcp.RexError):
            s.answer({"session": "2"})
        rex.looks["b2"] = [whole] * 400
        clock.now += 5
        s.sessions({})
        self.says(s, clock, "review session'ına evet")
        rex.looks["b2"] = [cut] * 400
        clock.now += 4
        self.says(s, clock, "review session'ına evet")
        for _ in range(2):
            with self.assertRaisesRegex(rex_mcp.RexError, "the user has not answered this question"):
                s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [])

    def looks(self, rex):
        return sum(1 for ran in rex.ran if ran[0] == "capture")

    def test_after_news_the_hook_looks_only_where_the_older_record_has_the_news(self):
        # The older server kept the id of a piece of news with its
        # record, and a new record had none. Its record of a dialog was
        # the older box and the dialog as one question: with other rows
        # in that box it wrote a new record. This server's own record
        # of the dialog stays then, with the id. The hook must not go
        # by it: its look would note the screen where the older look
        # did not. (It cannot now: the id is kept with the older
        # record alone.)
        for changed, looked in ((False, 2), (True, 1)):
            s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True), "question")
            s.sessions({})
            s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
            news = s.on_tick({})
            self.assertEqual(s.told_asks["b2"]["news"], news.id)
            if changed:
                rex.looks["b2"] = [self.dialog(["Start once more", "Cancel"], older=True).replace(" make test", " ls")] * 400
                clock.now += 2
                was = s.told_dialogs["b2"]
                s.sessions({})
                # A new older record, with no id. The dialog's own
                # record stays: its lines are the same.
                self.assertNotIn("news", s.told_asks["b2"])
                self.assertIs(s.told_dialogs["b2"], was)
            clock.now += 6
            before = self.looks(rex)
            out = s.on_user_said({"text": "Vazgeç.", "can_call": True, "after_news": news.id})
            # (One look is for the line 'I heard', as the older server
            # made it: see _no_answer_heard.)
            self.assertEqual(self.looks(rex) - before, looked, changed)
            self.assertEqual((getattr(out, "call", None), s.unclear, rex.keys()), (None, (s.said, 2), []), changed)
            self.assertEqual(str(out), 'I heard "Vazgeç.". 2. "Login page review" still waits for an answer: pick a choice in Rex', changed)

    def test_the_word_after_the_older_line_is_looked_at_as_it_was(self):
        # For one word that is no answer the older server gave its line
        # 'I heard "…"' with every choice, and the hook then asked the
        # answer tool for the next word. That look noted the screen.
        # The line names no choice for a dialog here, and the look is
        # made all the same: a note that only one of the two servers
        # has led to a key before.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True), "question")
        s.sessions({})
        out = self.says(s, clock, "dur")
        self.assertEqual(str(out), 'I heard "dur". 2. "Login page review" still waits for an answer: pick a choice in Rex')
        self.assertEqual((s.unclear, s.asked_again["block"]), ((s.said, 2), "b2"))
        self.assertEqual(s.questions, {})
        out = self.says(s, clock, "bir saniye")
        self.assertEqual((str(out), getattr(out, "call", None), rex.keys()), ("", None, []))
        self.assertIn("b2", s.questions)
        # Not for the sentence after that one, and not with no older
        # box above the dialog: there the older server knew no question.
        s.questions.clear()
        self.says(s, clock, "bir saniye")
        self.assertEqual(s.questions, {})
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"]), "question")
        s.sessions({})
        before = self.looks(rex)
        out = self.says(s, clock, "dur")
        self.says(s, clock, "bir saniye")
        self.assertEqual((str(out), s.unclear, self.looks(rex) - before, s.asked_again, s.questions), ("", None, 0, None, {}))

    def test_a_read_that_does_not_give_the_older_box_writes_no_older_record(self):
        # What a sixth read found. The older server's read tool counted
        # the user as told only when every line of its question stood
        # in the text it gave, and its question began at the older box.
        # With few lines read, or on a tall screen, it wrote no record.
        # An earlier form counted the user as told there all the same: a
        # message that the user had given up was typed and sent.
        tall = self.dialog(["Start once more", "Cancel"], older=True).replace(
            "⏺ I ran", "\n".join(f"  line {at} of what Claude wrote" for at in range(62)) + "\n⏺ I ran"
        )
        for screen, args, word, kind, listed in (
            (self.dialog(["Go on as it is", "No, stop here"], older=True), {"session": "2", "lines": 9}, "iptal et", "permission", False),
            (self.dialog(["Go on as it is", "No, stop here"], older=True), {"session": "2", "lines": 9}, "iptal et", "permission", True),
            (tall, {"session": "2"}, "cancel", "question", False),
        ):
            s, rex, clock = self.asking(screen, kind)
            if listed:
                # The list writes the older record, and the read takes
                # it away as the older read took it away.
                s.sessions({})
                self.assertIn("b2", s.told_asks)
                clock.now += 2
            self.assertIn("Go on with this session?", s.read(args))
            # The dialog's own lines were all given: told of it as a
            # dialog, and of no question by the older record.
            self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]), args)
            self.says(s, clock, "Şunu yaz: testleri çalıştır.")
            self.says(s, clock, word)
            with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
                s.answer({"session": "2"})
            self.assertEqual(self.heard(s)[-1], word)
            clock.now += 1
            with self.assertRaisesRegex(rex_mcp.RexError, "the user did not ask for this message"):
                s.draft({"session": "1", "text": "testleri çalıştır."})
            self.says(s, clock, "Gönder.")
            self.assertEqual((rex.keys(), rex.typed), ([], []), args)
        # A read that gives the older box too writes the older record.
        s, rex, clock = self.asking(self.dialog(["Go on as it is", "No, stop here"], older=True))
        s.read({"session": "2"})
        self.assertEqual((s.told_asks["b2"]["at"], s.told_dialogs["b2"]["at"]), (clock.now, clock.now))

    def test_after_such_a_read_the_hook_makes_no_look(self):
        # The same read: by a record that the older server did not
        # have, the hook asked the answer tool for a word, the look
        # noted the screen, and the next answer was pressed by that.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True), "question")
        s.read({"session": "2", "lines": 9})
        before = self.looks(rex)
        out = self.says(s, clock, "dur")
        self.assertEqual((str(out), s.unclear, s.asked_again, self.looks(rex) - before), ("", None, None, 0))
        self.says(s, clock, "bir saniye")
        self.assertEqual((s.questions, rex.keys()), ({}, []))

    def test_a_look_at_another_session_is_refused_where_it_was(self):
        # The same read. For a number, a place or the name of a choice
        # of the one question that the user knew of, the older server
        # refused the model's look at another session. Under an older
        # box it knew the dialog so. Here the look went through, and
        # the user's next "evet" was typed into the session shown.
        for tool in ("show", "read"):
            s, rex, clock = self.asking(self.dialog(["Start once more", "Go on as it is", "Go on elsewhere"], older=True), "question")
            rex.screens["b1"] = "● Done. The tests pass.\n\nCommit etmemi ister misin?\n\n\n╭────╮\n"
            s.sessions({})
            self.says(s, clock, "bir numara")
            was, looks = s.current, self.looks(rex)
            # No word answers a dialog: the model is not sent to the
            # answer tool, as the older refusal sent it.
            with self.assertRaisesRegex(rex_mcp.RexError, "fit a choice of what 2. .* asks.*dialog of the program's own.*Do not call answer") as refused:
                getattr(s, tool)({"session": "1"})
            self.assertNotIn("Call answer", str(refused.exception))
            self.assertEqual((s.current, self.looks(rex), rex.fronted), (was, looks, 0))
            self.says(s, clock, "evet")
            self.says(s, clock, "Gönder.")
            self.assertEqual((rex.keys(), rex.typed), ([], []), tool)
        # With the dialog alone that server knew no question, and the
        # look goes through as it did.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Go on as it is", "Go on elsewhere"]), "question")
        s.sessions({})
        self.says(s, clock, "bir numara")
        self.assertIn("showing 1.", s.show({"session": "1"}))
        # A sentence that names the other session is no answer.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Go on as it is", "Go on elsewhere"], older=True), "question")
        s.sessions({})
        self.says(s, clock, "notes session'ı, bir numara")
        self.assertIn("showing 3.", s.show({"session": "3"}))
        # Where Rex gives no time of asking, the record cannot be held
        # against the session. The look is refused all the same, with
        # the older text: the answer tool reads the screen.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Go on as it is", "Go on elsewhere"], older=True), "question")
        rex.status["b2"] = [{"state": "blocked", "kind": "question"}]
        s.sessions({})
        self.says(s, clock, "bir numara")
        with self.assertRaisesRegex(rex_mcp.RexError, "Call answer for that session with their words"):
            s.show({"session": "1"})
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual((rex.keys(), rex.typed), ([], []))

    def test_a_dialog_is_one_of_the_known_questions_only_where_it_was(self):
        # Two sessions ask: a question in one, a dialog in the other.
        # Under an older box the older server knew two questions, and
        # for one word that is no answer it gave no line. Here the line
        # came for the other session's question.
        def both_ask(older):
            s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=older), "question")
            rex.looks["b1"] = [QUESTION] * 400
            rex.status["b1"] = [{"state": "blocked", "kind": "question", "updated_at": ASKED}]
            s.sessions({})
            return s, rex, clock

        s, rex, clock = both_ask(older=True)
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b1", "b2"], ["b2"]))
        before = self.looks(rex)
        out = self.says(s, clock, "dur")
        self.assertEqual((str(out), s.unclear, s.asked_again, self.looks(rex) - before), ("", None, None, 0))
        # With the dialog alone it knew one question, and the line
        # comes for that one, as it came.
        s, rex, clock = both_ask(older=False)
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b1"], ["b2"]))
        out = self.says(s, clock, "dur")
        self.assertIn('I heard "dur". 1. ', str(out))
        self.assertEqual(s.unclear, (s.said, 1))

    def test_after_the_line_for_a_dialog_no_other_session_is_shown(self):
        # The older server's line for one word that is no answer held
        # the model's show of another session back: the word was no
        # request. The same holds where the line is given for a dialog.
        s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=True), "question")
        s.sessions({})
        out = self.says(s, clock, "epic")
        self.assertIn("pick a choice in Rex", str(out))
        self.assertNotIn("Start once more", str(out))
        with self.assertRaisesRegex(rex_mcp.RexError, "the app heard one word from the user that is no request") as refused:
            s.show({"session": "1"})
        # A seventh read found "wait for them to say it again" here. No
        # spoken answer can come for a dialog.
        self.assertIn("pick a choice in Rex", str(refused.exception))
        self.assertNotIn("say it again", str(refused.exception))
        self.assertEqual((rex.keys(), rex.typed), ([], []))

    def test_a_refusal_at_a_dialog_leaves_the_record_of_the_box_before_it(self):
        # What a seventh read found. The user was told of a box under
        # the plain rule. A dialog then stood alone in that pane, with
        # the same time of asking, and a word named a choice that is
        # not picked by voice. The older server refused with no screen
        # and kept its record. A form of this change gave the dialog's
        # screen and wrote the dialog over that record. When the box
        # stood there again the record was gone: the model's show of
        # another session passed for a number, and the user's "evet"
        # was typed there and sent.
        lasts = self.dialog(["Start once more", "Go on as it is", "Don't ask again"])
        for box, kind, named, closed in (
            (QUESTION, "question", "review session'ına üçüncüsü", "escape"),
            (QUESTION, "question", "review session'ına üçüncüsü", "hand"),
            (PERMISSION, "permission", "review session'ına birincisi", "escape"),
        ):
            s, rex, clock = self.asking(box, kind)
            rex.screens["b1"] = "● Done. The tests pass.\n\nCommit etmemi ister misin?\n\n\n╭────╮\n"
            s.sessions({})
            was = dict(s.told_asks["b2"])
            rex.looks["b2"] = [lasts] * 400
            self.says(s, clock, named)
            with self.assertRaisesRegex(rex_mcp.RexError, "(?s)is not answered by voice.*The window was open for a long time"):
                s.answer({"session": "2"})
            # The dialog is told in its own record. The record of the
            # box is the one it was.
            self.assertEqual((s.told_asks["b2"], sorted(s.told_dialogs)), (was, ["b2"]), kind)
            rex.looks["b2"] = [box] * 400
            if closed == "escape":
                self.says(s, clock, "ESC'ye bas")
                self.assertEqual(rex.keys(), [("escape",)])
                self.assertEqual((s.told_asks["b2"], s.told_dialogs), (was, {}), kind)
            else:
                clock.now += 6
                s.sessions({})
                self.assertEqual((s.told_asks["b2"]["at"], s.told_dialogs), (was["at"], {}), kind)
            self.says(s, clock, "bir numara" if kind == "question" else "epic")
            with self.assertRaisesRegex(rex_mcp.RexError, 'answer what 2\\. "Login page review" asks|one word from the user that is no request'):
                s.show({"session": "1"})
            self.says(s, clock, "evet")
            self.says(s, clock, "Gönder.")
            self.assertEqual((rex.keys(), rex.typed), ([("escape",)] if closed == "escape" else [], []), (kind, closed))

    def test_a_dialog_too_long_to_give_leaves_the_older_record_too(self):
        # The same read, by another way: a dialog whose own lines pass
        # the length that a refusal gives. The refusal then dropped the
        # record with the older server's inside it.
        rows = ["⏺ Bash(make test)", "─" * 100, " Bash command", " make test", " Do you want to proceed?"]
        rows += ["⏺ I ran the tests and three of them fail.", "", "▔" * 100, "  The window was open for a long time", ""]
        rows += [f"  {at + 1:2}. file number {at + 1} of this session was changed and is not saved yet" for at in range(50)]
        rows += ["", "  Choose how this session goes on.", "", "  ❯ Start once more", "    Go on as it is", "    Don't ask again"]
        screen = "\n".join(rows + ["", "", "  Enter to confirm · Esc to cancel"])
        self.assertGreater(len("\n".join(rex_mcp.dialog_region(screen))), rex_mcp.SHOWN_QUESTION)
        s, rex, clock = self.asking(screen, "question")
        rex.screens["b1"] = "● Done. The tests pass.\n\nCommit etmemi ister misin?\n\n\n╭────╮\n"
        s.read({"session": "2", "lines": 400})
        was = dict(s.told_asks["b2"])
        self.assertIn("b2", s.told_dialogs)
        self.says(s, clock, "üçüncüsü")
        with self.assertRaisesRegex(rex_mcp.RexError, "(?s)is not answered by voice.*cannot be given here whole"):
            s.answer({"session": "2"})
        self.assertEqual((s.told_asks["b2"], s.told_dialogs), (was, {}))
        self.says(s, clock, "bir numara")
        with self.assertRaisesRegex(rex_mcp.RexError, 'fit a choice of what 2\\. "Login page review" asks|answer what 2\\. "Login page review" asks'):
            s.show({"session": "1"})
        self.says(s, clock, "evet")
        self.says(s, clock, "Gönder.")
        self.assertEqual((rex.keys(), rex.typed), ([], []))

    def test_a_dialog_that_is_gone_is_spoken_of_no_more_once_the_screen_is_read(self):
        # The dialog's own record words a refusal, and it is held
        # against what Rex says of the session, not against the screen.
        # Any reading of the screen that shows no dialog takes it away.
        s, rex, clock = self.asking(DIALOG, "question")
        s.sessions({})
        self.assertTrue(s._told_as_a_dialog(2))
        rex.looks["b2"] = [QUESTION] * 400
        clock.now += 3
        s.sessions({})
        self.assertEqual((s._told_as_a_dialog(2), s.told_dialogs, sorted(s.told_asks)), (False, {}, ["b2"]))
        self.says(s, clock, "Review session'ını durdur.")
        with self.assertRaisesRegex(rex_mcp.RexError, "a no \\(hayır\\) refuses it"):
            s.interrupt({"session": "2"})

    def test_a_key_under_other_rows_drops_the_older_record_as_it_was_dropped(self):
        # "ESC'ye bas" at a dialog that stays open. The older record
        # holds the rows of the box above the dialog too. With other
        # rows there after the key it is dropped, as it was: by a
        # record that stayed, the hook looked where the older server
        # did not. The dialog's own record stays, with the same lines.
        screen = self.dialog(["Start once more", "Cancel"], older=True)
        for after, kept in ((screen, True), (screen.replace(" make test", " ls"), False)):
            s, rex, clock = self.asking(screen, "question")
            s.sessions({})
            self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], ["b2"]))
            inner = rex.run

            def run(*args, inner=inner, rex=rex, after=after):
                got = inner(*args)
                if args[:1] == ("send-key",):
                    rex.looks["b2"] = [after] * 400
                return got

            rex.run = run
            self.says(s, clock, "ESC'ye bas")
            self.assertEqual(rex.keys(), [("escape",)], kept)
            self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"] if kept else [], ["b2"]))

    def test_a_draft_for_the_session_of_a_dialog_asks_for_no_spoken_answer(self):
        s, rex, clock = self.asking(DIALOG)
        s.sessions({})
        self.says(s, clock, "Review session'ına şunu yaz: devam et.")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.draft({"session": "2", "text": "devam et."})
        text = " ".join(str(refused.exception).split())
        self.assertIn("in a dialog of the program's own", text)
        self.assertIn("pick a choice in Rex", text)
        self.assertNotIn("call answer with what they say", text)
        self.assertEqual(rex.typed, [])

    def test_an_interrupt_at_a_dialog_asks_for_no_spoken_answer(self):
        s, rex, clock = self.asking(DIALOG)
        s.sessions({})
        self.says(s, clock, "Review session'ını durdur.")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.interrupt({"session": "2"})
        text = " ".join(str(refused.exception).split())
        self.assertIn("in a dialog of the program's own", text)
        self.assertIn("pick a choice in Rex", text)
        self.assertNotIn("a no (hayır) refuses it", text)
        self.assertEqual(rex.keys(), [])

    def test_an_answer_that_leads_to_a_dialog_says_that_no_word_answers_it(self):
        s, rex, clock = self.asking(PERMISSION)
        s.sessions({})
        self.says(s, clock, "evet")
        rex.looks["b2"] = [PERMISSION] + [DIALOG] * 400
        text = " ".join(str(s.answer({"session": "2"})).split())
        self.assertEqual(rex.keys(), [("1",)])
        self.assertIn("It shows a dialog of the program's own now, which no word answers", text)
        self.assertIn("pick a choice in Rex", text)
        self.assertNotIn("call answer when they have answered", text)
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))
        # The user's next yes presses nothing there.
        self.says(s, clock, "evet")
        with self.assertRaisesRegex(rex_mcp.RexError, "is not answered by voice"):
            s.answer({"session": "2"})
        self.assertEqual(rex.keys(), [("1",)])

    def test_a_dialog_with_no_list_names_the_two_steps_for_its_escape(self):
        bare = "\n".join(["⏺ I ran the tests.", "", "▔" * 100, "  The window was open for a long time", "", "  Nothing is lost.", "", "  Enter to go on · Esc to cancel"])
        s, rex, clock = self.asking(bare)
        s.sessions({})
        self.says(s, clock, "evet")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2"})
        text = " ".join(str(refused.exception).split())
        self.assertIn("It is a dialog of the program's own, which no word answers", text)
        self.assertIn("have that session shown", text)
        self.assertEqual(rex.keys(), [])


class TheOlderTextIsGivenWithTheOlderRecord(unittest.TestCase):
    """What an eighth read found. The older record says that the user
    was told all of the older server's text of a question: the box
    from its plain rule down. A form of this change wrote that record
    and gave the model the dialog's own lines only, from the row of
    "▔" down. On the next screen the row was no frame, the record
    still held, and an "evet" allowed a command that the user was
    never told.

    Where the older record is written, the older text is given."""

    dialog = staticmethod(AWordAtADialogIsKeptAsItWas.dialog)
    asking = AWordAtADialogIsKeptAsItWas.asking
    says = AWordAtADialogIsKeptAsItWas.says

    def rows_over_the_last_lines(self):
        # A permission with a row of "▔" in its box, and the same box
        # with that row where it is no frame. To the older reading the
        # two are one question.
        rows = PERMISSION.splitlines()
        at = rows.index(" Do you want to proceed?")
        yield "\n".join(rows[:at] + ["▔" * 64] + rows[at:]), "\n".join(rows[:at] + [" " + "▔" * 64] + rows[at:])
        yield PERMISSION.rstrip() + "\n" + "▔" * 64 + "\n │", PERMISSION.rstrip() + "\n" + "▔" * 64

    def test_a_row_over_the_last_lines_hides_no_command(self):
        for first, then in self.rows_over_the_last_lines():
            self.assertTrue(rex_mcp.in_a_dialog(first))
            self.assertFalse(rex_mcp.in_a_dialog(then))
            self.assertEqual(rex_mcp.question_region(first), rex_mcp.question_region(then))
            s, rex, clock = self.asking(first)
            listed = " ".join(s.sessions({}).split())
            # The user counts as told by the older record, and the
            # model was given what that record is of: the command.
            self.assertIn("b2", s.told_asks)
            for line in rex_mcp.question_region(first):
                self.assertIn(line, listed)
            self.assertIn("touch probe-file.txt", listed)
            # The older server pressed for this "evet", and it had
            # told the user the command. So it is pressed here.
            rex.looks["b2"] = [then] * 400
            self.says(s, clock, "evet")
            s.answer({"session": "2"})
            self.assertEqual(rex.keys(), [("1",)])

    def test_the_news_and_a_refusal_give_the_older_text_too(self):
        screen = self.dialog(["Start once more", "Cancel"], older=True)
        older = rex_mcp.question_region(screen)
        self.assertIn("make test", older)
        # The news.
        s, rex, clock = self.asking(screen)
        s.refresh()
        s.watching["b2"] = {"since": clock.now, "wall": 0, "worked": True, "calm": 0, "told": None}
        news = " ".join(str(s.on_tick({})).split())
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], ["b2"]))
        for line in older:
            self.assertIn(line, news)
        # The refusal of an answer that gives the screen.
        s, rex, clock = self.asking(screen)
        s.refresh()
        self.says(s, clock, "bilmiyorum")
        with self.assertRaises(rex_mcp.RexError) as refused:
            s.answer({"session": "2"})
        text = " ".join(str(refused.exception).split())
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], ["b2"]))
        for line in older:
            self.assertIn(line, text)
        self.assertEqual(rex.keys(), [])

    def test_a_dialog_alone_is_given_by_its_own_lines(self):
        # The older reading is empty there: no older text, and no
        # older record.
        screen = self.dialog(["Start once more", "Cancel"])
        s, rex, clock = self.asking(screen)
        listed = " ".join(s.sessions({}).split())
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))
        for line in rex_mcp.dialog_region(screen):
            self.assertIn(line, listed)
        self.assertNotIn("cannot be given here whole", listed)

    def test_an_older_text_too_long_for_the_list_leaves_the_dialogs_own_lines(self):
        # The older server gave no text there and wrote no record. The
        # dialog's own lines fit, so they are given, and the user
        # counts as told of the dialog only.
        long = self.dialog(["Start once more", "Cancel"], older=True).replace(
            " make test", " make test " + " ".join(f"--with-part-{at}" for at in range(60))
        )
        self.assertGreater(len("\n".join(rex_mcp.question_region(long))), rex_mcp.LISTED_QUESTION)
        s, rex, clock = self.asking(long)
        listed = " ".join(s.sessions({}).split())
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]))
        for line in rex_mcp.dialog_region(long):
            self.assertIn(line, listed)
        self.assertNotIn("--with-part-59", listed)

    def test_an_older_reading_that_begins_under_the_dialogs_top_leaves_no_dialog_record(self):
        # A made-up screen: under the dialog a plain rule, and under
        # that a short row of "▔" at the very bottom. The dialog is
        # read without the two rows. The older reading begins at the
        # plain rule, and its one line is the row of "▔". That text is
        # given, as it was, and it holds no line of the dialog: the
        # user does not count as told of the dialog.
        screen = self.dialog(["Start once more", "Cancel"]) + "\n" + "─" * 40 + "\n" + "▔" * 8
        self.assertTrue(rex_mcp.in_a_dialog(screen))
        self.assertEqual(rex_mcp.question_region(screen), ["▔" * 8])
        s, rex, clock = self.asking(screen)
        listed = " ".join(s.sessions({}).split())
        self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"], []))
        self.assertNotIn("Go on with this session?", listed)

    def test_after_a_turn_to_another_session_the_refusals_still_speak_of_the_dialog(self):
        # The dialog's own record only words texts, so it is kept when
        # the user turns to another session. The older record is
        # dropped there, as it was. (An eighth read: after a show or a
        # read of another session, a draft was refused with "call
        # answer with what they say", for a dialog that no word
        # answers.)
        spoken = ("call answer with what they say", "a no (hayır) refuses it", "ask whether their answer is for it", "call answer for the session that asks")
        for turn in (None, ("show", {"session": "1"}), ("read", {"session": "3"})):
            for older in (False, True):
                s, rex, clock = self.asking(self.dialog(["Start once more", "Cancel"], older=older))
                self.says(s, clock, "hangi session'lar açık")
                s.sessions({})
                self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), (["b2"] if older else [], ["b2"]))
                if turn:
                    getattr(s, turn[0])(dict(turn[1]))
                    self.assertEqual((sorted(s.told_asks), sorted(s.told_dialogs)), ([], ["b2"]), turn)
                for tool, arguments in (("draft", {"session": "2", "text": "devam et"}), ("send", {"session": "2"}), ("interrupt", {"session": "2"}), ("answer", {"session": "1"})):
                    with self.assertRaises(rex_mcp.RexError) as refused:
                        getattr(s, tool)(dict(arguments))
                    text = " ".join(str(refused.exception).split())
                    self.assertTrue("pick a choice in Rex" in text or "is not answered by voice" in text, (turn, older, tool, text))
                    for words in spoken:
                        self.assertNotIn(words, text, (turn, older, tool))
                self.assertEqual((rex.keys(), rex.typed), ([], []))

    def test_whatever_stands_in_the_box_the_text_holds_what_the_record_is_of(self):
        # Every text that _shows gives, for boxes of many shapes: where
        # the older record is written, each line of the older reading
        # is in the text. And where the dialog's own record is
        # written, each of the dialog's lines is.
        rows = PERMISSION.splitlines()
        at = rows.index(" Do you want to proceed?")
        screens = [PERMISSION, QUESTION, DIALOG, self.dialog(["Yes", "No"]), self.dialog(["Yes", "No"], older=True)]
        screens += [self.dialog(["Start once more", "Cancel"], top=False), self.dialog(["Start once more", "Cancel"], older=True, top=False)]
        screens += [screen for pair in self.rows_over_the_last_lines() for screen in pair]
        screens += [self.dialog(["Start once more", "Cancel"], older=older) + "\n" + "─" * 40 + "\n" + "▔" * 8 for older in (False, True)]
        screens += ["\n".join(rows[:cut] + [rule] + rows[cut:]) for cut in range(8, len(rows)) for rule in ("▔" * 64, "▔" * 7, "  " + "▔" * 64)]
        for screen in screens:
            for limit in (rex_mcp.LISTED_QUESTION, rex_mcp.SHOWN_QUESTION, 120):
                s, rex, clock = self.asking(screen)
                s.refresh()
                pane = s.panes[2]
                text = " ".join(s._shows(pane, screen, limit).split())
                if "b2" in s.told_asks:
                    for line in rex_mcp.question_region(screen):
                        self.assertIn(line, text, (screen, limit))
                if "b2" in s.told_dialogs:
                    for line in rex_mcp.dialog_region(screen):
                        self.assertIn(line, text, (screen, limit))


class ALabelInTheTopRule(unittest.TestCase):
    """Claude Code draws a label in the top rule of a session's input box:
    rules from the left edge, a space, the label, a space and one rule.
    On real screens of version 2.1.358 seventeen of thirty-nine sessions
    at rest had one. The server knew the top of the box only as a row of
    nothing but rules. So it found no box in those sessions: text that
    the user had typed there was not sent on their "gönder", and the
    check of a draft before Enter fell back to the older, weaker one."""

    RULE = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 40 + "\x1b[0m"

    def box(self, top, inside="git status", below=None):
        return "\n".join(["● Done.", "", top, "❯\xa0" + inside, self.RULE if below is None else below, "  status", ""])

    def test_the_box_is_found_under_a_rule_that_carries_a_label(self):
        for top in (
            "─" * 27 + " side-note 2 ─",
            "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 27 + " side-note 2 ─\x1b[0m",
            "─" * 27 + "\x1b[0m \x1b[38;2;8;145;178mfix (the login) bug?\x1b[0m ─",
            "─" * 8 + " x ─",
            "─" * 200 + " a label of sixty letters and more, as a long title of a session has ─",
        ):
            self.assertEqual(rex_mcp.input_box(self.box(top)), ["git status"], top)
            self.assertEqual(rex_mcp.prompt_parts(self.box(top)), ("git status", ""), top)
        # The plain rule, as before.
        self.assertEqual(rex_mcp.input_box(self.box(self.RULE)), ["git status"])

    def test_only_the_shape_that_was_seen_counts_as_such_a_top(self):
        for top in (
            "─" * 7 + " side-note 2 ─",        # fewer rules than a frame begins with
            "  " + "─" * 27 + " side-note 2 ─",  # not at the left edge
            "─" * 27 + " side-note 2",         # no rule after the label
            "─" * 27 + " side-note 2 ─ more",  # something after it
            "─" * 27 + "side-note 2 ─",        # no space before the label
            "─" * 27 + " side ─ note ─",       # a rule inside the label
            "side-note 2 " + "─" * 27,         # the label first
        ):
            self.assertIsNone(rex_mcp.input_box(self.box(top)), top)
        # The rule below the box carries no label: a row of that shape
        # under the mark is text, and no box is found for sure.
        self.assertIsNone(rex_mcp.input_box(self.box(self.RULE, below="─" * 27 + " side-note 2 ─")))
        # A row of that shape inside the box is typed text, as before.
        # Claude Code draws the rows of the text two columns in.
        inside = "\n".join(["● Done.", "", self.RULE, "❯\xa0first row", "  " + "─" * 27 + " typed ─", self.RULE, "  status", ""])
        self.assertEqual(rex_mcp.input_box(inside), ["first row", "  " + "─" * 27 + " typed ─"])
        # At the left edge too: a box under a plain top is read as it
        # always was.
        edge = inside.replace("  " + "─" * 27 + " typed ─", "─" * 27 + " typed ─")
        self.assertEqual(rex_mcp.input_box(edge), ["first row", "─" * 27 + " typed ─"])
        # Two rows of that shape with a mark under each: an older
        # picture above the box, or one box with all these rows. No box
        # is found for sure (see
        # test_a_labelled_top_counts_only_where_nothing_above_could_begin_a_box).
        twice = "\n".join(["● Done.", "", "─" * 27 + " side-note 2 ─", "❯\xa0first row", "─" * 27 + " typed ─", "❯\xa0second", self.RULE, "  status", ""])
        self.assertIsNone(rex_mcp.input_box(twice))
        # A row of that shape in what a session wrote, above the plain
        # rule of the box, is not looked at.
        above = "\n".join(["─" * 27 + " quoted ─", "❯\xa0old", "", self.RULE, "❯\xa0git status", self.RULE, "  status", ""])
        self.assertEqual(rex_mcp.input_box(above), ["git status"])
        # A mark below the box refuses, as before.
        listed = "\n".join(["● Done.", "", "─" * 27 + " side-note 2 ─", "❯\xa0/he", self.RULE, "❯ /help", "  /hooks", ""])
        self.assertIsNone(rex_mcp.input_box(listed))

    def test_an_older_top_row_above_the_box_is_not_its_top(self):
        # A read found Enter pressed in shell mode. Of an older picture
        # of the box only the top row and the row with the mark were
        # left on the screen. The first labelled row with a mark under
        # it was taken for the top, so the box in shell mode below it
        # read as typed text, and "Gönder." ran the shell line.
        #
        # A labelled top is the last row above the bottom rule that can
        # be a top, and it does not count with such an older picture
        # above it.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        for older in (top, plain):
            for live in (top, plain):
                rows = [older, "❯\xa0", "⏺ Done.", "", live, "!\xa0rm -rf build", plain, "  ! for bash mode"]
                vt = "\n".join(rows) + "\n"
                if (older, live) == (plain, top):
                    # A limit of the older server, which this change
                    # leaves as it is: between two plain rules it reads
                    # one box, and the row with the label is text to it.
                    # A box under a plain top is read as it always was
                    # (see test_a_box_under_a_plain_top_is_read_as_before).
                    self.assertEqual(rex_mcp.input_box(vt), rex_mcp.plain_box(vt))
                    self.assertIsNotNone(rex_mcp.plain_box(vt))
                    continue
                self.assertIsNone(rex_mcp.input_box(vt), (older == top, live == top))
                s, rex, clock = sessions(lines="en")
                rex.looks["b1"] = [vt] * 400
                s.show({"session": "1"})
                clock.now += 5
                out = s.on_user_said(dict({"text": "Gönder.", "can_call": True}, **front))
                call = getattr(out, "call", None)
                if call:
                    try:
                        getattr(s, call["name"])(dict(call["arguments"]))
                    except rex_mcp.RexError:
                        pass
                self.assertEqual(rex.keys(), [], (older == top, live == top))
                # The live box at rest under that older row: under a
                # plain top it is found, as on the older server, and
                # only its own text is in it. Under a labelled top no
                # box is found for sure, as on the older server too.
                rows[5] = "❯\xa0git status"
                found = rex_mcp.input_box("\n".join(rows) + "\n")
                self.assertEqual(found, None if live == top else ["git status"], (older == top, live == top))

    def test_the_rows_of_the_text_stand_two_columns_in(self):
        # As a real session drew a text of several rows, read with its
        # control sequences: the gap is two spaces, or a move of the
        # cursor by two columns.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        for first in (top, plain):
            rows = [first, "❯\xa0ilk\x1b[1Csatir", "  ikinci satir kelime1", "\x1b[2Ckelime17 kelime18", plain, "  status"]
            self.assertEqual(rex_mcp.input_box("\n".join(rows) + "\n"), [rows[1][2:], rows[2], rows[3]], first == top)
            self.assertEqual(rex_mcp.prompt_parts("\n".join(rows) + "\n"), ("ilk satir ikinci satir kelime1 kelime17 kelime18", ""))
        # Under a labelled top a row from the left edge is no row of the
        # text, and neither is an empty one: no box is found, as on the
        # older server. So a top row that this server does not know (a
        # rule inside its label) leaves no older picture above it to be
        # taken for the box.
        rows = [top, "❯\xa0ilk\x1b[1Csatir", "  ikinci satir kelime1", "\x1b[2Ckelime17 kelime18", plain, "  status"]
        for odd in ("kelime17 kelime18", "\x1b[1Ckelime17", " kelime17", "!\xa0ls", "─" * 27 + " note ─ two ─", "─" * 27 + " typed ─", "", "   "):
            self.assertIsNone(rex_mcp.input_box("\n".join(rows[:3] + [odd] + rows[4:]) + "\n"), odd)
        older = "\n".join([top, "❯\xa0", "  ⏺ later text", grey + "─" * 8 + " note ─ two ─\x1b[0m", "!\xa0testleri çalıştır", plain, ""])
        self.assertIsNone(rex_mcp.input_box(older))
        # A row of the label's shape two columns in is text, also where
        # the gap is a move of the cursor.
        typed = "\n".join([plain, "❯\xa0first row", "\x1b[2C" + "─" * 27 + " typed ─", plain, "  status", ""])
        self.assertEqual(rex_mcp.input_box(typed), ["first row", "\x1b[2C" + "─" * 27 + " typed ─"])

    def test_a_box_under_a_plain_top_is_read_as_before(self):
        # A second form of this change wanted every row of the text two
        # columns in, under a plain top as well. Where a row stood
        # otherwise it found no box. That is no refusal: with no box
        # the check of a draft before Enter is the older, weaker one, by
        # the start of the draft alone. So text that somebody had typed
        # after a draft was sent with it, and "Vazgeç." cleared it,
        # where the older server read the box and did neither.
        #
        # The older reading is asked first now, and it is unchanged.
        rule, draft, more = "─" * 40, "testleri çalıştır", "&& git push --force"
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        for second in ("  " + more, " " + more, more, "\x1b[1C" + more, "\xa0\xa0" + more, "\x1b[3G" + more, "\t" + more, "\x1b(B  " + more, ""):
            vt = "\n".join(["● Done.", "", rule, "❯\xa0" + draft, second, rule, "  status", ""])
            self.assertEqual(rex_mcp.input_box(vt), [draft, second], second)
            self.assertEqual(rex_mcp.input_box(vt), rex_mcp.plain_box(vt), second)
            if not second or second.startswith("\x1b(B"):
                # (With a sequence that the server does not know before
                # the row, the older server took the row for nothing
                # typed. That is as it was.)
                continue
            for word in ("gönder", "Vazgeç."):
                s, rex, clock = sessions(lines="en")
                s.on_user_said(dict({"text": "Fix session'ına şunu yaz: " + draft, "can_call": True}, **front))
                clock.now += 1
                try:
                    s.draft({"session": "1", "text": draft})
                except rex_mcp.RexError:
                    pass
                before = len(rex.keys())
                rex.looks["b1"] = [vt] * 400
                clock.now += 4
                out = s.on_user_said(dict({"text": word, "can_call": True}, **front))
                call = getattr(out, "call", None) or (word == "gönder" and {"name": "send", "arguments": {"session": "1", "said": word}})
                if call:
                    try:
                        getattr(s, call["name"])(dict(call["arguments"]))
                    except rex_mcp.RexError:
                        pass
                self.assertEqual(rex.keys()[before:], [], (second, word))

    def test_an_older_picture_above_what_the_program_shows_now_is_no_box(self):
        # A second read found an older picture of the box, with a label
        # in its top, read as the box where the program showed something
        # else by then: a dialog with nothing to choose from, no box at
        # all, or a panel of its own under a plain rule. "Gönder." then
        # pressed Enter there. Under the bottom rule of the box stand
        # only the few rows of the program's status.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        notice = ["▔" * 60, "  The sign-in of this window has ended", "", "  Enter to continue · Esc to cancel"]
        panel = ["─" * 60, "  A panel of the program", "", "  Shortcuts", "  ! for bash mode", "  / for commands", "  @ for file paths", "  & for background"]
        for rows in (
            [top, "❯\xa0testleri çalıştır", plain, "  ? for shortcuts", ""] + notice,
            [top, "❯\xa0testleri çalıştır", plain, "  ? for shortcuts", "", "  ⏺ Compacting the conversation…"],
            [top, "❯\xa0git status", "  It changes two files.", "  Nothing else is touched.", ""] + panel,
            [top, "❯\xa0git status", "  It changes two files.", "  Nothing else is touched."] + panel,
            [top, "❯\xa0testleri çalıştır", plain, "  one", "  two", "  three", "  four", "  five"],
            [top, "❯\xa0testleri çalıştır", plain, "  status", "from the left edge"],
            [top, "❯\xa0testleri çalıştır", plain, "  status", "▔" * 60],
        ):
            vt = "\n".join(rows) + "\n"
            self.assertIsNone(rex_mcp.input_box(vt), rows[3:5])
            s, rex, clock = sessions(lines="en")
            rex.looks["b1"] = [vt] * 400
            s.show({"session": "1"})
            clock.now += 5
            out = s.on_user_said(dict({"text": "Gönder.", "can_call": True}, **front))
            call = getattr(out, "call", None)
            if call:
                try:
                    getattr(s, call["name"])(dict(call["arguments"]))
                except rex_mcp.RexError:
                    pass
            self.assertEqual(rex.keys(), [], rows[3:5])
        # The box at rest, with the rows of the status that real screens
        # had under it: one to three, each two columns in.
        for status in (["  one"], ["  one", "  two"], ["  one", "  two", "\x1b[2Cthree"], [" \x1b[2m\x1b[1Cone\x1b[0m"]):
            vt = "\n".join(["⏺ Done.", "", top, "❯\xa0testleri çalıştır", plain] + status + ["", ""]) + "\n"
            self.assertEqual(rex_mcp.input_box(vt), ["testleri çalıştır"], status)

    def box_under_a_label(self, under, text=("❯\xa0testleri çalıştır",), bottom=None):
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        return "\n".join(["⏺ Done.", "", top, *text, plain if bottom is None else bottom, *under]) + "\n"

    def test_under_the_box_stand_one_to_three_rows_each_two_columns_in(self):
        # A third read found an older picture of the box read as the box
        # with a shape under its rule that no real box had. Under 35
        # real boxes stood two or three rows, each exactly two columns
        # in, and one row stands there in a default setup.
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        for name, under in (
            ("nothing under the rule", []),
            ("four rows", ["  one", "  two", "  three", "  four"]),
            ("a notice six columns in", ["      The sign-in of this window has ended", "      Enter to continue · Esc to cancel"]),
            ("a row three columns in", ["  one", "   two"]),
            ("a row one column in", ["  one", " two"]),
            ("a move to the left edge after two spaces", ["  \x1b[1G? for shortcuts"]),
            ("a move to a column after two spaces", ["  \x1b[20G? for shortcuts"]),
            ("a move of a kind that is not known", ["\x1b[2X  ? for shortcuts"]),
        ):
            vt = self.box_under_a_label(under)
            self.assertIsNone(rex_mcp.input_box(vt), name)
            s, rex, clock = sessions(lines="en")
            rex.looks["b1"] = [vt] * 400
            self.assertNotIn("stands typed in its prompt", s.show({"session": "1"}), name)
            clock.now += 5
            out = s.on_user_said(dict({"text": "Gönder.", "can_call": True}, **front))
            call = getattr(out, "call", None)
            if call:
                try:
                    getattr(s, call["name"])(dict(call["arguments"]))
                except rex_mcp.RexError:
                    pass
            self.assertEqual(rex.keys(), [], name)

    def later_without_a_box(self, typed_first, word, later, under, top=None):
        """A draft begins under a labelled top. Then more is typed by
        hand and the screen is `later`. The user says `word`, and the
        app makes the call that the hook names (for "gönder" the model
        calls send where it names none). The keys after the draft, the
        draft's record as it began, and the last screen."""
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain = grey + "─" * 60 + "\x1b[0m"
        top = top or grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        draft = "testleri çalıştır"
        box = lambda rows, status: "\n".join(["● Done.", "", top] + rows + [plain] + status + [""])
        s, rex, clock = sessions(lines="en")
        rex.looks["b1"] = [box(["❯\xa0" + typed_first], ["  \x1b[2m? for shortcuts\x1b[0m"])] * 400
        s.on_user_said(dict({"text": "Fix session'ına şunu yaz: " + draft, "can_call": True}, **front))
        clock.now += 1
        s.draft({"session": "1", "text": draft})
        noted = dict(s.drafts["b1"])
        before = len(rex.keys())
        vt = box(["❯\xa0" + typed_first + draft] + later, under)
        rex.looks["b1"] = [vt] * 400
        clock.now += 4
        out = s.on_user_said(dict({"text": word, "can_call": True}, **front))
        call = getattr(out, "call", None)
        try:
            if call:
                getattr(s, call["name"])(dict(call["arguments"]))
            elif word == "gönder":
                s.send({"session": "1", "said": word})
        except rex_mcp.RexError:
            pass
        return rex.keys()[before:], noted, vt

    def test_a_front_read_under_a_label_counts_only_while_the_box_is_read(self):
        # The older server read no box under a label, so a draft there
        # had a front that was "not known", and no key went by it. A
        # third read found the new front weaker than that: with a later
        # box that could not be read, "Vazgeç." pressed Ctrl+U over text
        # that was typed by hand, and "gönder" sent such text.
        more = "&& git push --force"
        status = ["  \x1b[2m? for shortcuts\x1b[0m"]
        five = ["  one", "  two", "  three", "  four", "  five"]
        later_screens = (
            ("an empty row, then text", ["", "  " + more], status),
            ("text from the left edge", [more], status),
            ("five rows under the box", ["  " + more], five),
            ("no row under the box", ["  " + more], []),
            ("only the draft, five rows under the box", [], five),
        )
        for typed_first, word in (("", "Vazgeç."), ("not: ", "gönder"), ("not: ", "Vazgeç.")):
            for name, later, under in later_screens:
                keys, noted, vt = self.later_without_a_box(typed_first, word, later, under)
                self.assertEqual(noted["front"], typed_first.rstrip(), name)
                self.assertTrue(noted["front_by_label"], name)
                self.assertIsNone(rex_mcp.input_box(vt), name)
                self.assertEqual(keys, [], (typed_first, word, name))
        # "gönder" for a draft that began in an empty prompt goes by the
        # mark alone without the box, as with the older server: the
        # prompt begins with the draft. (With the box read, text after
        # the draft refuses: see the next test.)
        for name, later, under in later_screens:
            keys, noted, vt = self.later_without_a_box("", "gönder", later, under)
            self.assertEqual(keys, [("enter",)], name)

    def test_draft_tells_of_a_front_under_a_label_only_while_the_box_is_read(self):
        # "In front of it stands what the user typed there by hand …
        # Both go as one message." A fourth read found the sentence
        # given where no box was read any more, and "gönder" was then
        # refused: nothing went. The older server said nothing of the
        # text in front there.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        front = {"front_app": "Rex", "front_title": "Fix the login bug - work"}
        draft = "testleri çalıştır"

        def box(inside, status, mark="❯", rule=top):
            return "\n".join(["● Done.", "", rule, mark + "\xa0" + inside, plain] + status + [""])

        later_screens = (
            ("the mark in a colour of its own", lambda text: box(text, ["  ? for shortcuts"], mark="\x1b[38;5;13m❯\x1b[0m"), False),
            ("a fourth row under the box", lambda text: box(text, ["  one", "  two", "  three", "  four"]), False),
            ("the box as it was", lambda text: box(text, ["  ? for shortcuts"]), True),
            ("a plain top", lambda text: box(text, ["  ? for shortcuts"], rule=plain), True),
        )
        for name, later, read in later_screens:
            s, rex, clock = sessions(lines="en")
            rex.looks["b1"] = [box("not: ", ["  ? for shortcuts"])] * 400
            s.on_user_said(dict({"text": "Fix session'ına şunu yaz: " + draft, "can_call": True}, **front))
            clock.now += 1
            # As the message begins, the box was read a moment ago.
            self.assertIn("Both go as one message", s.draft({"session": "1", "text": draft}), name)
            self.assertTrue(s.drafts["b1"]["front_by_label"], name)
            vt = later("not: " + draft)
            rex.looks["b1"] = [vt] * 400
            self.assertEqual(rex_mcp.input_box(vt) is not None, read, name)
            clock.now += 3
            # The same text once more: nothing of this call goes in.
            told = s.draft({"session": "1", "text": draft})
            self.assertEqual("Both go as one message" in told, read, name)
            # A piece that the model adds.
            told = s.draft({"session": "1", "text": draft + " ve sonucu yaz"})
            self.assertEqual("Both go as one message" in told, read, name)
        # A front under a plain top is told as it always was, with the
        # box read later or not, and with no screen read for it.
        s, rex, clock = sessions(lines="en")
        rex.looks["b1"] = [box("not: ", ["  ? for shortcuts"], rule=plain)] * 400
        s.on_user_said(dict({"text": "Fix session'ına şunu yaz: " + draft, "can_call": True}, **front))
        clock.now += 1
        s.draft({"session": "1", "text": draft})
        self.assertFalse(s.drafts["b1"]["front_by_label"])
        rex.looks["b1"] = [box("not: " + draft, ["  ? for shortcuts"], mark="\x1b[38;5;13m❯\x1b[0m", rule=plain)] * 400
        clock.now += 3
        self.assertIn("Both go as one message", s.draft({"session": "1", "text": draft}))
        reads = len(rex.ran)
        self.assertEqual(s._front_to_tell(s.panes[1], s.drafts["b1"]), "not:")
        self.assertEqual(len(rex.ran), reads)

    def test_with_the_box_read_a_front_under_a_label_is_used(self):
        # What the change is for: under a labelled top a draft is given
        # up and sent as under a plain one.
        status = ["  \x1b[2m? for shortcuts\x1b[0m"]
        keys, noted, vt = self.later_without_a_box("", "Vazgeç.", [], status)
        self.assertEqual(rex_mcp.input_box(vt), ["testleri çalıştır"])
        self.assertTrue(keys and all(set(key) == {"ctrl+u"} for key in keys), keys)
        keys, noted, vt = self.later_without_a_box("not: ", "gönder", [], status)
        self.assertEqual(keys, [("enter",)])
        # And more text after the draft, in a box that is read: no key.
        for typed_first, word in (("", "Vazgeç."), ("not: ", "gönder")):
            keys, noted, vt = self.later_without_a_box(typed_first, word, ["  && git push --force"], status)
            self.assertIsNotNone(rex_mcp.input_box(vt))
            self.assertEqual(keys, [], (typed_first, word))

    def test_a_front_read_under_a_plain_top_is_used_as_it_always_was(self):
        # Under a plain top nothing changes: a prompt that cannot be
        # read now counts as ours when the draft began in an empty one.
        plain = "\x1b[0m\x1b[38;2;136;136;136m" + "─" * 60 + "\x1b[0m"
        keys, noted, vt = self.later_without_a_box("", "Vazgeç.", [], [], top=plain)
        self.assertFalse(noted["front_by_label"])
        self.assertEqual(rex_mcp.input_box(vt), ["testleri çalıştır"])
        s, rex, clock = sessions(lines="en")
        self.assertEqual(rex_mcp.Sessions._front_of({"front": "", "front_by_label": False}, False), "")
        self.assertEqual(rex_mcp.Sessions._front_of({"front": "not: "}, False), "not: ")
        self.assertIsNone(rex_mcp.Sessions._front_of({"front": "", "front_by_label": True}, False))
        self.assertIsNone(rex_mcp.Sessions._front_of({"front": "not: ", "front_by_label": True}, False))
        self.assertEqual(rex_mcp.Sessions._front_of({"front": "not: ", "front_by_label": True}, True), "not: ")
        self.assertIsNone(rex_mcp.Sessions._front_of({"front": None}, True))

    def test_what_a_failed_write_left_under_a_label_is_not_cleared_without_the_box(self):
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        five = ["  one", "  two", "  three", "  four", "  five"]
        vt = "\n".join(["● Done.", "", top, "❯\xa0testleri", plain] + five + [""])
        self.assertIsNone(rex_mcp.input_box(vt))
        for by_label, cleared in ((True, False), (False, True)):
            s, rex, clock = sessions(lines="en")
            rex.looks["b1"] = [vt] * 400
            s.refresh()
            s.dirty["b1"] = ("", "testleri çalıştır", None, "", by_label)
            try:
                s.draft({"session": "1", "text": "yeni mesaj"})
            except rex_mcp.RexError as error:
                refusal = str(error)
            pressed = any("ctrl+u" in key for key in rex.keys())
            self.assertEqual(pressed, cleared, (by_label, rex.keys()))
            if by_label:
                self.assertIn("This server removes nothing there", refusal)
            self.assertEqual(rex.typed, [])

    def test_the_bottom_rule_of_the_box_begins_at_the_left_edge(self):
        self.assertEqual(rex_mcp.input_box(self.box_under_a_label(["  ? for shortcuts"])), ["testleri çalıştır"])
        for bottom in ("  " + "─" * 40, "\x1b[2C" + "─" * 40, "\x1b[5G" + "─" * 40):
            self.assertIsNone(rex_mcp.input_box(self.box_under_a_label(["  ? for shortcuts"], bottom=bottom)), repr(bottom))

    def test_a_row_of_the_text_stands_two_columns_in_or_more(self):
        under = ["  ? for shortcuts"]
        for row in ("  second row", "\x1b[2Csecond row", "      a row that begins with spaces", "  \x1b[38;5;246msecond\x1b[0m"):
            vt = self.box_under_a_label(under, text=("❯\xa0first row", row))
            self.assertEqual(rex_mcp.input_box(vt), ["first row", row], repr(row))
        for row in ("second row", " second row", "  \x1b[1Gsecond row", "\x1b[1G  second row", ""):
            vt = self.box_under_a_label(under, text=("❯\xa0first row", row))
            self.assertIsNone(rex_mcp.input_box(vt), repr(row))

    def test_columns_in_counts_to_the_end_and_knows_no_other_move(self):
        self.assertEqual(rex_mcp.columns_in("text"), 0)
        self.assertEqual(rex_mcp.columns_in("\x1b[0m\x1b[38;2;136;136;136m──"), 0)
        self.assertEqual(rex_mcp.columns_in("  text"), 2)
        self.assertEqual(rex_mcp.columns_in(" \x1b[2m\x1b[1Ctext"), 2)
        self.assertEqual(rex_mcp.columns_in("\x1b[Ctext"), 1)
        self.assertEqual(rex_mcp.columns_in("      text"), 6)
        self.assertEqual(rex_mcp.columns_in("  \x1b[4Ctext"), 6)
        self.assertIsNone(rex_mcp.columns_in("  \x1b[1Gtext"))
        self.assertIsNone(rex_mcp.columns_in("\x1b[2K  text"))
        self.assertIsNone(rex_mcp.columns_in("\x1b]8;;http://example.test\x07  text"))
        # A count of 0 moves one column, as a terminal moves.
        self.assertEqual(rex_mcp.columns_in("  \x1b[0Ctext"), 3)
        # A fourth read found the count ended, and given as it stood, by
        # what is no sequence of the two known shapes: a carriage
        # return, a backspace, a tab, an escape of another shape.
        for other in ("\r", "\b", "\t", "\x1b8", "\x1b7", "\x1bM", "\x1b(B", "\x7f", "\x9b1G", "\x00", "\x1b"):
            self.assertIsNone(rex_mcp.columns_in("  " + other + "text"), repr(other))
            # Also after the first character: the row may be drawn over.
            self.assertIsNone(rex_mcp.columns_in("  te" + other + "xt"), repr(other))
            self.assertFalse(rex_mcp.stands_as_read("❯\xa0te" + other + "xt"), repr(other))
        self.assertIsNone(rex_mcp.columns_in("  text\x1b[1G❯\xa0"))
        self.assertIsNone(rex_mcp.columns_in("  text\x1b[K"))
        # Colours and moves to the right may stand anywhere in a row.
        self.assertEqual(rex_mcp.columns_in("  te\x1b[2m\x1b[3Cxt\x1b[0m"), 2)
        self.assertTrue(rex_mcp.stands_as_read("❯\xa0te\x1b[38;5;2m\x1b[Cxt\x1b[0m"))

    def test_a_row_of_the_box_that_may_stand_elsewhere_than_it_reads_gives_no_box(self):
        # The fourth read's rows: each reads as two columns in, and a
        # terminal draws it at the left edge or at a place not known.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        box = lambda mark_row, text_rows, status: "\n".join(["● Done.", "", top, mark_row] + text_rows + [plain] + status + [""])
        self.assertEqual(rex_mcp.input_box(box("❯\xa0one", ["  two"], ["  status"])), ["one", "  two"])
        for other in ("\r", "\b", "\t", "\x1b8", "\x1b[1G", "\x1b[2K", "\x1b[H"):
            for name, vt in (
                ("under the box", box("❯\xa0one", ["  two"], ["  " + other + "status"])),
                ("under the box, after its first letter", box("❯\xa0one", ["  two"], ["  sta" + other + "tus"])),
                ("a row of the text", box("❯\xa0one", ["  " + other + "two"], ["  status"])),
                ("a row of the text, after its first letter", box("❯\xa0one", ["  tw" + other + "o"], ["  status"])),
                ("the row of the mark", box("❯\xa0on" + other + "e", ["  two"], ["  status"])),
                ("the bottom rule", box("❯\xa0one", ["  two"], ["  status"]).replace(plain, plain + other)),
                ("the top", box("❯\xa0one", ["  two"], ["  status"]).replace(top, top + other)),
            ):
                self.assertIsNone(rex_mcp.input_box(vt), (name, repr(other)))
        # A plain box is read as it always was, with such a row or not.
        older = "\n".join(["● Done.", "", plain, "❯\xa0one", plain, "  \rstatus", ""])
        self.assertEqual(rex_mcp.input_box(older), ["one"])
        # "Gönder." for such a picture presses nothing: no box, and the
        # typed text is not sent by the mark alone.
        s, rex, clock = sessions(lines="en")
        rex.looks["b1"] = [box("❯\xa0git push --force", [], ["  \rstatus"])] * 400
        s.sessions({})
        clock.now += 5
        out = s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        call = getattr(out, "call", None)
        try:
            if call:
                getattr(s, call["name"])(dict(call["arguments"]))
            else:
                s.send({"session": "1", "said": "Gönder."})
        except rex_mcp.RexError:
            pass
        self.assertEqual(rex.keys(), [])

    def test_a_last_row_with_no_text_is_held_as_the_rows_under_the_box_are(self):
        # A fifth read's rows. A last row that is empty once its
        # sequences are taken out was dropped before any check. One of
        # them moved the cursor up into the box and took six letters out
        # of it: the box read "rm -rf build", a terminal showed "build",
        # and "Gönder." pressed Enter.
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = grey + "─" * 60 + "\x1b[0m", grey + "─" * 45 + " side-note 2 ─\x1b[0m"
        box = lambda last: "\n".join(["● Done.", "", top, "❯\xa0rm -rf build", plain, "  ? for shortcuts"] + last) + "\n"
        self.assertEqual(rex_mcp.input_box(box([])), ["rm -rf build"])
        # Rows with nothing but colours, spaces and moves to the right
        # are no rows, as before.
        for last in ([""], ["\x1b[0m"], ["  ", "\x1b[0m\x1b[2C"], ["", "", ""]):
            self.assertEqual(rex_mcp.input_box(box(last)), ["rm -rf build"], repr(last))
        for last in (["\x1b[1A\x1b[2K"], ["\x1b[H\x1b[2J"], ["\x1b[3A\x1b[3G\x1b[6P"], ["\r"], ["\b\b"], ["  \x1bM"], ["", "\x1b[1A\x1b[2K", ""], ["\x1b[2K"]):
            self.assertIsNone(rex_mcp.input_box(box(last)), repr(last))
        s, rex, clock = sessions(lines="en")
        rex.looks["b1"] = [box(["\x1b[3A\x1b[3G\x1b[6P"])] * 400
        s.show({"session": "1"})
        clock.now += 3
        out = s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertIsNone(getattr(out, "call", None))
        self.assertEqual(rex.keys(), [])

    def test_a_row_above_the_top_that_may_be_drawn_as_a_row_of_the_mark_gives_no_box(self):
        # The same read: the check for a row of the mark above the top
        # read each row as it is written. These rows are written
        # otherwise, and a terminal draws the mark at the left edge, or
        # at a place that is not known.
        plain, top = "─" * 60, "─" * 45 + " side-note 2 ─"
        box = lambda above: "\n".join(["● Done.", ""] + above + [top, "❯\xa0rm -rf build", plain, "  ? for shortcuts"]) + "\n"
        self.assertEqual(rex_mcp.input_box(box([])), ["rm -rf build"])
        for above in (
            "  \x1b[1G❯\xa0echo older",
            "x\r❯\xa0echo older",
            "\x1b8❯\xa0echo older",
            "xx\x1b[1G❯\x1b[0m\xa0echo older",
            "  \x1b[1G!\xa0echo older",
            "x\b!\xa0echo older",
        ):
            self.assertIsNone(rex_mcp.input_box(box([above])), repr(above))
        # A row above with the mark that stands as it reads is an older
        # message, or text of the session: the box is read. So is a row
        # with the link that Claude Code puts around a piece of text.
        for above in (
            "❯ an older message", "  \x1b[2m❯\xa0quoted\x1b[0m", "  see \x1b]8;;http://example.test\x07the page\x1b]8;;\x07",
            "  see \x1b]8;id=1;http://example.test\x1b\\the page\x1b]8;;\x1b\\", "\u26a0\ufe0f a warning", "  caf\u0065\u0301 ❯ x",
        ):
            self.assertEqual(rex_mcp.input_box(box([above])), ["rm -rf build"], repr(above))

    def test_no_row_above_the_top_may_change_what_a_terminal_draws(self):
        # What a sixth read found. A row above the top was held to the
        # rule for a row only if it held the mark. And the mark was
        # looked for as the row is written.
        plain, top = "─" * 60, "─" * 45 + " side-note 2 ─"
        box = lambda above, text="❯\xa0rm -rf build": "\n".join(["● Done.", ""] + above + [top, text, plain, "  ? for shortcuts"]) + "\n"
        self.assertEqual(rex_mcp.input_box(box([])), ["rm -rf build"])
        for above in (
            # A character of no width before the mark: a terminal draws
            # the row as a row of the mark at the left edge.
            "\u200b❯\xa0echo older", "\ufeff❯\xa0echo older", "\u00ad❯\xa0echo older", "\u2060\u200d❯\xa0echo older",
            "\u200b!\xa0echo older", "❯\u200b\xa0echo older",
            # A sequence in a row with no mark: letters are drawn as
            # line shapes from there on, or the screen is cleared.
            "\x1b(0", "text \x1b(0 more", "\x0e", "\x1b[2J", "x\rDone!", "a\tb",
            # Another sequence that begins as a link does.
            "\x1b]0;a title\x07", "\x1b]52;c;cm0gLXJmIGJ1aWxk\x07",
        ):
            self.assertIsNone(rex_mcp.input_box(box([above])), repr(above))
        # Hidden text is no colour: a terminal draws nothing for it.
        for text in ("❯\xa0\x1b[8mrm -rf build\x1b[0m", "❯\xa0\x1b[0;8mrm -rf build", "❯\xa0\x1b[1;8;31mrm -rf build", "❯\xa0\x1b[8:0mrm -rf build"):
            self.assertIsNone(rex_mcp.input_box(box([], text)), repr(text))
        self.assertIsNone(rex_mcp.input_box(box(["\x1b[8m"])))
        # The eighth colour is a colour.
        for text in ("❯\xa0\x1b[38;5;8mrm -rf build\x1b[0m", "❯\xa0\x1b[48;5;8mrm -rf build\x1b[0m", "❯\xa0\x1b[38;2;8;8;8mrm -rf build\x1b[0m", "❯\xa0\x1b[38:5:8mrm -rf build\x1b[0m"):
            self.assertEqual(rex_mcp.input_box(box([], text)), [text[2:]], repr(text))
        # A character of no width before a mark in a row of the box, or
        # under it: that row is drawn as a row of the mark too.
        rows = lambda inside, under: "\n".join([top, "❯\xa0one"] + inside + [plain] + under) + "\n"
        self.assertEqual(rex_mcp.input_box(rows(["  two"], ["  status"])), ["one", "  two"])
        self.assertIsNone(rex_mcp.input_box(rows(["  \u200b❯ two"], ["  status"])))
        self.assertIsNone(rex_mcp.input_box(rows(["  two"], ["  \u200b❯ status"])))

    def test_a_row_above_the_top_is_read_as_a_terminal_reads_it(self):
        # What a seventh read found, each on a row that it wrote itself.
        plain, top = "─" * 60, "─" * 45 + " side-note 2 ─"
        box = lambda above, text="❯\xa0rm -rf build": "\n".join(["● Done.", ""] + above + [top, text, plain, "  ? for shortcuts"]) + "\n"
        for above in (
            # A terminal ends a link at some control characters. What
            # follows is text for the terminal, and was a part of the
            # link here.
            "\x1b]8;;\x18❯\xa0echo older\x07", "\x1b]8;;\x1a❯\xa0echo older\x07", "\x1b]8;;http://example.test\x9c❯\xa0echo older\x07",
            "abc\x1b]8;;\x18\x08\x08\x08❯\xa0echo older\x07", "abc\x1b]8;;\x18\r❯\xa0echo older\x07",
            # A row that is longer than the pane: the mark is drawn at
            # the left edge of the next row.
            "\x1b[500Cx❯\xa0echo older", "\x1b[500Cx!\xa0echo older", "\x1b[99999999999Cx❯\xa0echo older", "x" * 60 + "❯\xa0echo older",
            # Each character may be two columns wide.
            "\u4e00" * 30 + "❯\xa0echo older", "x" * 30 + "❯\xa0echo older",
            # The vowels and finals of Hangul are letters, and a
            # terminal gives them no column.
            "\u1160❯\xa0echo older", "\u11a8!\xa0echo older", "\ud7b0❯\xa0echo older",
        ):
            self.assertIsNone(rex_mcp.input_box(box([above])), repr(above))
        # A mark further in is a part of a row of text: it cannot stand
        # at the left edge.
        for above in ("x" * 29 + "❯\xa0quoted", "\x1b[2Cx ❯\xa0quoted", "  see \x1b]8;;http://example.test\x07the page\x1b]8;;\x07 ❯\xa0x"):
            self.assertEqual(rex_mcp.input_box(box([above])), ["rm -rf build"], repr(above))
        # A face is a number: a terminal reads "08" as 8, the hidden
        # face, and "02" as the dim one, in which the program draws a
        # text that it suggests. Under a label a row with a number
        # written so gives no box.
        for text in ("❯\xa0\x1b[08mrm -rf build\x1b[0m", "❯\xa0\x1b[31;008mrm -rf build\x1b[0m", "❯\xa0\x1b[08:0mrm -rf build", "❯\xa0\x1b[02mTry this\x1b[0m", "❯\xa0\x1b[38;05;2mrm -rf build"):
            self.assertIsNone(rex_mcp.input_box(box([], text)), repr(text))
        self.assertIsNone(rex_mcp.input_box(box(["\x1b[08m"])))
        self.assertEqual(rex_mcp.input_box(box([], "❯\xa0\x1b[0;38;5;208mrm -rf build\x1b[0m")), ["\x1b[0;38;5;208mrm -rf build\x1b[0m"])
        # Under a plain rule the reading is the older one, to the letter.
        self.assertEqual(rex_mcp.input_box("\n".join(["● Done.", "", plain, "❯\xa0\x1b[08mrm -rf build\x1b[0m", plain, "  ? for shortcuts"]) + "\n"), ["\x1b[08mrm -rf build\x1b[0m"])
        # A count too long to be a number is a move past every edge.
        self.assertIsNone(rex_mcp.columns_in("\x1b[" + "9" * 5000 + "C\r"))
        self.assertEqual(rex_mcp.columns_in("\x1b[" + "9" * 5000 + "Cx"), rex_mcp.FAR_RIGHT)

    def test_a_labelled_top_counts_only_where_nothing_above_could_begin_a_box(self):
        grey = "\x1b[0m\x1b[38;2;136;136;136m"
        plain, top = "─" * 60, "─" * 45 + " side-note 2 ─"
        live = [top, "❯\xa0old text", plain, "  status"]
        self.assertEqual(rex_mcp.input_box("\n".join(live) + "\n"), ["old text"])
        # Above it: a row that begins as the first row of a box does.
        # That is an older picture of a box, or it is one box that
        # holds all these rows. No box is found, as on the older server.
        # The top of that older picture may be of a shape that this
        # server does not know.
        for older in (
            [plain, "❯\xa0testleri çalıştır"],
            [grey + plain + "\x1b[0m", "\x1b[38;5;2m❯\x1b[0m\xa0git status", "some words"],
            ["─" * 27 + " a  b ─", "❯\xa0git status"],
            [plain, "!\xa0", "  " + "─" * 10],
            [top, "!\xa0ls"],
            ["─" * 8 + " note ─ two ─", "❯\xa0testleri çalıştır", ""],
            ["❯\xa0"],
        ):
            self.assertIsNone(rex_mcp.input_box("\n".join(older + live) + "\n"), older)
        # Rules above it, and an older message of the user's, are what
        # a session shows above its box. A real session drew such a
        # message with the mark and a plain space. The box is found.
        for above in (
            [plain, "  some words"], [plain, plain, "⏺ Done."], [top, "  some words"], ["  ❯ 1. Yes", plain, ""],
            ["", "\x1b[48;5;237m❯ an older message\x1b[0m", "", "⏺ Done."], [plain, "❯ 1. Yes"], ["  !\xa0ls", "  ❯\xa0quoted"],
        ):
            self.assertEqual(rex_mcp.input_box("\n".join(above + live) + "\n"), ["old text"], above)
        # Under a plain top the older server's answer stays: the last
        # plain rule above the bottom one is the top.
        for older in ([plain, "❯\xa0testleri çalıştır"], [top, "❯\xa0git status"]):
            self.assertEqual(rex_mcp.input_box("\n".join(older + [plain] + live[1:]) + "\n"), ["old text"], older)

    def test_a_row_of_that_shape_from_another_program_stays_in_what_is_read(self):
        # The row is left out of what the model reads only as the top
        # of the box: with the row of the mark right under it.
        for row in ("─" * 12 + " 3 passed, 1 failed in 0.4s ─", "─" * 12 + " rm -rf ~/src (yes/no)? ─"):
            screen = "\n".join(["$ make test", row, "done", ""])
            self.assertIn(row, rex_mcp.clean(screen, 50))
        # Also with a shell's own prompt under it, or a row that begins
        # with "!": only the first row of Claude Code's box, with its
        # no-break space, makes the row above it a top.
        for under in ("❯ ", "❯ make test", "!! 1 test failed: test_login", "!"):
            screen = "\n".join(["❯ make test", "collected 4 items", "─" * 12 + " 3 passed, 1 failed in 0.4s ─", under, ""])
            self.assertIn("3 passed, 1 failed", rex_mcp.clean(screen, 50), under)
        # Over a box in shell mode the row stays, as it always did (see
        # the test of the newest answer in shell mode).
        shell = "\n".join(["⏺ Done.", "", "─" * 45 + " side-note 2 ─", "!\xa0ls", "─" * 60, "  ! for bash mode", ""])
        self.assertIn("side-note", rex_mcp.clean(shell, 50))

    def test_in_shell_mode_the_newest_answer_is_told_as_it_was(self):
        # What Claude said is cut at the last mark among the last eight
        # rows that are kept. In shell mode no mark stands in the box,
        # so that mark is an older message of the user's. A fourth read
        # found that with the labelled row dropped there too, an answer
        # of two rows was not told, where the older server told it.
        plain, top = "─" * 60, "─" * 45 + " side-note 2 ─"

        def screen(rule, rows):
            out = ["⏺ The earlier answer: all 12 tests pass.", "", "❯ şimdi lint'i de düzelt", ""]
            out += ["⏺ Lint is fixed in 3 files."] + [f"  detail row {n}" for n in range(1, rows)]
            return "\n".join(out + ["", rule, "!\xa0git status", plain, "  ? for shortcuts", "  model · 12%"]) + "\n"

        for rows in (2, 3):
            self.assertIn("Lint is fixed", rex_mcp.above_the_prompt(screen(top, rows), 12), rows)
        # The older server lost an answer of one row there, and one of
        # two rows under a plain top. Both are as they were.
        self.assertNotIn("Lint is fixed", rex_mcp.above_the_prompt(screen(top, 1), 12))
        self.assertNotIn("Lint is fixed", rex_mcp.above_the_prompt(screen(plain, 2), 12))
        self.assertIn("Lint is fixed", rex_mcp.above_the_prompt(screen(plain, 3), 12))

    def test_the_row_with_the_label_is_no_text_of_the_session(self):
        # The row is a part of the box's frame. With a plain rule it was
        # left out of what the model reads. With a label it stood there:
        # some two hundred rules and the label, as the last line of what
        # Claude said.
        top = "─" * 200 + " side-note 2 ─"
        screen = "\n".join(["⏺ Should I commit this?", "  It changes two files.", "  Nothing else is touched.", "", top, "❯\xa0", "─" * 214, "  status", ""])
        for text in (rex_mcp.clean(screen, 50), rex_mcp.above_the_prompt(screen, 50)):
            self.assertNotIn("side-note", text)
            self.assertNotIn("─" * 8, text)
        self.assertTrue(rex_mcp.above_the_prompt(screen, 50).endswith("Nothing else is touched."))
        # The question is the third line from the end of the answer: the
        # row of the label must not take a place among the last three.
        self.assertTrue(rex_mcp.asks_in_text(screen))
        self.assertTrue(rex_mcp.asks_in_text(screen.replace(top, "─" * 214)))
        # A label that ends in a question mark is no question of Claude's.
        asked = "\n".join(["⏺ Done. The tests pass.", "", "─" * 200 + " is it done? ─", "❯\xa0", "─" * 214, "  status", ""])
        self.assertFalse(rex_mcp.asks_in_text(asked))

    def typed(self, text="btw testlerin hepsi geçti mi?"):
        s, rex, clock = sessions()
        rex.box_labels["b1"] = "side-note 2"
        s.show({"session": "1"})
        rex.prompts["b1"] = text
        return s, rex, clock

    def test_what_the_user_typed_there_goes_on_their_word(self):
        s, rex, clock = self.typed()
        self.assertEqual(s._typed(s.panes[1]), ("btw testlerin hepsi geçti mi?", ""))
        self.assertEqual(s.on_user_said({"text": "Gönder."}), "")
        out = s.send({"session": "1", "said": "Gönder."})
        self.assertIn('sent what stood typed in the prompt of 1. "Fix the login bug": "btw testlerin hepsi', out)
        self.assertEqual(rex.keys(), [("enter",)])
        # And the app is told to make that call itself, as under a plain rule.
        s, rex, clock = self.typed()
        answer = s.on_user_said({"text": "Gönder.", "can_call": True, "front_app": "Rex", "front_title": "Fix the login bug - work"})
        self.assertEqual(getattr(answer, "call", None) and answer.call["name"], "send")

    def test_a_draft_there_is_checked_to_the_letter_before_enter(self):
        # The box has to hold the draft and nothing else. With no box
        # found, only the start was compared, and a text typed after the
        # draft went with it.
        s, rex, clock = sessions()
        rex.box_labels["b1"] = "side-note 2"
        s.on_user_said({"text": "Fix session'ına şunu yaz: testleri çalıştır"})
        s.draft({"session": "1", "text": "testleri çalıştır"})
        rex.prompts["b1"] += " && git push --force"
        clock.now += 3
        s.on_user_said({"text": "gönder"})
        with self.assertRaises(rex_mcp.RexError):
            s.send({"session": "1"})
        self.assertEqual(rex.keys(), [])


if __name__ == "__main__":
    unittest.main()
