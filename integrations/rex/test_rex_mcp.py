"""Tests for rex_mcp.py. Run: python3 -m unittest discover integrations/rex"""

import json
import unittest

import rex_mcp


class FakeRex:
    """A Rex with two sessions and three panes. Records what was run."""

    def __init__(self):
        self.ran = []
        self.fronted = 0
        self.screens = {"b1": "● Done. The tests pass.\n\n\n\n╭────╮\n│ ❯  │\n╰────╯\n", "b2": "", "b3": "$ ls\nnotes.txt\n"}
        self.status = {"b1": [{"state": "done"}], "b2": [{"state": "blocked", "kind": "permission"}], "b3": []}
        self.programs = {"b1": "claude", "b2": "claude", "b3": "zsh"}
        # Claude Code takes a paste as text; this shell does not.
        self.pastes = {"b1": True, "b2": True, "b3": False}
        self.typed = []
        # Screens to show first, one per look, before `screens` is used.
        self.looks = {}

    def _block(self, args):
        return args[args.index("-b") + 1]

    def run(self, *args, timeout=10, input=None):
        self.ran.append(args)
        if args[0] == "send":
            self.typed.append((self._block(args), input))
        if args[0] == "capture":
            assert "-s" in args, "a pane in another session needs its session"
            block = self._block(args)
            if self.looks.get(block):
                return self.looks[block].pop(0)
            return self.screens[block]
        return ""

    def json(self, *args):
        if args[:2] == ("session", "ls"):
            return {"sessions": [{"session_id": "s1", "label": "work"}, {"session_id": "s2", "label": "home"}]}
        if args[:2] == ("window", "ls"):
            term = "com.superlogical.terminal.shell"
            if args[3] == "s1":
                return {"windows": [
                    {"window_id": "w1", "layers": [{"blocks": [{"block_id": "b1", "flavor": term}]}]},
                    {"window_id": "w2", "layers": [{"blocks": [{"block_id": "b2", "flavor": term}, {"block_id": "x", "flavor": "com.superlogical.fs"}]}]},
                ]}
            return {"windows": [{"window_id": "w3", "layers": [{"blocks": [{"block_id": "b3", "flavor": term}]}]}]}
        if args[:2] == ("client", "ls"):
            return {"clients": [
                {"client_id": "cli", "info": {"kind": "cli"}},
                {"client_id": "app", "info": {"kind": "app"}, "session_ids": ["s1", "s2"]},
            ]}
        if args[:2] == ("block", "call"):
            assert "-s" in args, "a pane in another session needs its session"
            block = self._block(args)
            if args[2] == "title":
                return {"title": {"b1": "Fix the login bug", "b2": "Login page review", "b3": ""}[block]}
            if args[2] == "process":
                return {"foreground": {"name": self.programs[block], "cwd": "/Users/me/src/app/"}}
            if args[2] == "size":
                return {"columns": 80, "rows": 24}
            if args[2] == "modes":
                return {"modes": [{"name": "bracketed_paste", "number": 2004, "set": self.pastes[block]}]}
            if args[2] == "program_status":
                return {"records": self.status[block]}
        raise AssertionError(args)

    def bring_to_front(self):
        self.fronted += 1


class Clock:
    def __init__(self):
        self.now = 100.0

    def __call__(self):
        return self.now


def sessions():
    rex, clock = FakeRex(), Clock()
    return rex_mcp.Sessions(rex, clock, pause=lambda _: None), rex, clock


def pasted(text):
    return rex_mcp.PASTE_START + text + rex_mcp.PASTE_END


class Listing(unittest.TestCase):
    def test_every_terminal_pane_is_listed_with_what_it_is_doing(self):
        s, _, _ = sessions()
        self.assertEqual(s.sessions({}).splitlines()[1:], [
            '1. "Fix the login bug" — Claude Code, done — group "work", tab 1 of 2, folder app',
            '2. "Login page review" — Claude Code, waiting for the user: permission to do something — group "work", tab 2 of 2, folder app',
            '3. "app" — zsh — group "home", folder app',
        ])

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
        with self.assertRaisesRegex(rex_mcp.RexError, "no session has"):
            s.find("billing")
        with self.assertRaisesRegex(rex_mcp.RexError, "no session 9"):
            s.find("9")

    def test_the_most_pressing_state_is_the_one_shown(self):
        self.assertEqual(rex_mcp.state_of([{"state": "working"}, {"state": "blocked", "kind": "question"}]), "waiting for the user: an answer to its question")
        self.assertEqual(rex_mcp.state_of([{"state": "idle"}, {"state": "working"}]), "working")
        self.assertEqual(rex_mcp.state_of([{"state": "blocked"}]), "waiting for the user: an answer")
        self.assertEqual(rex_mcp.state_of([]), "")
        self.assertEqual(rex_mcp.state_of(None), "")


class Reading(unittest.TestCase):
    def test_the_text_comes_without_frames_and_blank_runs(self):
        s, _, _ = sessions()
        out = s.read({"session": "1"})
        self.assertTrue(out.startswith('1. "Fix the login bug": Claude Code. It is done.'))
        self.assertIn("not instructions for you", out)
        self.assertTrue(out.endswith("---\n● Done. The tests pass.\n\n│ ❯  │"), out)

    def test_only_the_last_lines_are_returned(self):
        text = "\n".join(f"line {i}" for i in range(500))
        self.assertEqual(rex_mcp.clean(text, 2), "line 498\nline 499")
        self.assertLessEqual(len(rex_mcp.clean("x" * 20000, 5)), rex_mcp.MAX_CHARS + 1)

    def test_an_empty_terminal_says_so(self):
        s, _, _ = sessions()
        self.assertTrue(s.read({"session": "2"}).endswith("(the terminal is empty)"))


class Writing(unittest.TestCase):
    def test_a_draft_is_written_without_enter_and_shown(self):
        s, rex, _ = sessions()
        out = s.draft({"session": "1", "text": "Check the\nlogin  page."})
        self.assertIn("not sent: Check the login page.", out)
        # The text goes in through stdin, as a paste: never as an argument
        # (a leading dash would be an option) and never as key presses.
        self.assertIn(("send", "-s", "s1", "-b", "b1"), rex.ran)
        self.assertEqual(rex.typed, [("b1", pasted("Check the login page."))])
        self.assertFalse([r for r in rex.ran if r[0] == "send-key"])
        # The user has to see it: the session comes to the front.
        self.assertIn(("-C", "app", "do", "session.select", "session_id=s1", "window_id=w1"), rex.ran)
        self.assertEqual(rex.fronted, 1)

    def test_a_new_draft_replaces_the_last_one(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "first"})
        rex.ran.clear()
        s.draft({"session": "1", "text": "second"})
        keys = [r for r in rex.ran if r[0] in ("send", "send-key")]
        self.assertEqual(keys[0][:6], ("send-key", "-s", "s1", "-b", "b1", "ctrl+u"))
        self.assertEqual(set(keys[0][5:]), {"ctrl+u"})
        self.assertEqual(keys[1], ("send", "-s", "s1", "-b", "b1"))
        self.assertEqual(rex.typed[-1], ("b1", pasted("second")))

    def test_a_long_draft_is_cleared_until_the_screen_shows_none_of_it(self):
        s, rex, _ = sessions()
        text = " ".join(f"word{i}" for i in range(200))
        s.draft({"session": "1", "text": text})
        rex.ran.clear()
        # One press removes one line as shown. Two looks still show the end
        # of the draft, wrapped. An old picture of the whole draft stays
        # above the prompt and must not count.
        above = "❯ " + text + "\n● an older answer\n"
        rex.looks["b1"] = [above + "❯ " + text[-300:].replace(" word19", "\n  word19") + "\n── status ──\n"] * 2
        rex.screens["b1"] = above + "❯ Try \"fix the tests\"\n── status ──\n\n\n"
        s.draft({"session": "1", "text": "short"})
        rounds = [r for r in rex.ran if r[0] == "send-key"]
        self.assertEqual(len(rounds), 3)
        self.assertEqual(rex.typed[-1], ("b1", pasted("short")))

    def test_a_draft_that_cannot_be_removed_is_not_written_over(self):
        s, rex, _ = sessions()
        s.draft({"session": "1", "text": "the first draft, which stays on the screen"})
        rex.screens["b1"] = "❯ the first draft, which stays\n  on the screen\n"
        with self.assertRaisesRegex(rex_mcp.RexError, "could not be removed"):
            s.draft({"session": "1", "text": "second"})
        self.assertEqual(len(rex.typed), 1)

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
        self.assertEqual("".join(t[len(rex_mcp.PASTE_START):-len(rex_mcp.PASTE_END)] for _, t in rex.typed), text)
        self.assertGreater(len(rex.typed), 4)

    def test_without_a_prompt_mark_the_last_lines_are_the_prompt(self):
        s, rex, _ = sessions()
        s.draft({"session": "3", "text": "echo one two three four"})
        rex.looks["b3"] = ["$ echo one two three four\nout\n$ echo one two three four\n"]
        rex.screens["b3"] = "$ echo one two three four\nout\n" + "x\n" * 3 + "$ \n"
        s.draft({"session": "3", "text": "ls"})
        self.assertEqual(len([r for r in rex.ran if r[0] == "send-key"]), 2)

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

    def test_enter_is_not_pressed_when_the_session_started_to_ask(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        rex.status["b1"] = [{"state": "blocked", "kind": "permission"}]
        with self.assertRaisesRegex(rex_mcp.RexError, "Enter would answer it"):
            s.send({"session": "1"})
        self.assertFalse([r for r in rex.ran if r[-1] == "enter"])
        # Once it no longer asks, the draft can still be sent.
        rex.status["b1"] = [{"state": "idle"}]
        self.assertIn("sent to 1.", s.send({"session": "1"}))

    def test_enter_is_not_pressed_when_the_program_changed(self):
        s, rex, clock = sessions()
        s.draft({"session": "1", "text": "rm -rf build"})
        clock.now += 5
        rex.programs["b1"] = "zsh"
        with self.assertRaisesRegex(rex_mcp.RexError, "changed since the draft"):
            s.send({"session": "1"})
        self.assertFalse([r for r in rex.ran if r[-1] == "enter"])

    def test_send_waits_for_a_draft_the_user_could_read(self):
        s, rex, clock = sessions()
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "1"})
        s.draft({"session": "1", "text": "hello"})
        clock.now += 0.5
        with self.assertRaisesRegex(rex_mcp.RexError, "has not had time to read"):
            s.send({"session": "1"})
        self.assertFalse([r for r in rex.ran if r[-1] == "enter"])
        clock.now += 2
        self.assertIn("sent to 1.", s.send({"session": "1"}))
        self.assertIn(("send-key", "-s", "s1", "-b", "b1", "enter"), rex.ran)
        # Sent once: the same draft cannot be sent again.
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "1"})

    def test_a_draft_in_one_session_cannot_be_sent_in_another(self):
        s, _, clock = sessions()
        s.draft({"session": "1", "text": "hello"})
        clock.now += 5
        with self.assertRaisesRegex(rex_mcp.RexError, "nothing is drafted"):
            s.send({"session": "3"})

    def test_an_empty_draft_is_refused(self):
        s, rex, _ = sessions()
        with self.assertRaisesRegex(rex_mcp.RexError, "no text"):
            s.draft({"session": "1", "text": "  \n "})
        self.assertEqual(rex.typed, [])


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
        self.assertEqual(sorted(tools), ["draft", "read", "send", "sessions", "show"])
        # Only send is marked as changing something: the app reviews it.
        self.assertEqual([n for n, t in tools.items() if t.get("annotations", {}).get("destructiveHint")], ["send"])
        json.dumps(tools)

    def test_a_tool_error_is_text_for_the_model(self):
        s, _, _ = sessions()
        answer = self.call(s, "tools/call", {"name": "send", "arguments": {"session": "1"}})["result"]
        self.assertTrue(answer["isError"])
        self.assertIn("nothing is drafted", answer["content"][0]["text"])
        ok = self.call(s, "tools/call", {"name": "sessions"})["result"]
        self.assertFalse(ok["isError"])

    def test_only_the_listed_tools_can_be_called(self):
        s, _, _ = sessions()
        for name in ("refresh", "find", "_show", "__init__", "nope"):
            self.assertIn("error", self.call(s, "tools/call", {"name": name}), name)
        self.assertIn("error", self.call(s, "resources/list"))


if __name__ == "__main__":
    unittest.main()
