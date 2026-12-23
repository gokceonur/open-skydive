#!/usr/bin/env python3
"""A stand-in for the `rex` command, for trying rex_mcp.py without Rex.

Point REX_BIN at this file. It answers the commands rex_mcp.py runs with a
fixed set of four sessions, and changes nothing anywhere. With FAKE_REX_LOG
set, every command that would change something is added to that file. With
FAKE_REX_STATE set, what is typed into each prompt is kept in that file and
shown on the session's screen, as a terminal would. A session that was sent
a message, or whose question was answered, then works for FAKE_REX_WORK
seconds (6 if unset) and finishes with a made-up answer. Escape stops a
session that is at work, as it does in Claude Code: it is at rest at once,
and what is typed in its prompt stays. With FAKE_REX_ASKS=plan the session
that asks something asks whether to go on with a plan, in place of asking
for a permission: Escape refuses the plan there. With FAKE_REX_ASKS=several
it asks a question that takes several choices: a digit ticks a box, the
arrow keys move the mark, and Enter on "Submit" hands the answer in. With
FAKE_REX_ASKS=two it asks two questions in one and then shows the answers.
"""

import datetime
import json
import os
import sys
import time

TERMINAL = "com.superlogical.terminal.shell"

# block: (session, group, window, title, program, folder, records, screen)
PANES = {
    "b1": ("s1", "shop-app", "w1", "Login hatasını düzelt", "claude", "shop-app", [{"state": "done"}],
           "❯ SHOP-42 Login yenileme epic'indeki login sayfası hatasını düzelt\n\n"
           "● Hatayı buldum ve düzelttim. Sorun src/auth/session.ts dosyasındaydı: token süresi dolunca\n"
           "  kullanıcı login sayfasına yönlendirilmiyordu, boş bir sayfa görüyordu.\n\n"
           "  Yaptıklarım:\n"
           "  - refreshToken() artık 401 dönünce kullanıcıyı /login adresine yönlendiriyor\n"
           "  - Bunun için iki yeni test ekledim\n"
           "  - Bütün testler geçiyor: 48 passed\n\n"
           "  Henüz commit etmedim. Commit edip PR açmamı ister misin?\n\n"),
    "b2": ("s1", "shop-app", "w2", "Ödeme sayfası tasarımı", "claude", "shop-app", [{"state": "working"}],
           "❯ SHOP-57 Ödeme sayfası tasarımı epic'i için ödeme sayfasının mobil görünümünü incele\n\n● Dosyaları okuyorum…\n  Read(src/pages/Checkout.tsx)\n"),
    "b3": ("s2", "araştırma", "w3", "API rate limit araştırması", "claude", "notes",
           [{"state": "blocked", "kind": "permission", "msg": "approve Bash: curl -s https://api.example.com/limits", "updated_at": "2020-01-01T00:00:00+00:00"}],
           "● Bash(curl -s https://api.example.com/limits)\n\n" + "─" * 80 + "\n"
           " Bash command\n\n   curl -s https://api.example.com/limits\n\n"
           " Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and don't ask again for curl commands\n   3. No\n"),
    "b4": ("s2", "araştırma", "w4", "", "zsh", "notes", [], "notes % ls\nlimits.md  todo.md\n"),
}
GROUPS = {"s1": "shop-app", "s2": "araştırma"}

# Claude Code asks whether to go on with its plan: the plan, and the question.
PLAN = (
    "● Plan hazır.\n\n" + "─" * 80 + "\n"
    " Rate limit notlarını güncelle\n\n"
    " Değişiklik\n"
    " - limits.md dosyasına yeni limitleri ekle: dakikada 60 istek, günde 5000 istek.\n"
    " - todo.md dosyasındaki eski limit satırını sil.\n\n"
    " Verification\n"
    " - limits.md dosyasında iki yeni satır olmalı.\n"
)
PLAN_QUESTION = (
    "\n Would you like to proceed?\n\n"
    " ❯ 1. Yes, clear context (5% used) and use auto mode\n"
    "   2. Yes, and use auto mode\n"
    "   3. Yes, manually approve edits\n"
    "   4. Tell Claude what to change\n"
    "      shift+tab to approve with this feedback\n\n"
    " ctrl+g to edit in VS Code · plan.md · esc to cancel\n"
)
if os.environ.get("FAKE_REX_ASKS") == "plan":
    PANES["b3"] = PANES["b3"][:6] + (
        [{"state": "blocked", "kind": "permission", "msg": "approve plan", "updated_at": "2020-01-01T00:00:00+00:00"}],
        PLAN + PLAN_QUESTION,
    )


def asks_plan(block):
    return any(record.get("msg") == "approve plan" for record in PANES[block][6])


# Claude Code's own questions, as real sessions showed them.
SEVERAL = ["Limitler", "Yapılacaklar", "Özet", "Type something else"]
ABOUT = ["limits.md dosyası", "todo.md dosyası", "README özeti", ""]
TWO = [("Dosya", "Hangi dosyayı güncelleyeyim?", ["limits.md", "todo.md"]), ("Biçim", "Hangi biçimde yazayım?", ["Tablo", "Liste"])]
FORM = os.environ.get("FAKE_REX_ASKS") if os.environ.get("FAKE_REX_ASKS") in ("several", "two") else None
if FORM:
    asked = "Hangi notları güncelleyeyim? (Limitler · Yapılacaklar · Özet)" if FORM == "several" else "Hangi dosyayı güncelleyeyim? (limits.md · todo.md)"
    PANES["b3"] = PANES["b3"][:6] + (
        [{"state": "blocked", "kind": "question", "msg": "answer: " + asked, "updated_at": "2020-01-01T00:00:00+00:00"}],
        "❯ Notları güncelle\n\n",
    )


def form_screen(state):
    """The question of the session that asks, as it stands now."""
    if FORM == "several":
        ticks, mark = state.get("ticks:b3", []), state.get("mark:b3", 0)
        lines = ["  Ask · Notlar", "", "  Hangi notları güncelleyeyim?"]
        for i, (name, about) in enumerate(zip(SEVERAL, ABOUT)):
            lines.append(f"  {'❯' if mark == i else ' '} {i + 1}. [{'✔' if i in ticks else ' '}] {name}")
            if about:
                lines.append(f"           {about}")
        lines.append(f"  {'❯' if mark == len(SEVERAL) else ' '}    Submit")
        lines += ["", "  ↑/↓ to navigate · space to toggle · esc to cancel"]
        return "\n".join(lines) + "\n"
    answers = state.get("answers:b3", [])
    done = lambda i: " ✔" if i < len(answers) else ""
    head = "  Ask  " + "   ".join(f"{title}{done(i)}" for i, (title, _, _) in enumerate(TWO)) + "   Submit"
    if len(answers) < len(TWO):
        _, question, names = TWO[len(answers)]
        lines = [head, "", "  " + question] + [f"  {'❯' if i == 0 else ' '} {i + 1}. {name}" for i, name in enumerate(names + ["Type something else"])]
    else:
        lines = [head, ""] + [f"  {title}:  {TWO[i][2][answer]}" for i, ((title, _, _), answer) in enumerate(zip(TWO, answers))]
        lines += ["", "  ❯ 1. Submit answers", "    2. Cancel"]
    return "\n".join(lines + ["", "  ↑/↓ to navigate · ←/→ to switch · enter to select · esc to cancel"]) + "\n"


def form_keys(state, keys):
    """Press `keys` at the question. True when that hands the answer in."""
    if FORM == "several":
        for key in keys:
            if key.isdigit() and 1 <= int(key) <= len(SEVERAL):
                ticks = set(state.get("ticks:b3", []))
                ticks ^= {int(key) - 1}
                state["ticks:b3"] = sorted(ticks)
            elif key in ("down", "up"):
                state["mark:b3"] = max(0, min(len(SEVERAL), state.get("mark:b3", 0) + (1 if key == "down" else -1)))
            elif key == "enter" and state.get("mark:b3", 0) == len(SEVERAL):
                return True
        return False
    for key in keys:
        answers = state.get("answers:b3", [])
        if not key.isdigit():
            continue
        if len(answers) < len(TWO):
            if 1 <= int(key) <= len(TWO[len(answers)][2]):
                state["answers:b3"] = answers + [int(key) - 1]
        elif key == "1":
            return True
        elif key == "2":
            state["stopped:b3"] = time.time()
    return False


def after(args, flag):
    return args[args.index(flag) + 1] if flag in args else None


def prompts(change=None):
    """What is typed into each prompt. `change(prompts)` edits it."""
    path = os.environ.get("FAKE_REX_STATE")
    state = {}
    if path and os.path.exists(path):
        with open(path) as f:
            state = json.load(f)
    if change and path:
        change(state)
        with open(path, "w") as f:
            json.dump(state, f, ensure_ascii=False)
    return state


# What a session answers after it was sent a message.
ANSWER = (
    "● Testleri tekrar çalıştırdım: 48 passed, 0 failed, süre 12 saniye.\n"
    "  Coverage yüzde 87, en düşük dosya src/auth/session.ts (yüzde 61).\n\n"
    "  Commit etmemi ister misin?\n\n"
)


def work(block, state=None):
    """Where a session that was sent a message stands: None if it was not,
    else (still working, when it began or ended as a time of day, the message)."""
    state = prompts() if state is None else state
    sent = state.get("sent:" + block)
    if not sent:
        return None
    lasts = float(os.environ.get("FAKE_REX_WORK", "6"))
    busy = time.time() - sent["at"] < lasts
    return busy, sent["at"] if busy else sent["at"] + lasts, sent["text"]


# What Claude Code shows when Escape stopped its work.
INTERRUPTED = "  ⎿  Interrupted · What should Claude do instead?\n\n"


def stopped(block, state=None):
    """When Escape stopped the session's work, as a time of day. None if it
    did not, or if a message was sent there since."""
    state = prompts() if state is None else state
    return state.get("stopped:" + block)


def stamp(at):
    return datetime.datetime.fromtimestamp(at, datetime.timezone.utc).isoformat()


def log(args):
    path = os.environ.get("FAKE_REX_LOG")
    if path:
        with open(path, "a") as f:
            f.write(json.dumps(args, ensure_ascii=False) + "\n")


def main(args):
    if args[:2] == ["session", "ls"]:
        out = {"sessions": [{"session_id": s, "label": label} for s, label in GROUPS.items()]}
    elif args[:2] == ["window", "ls"]:
        session = after(args, "-s")
        windows = [
            {"window_id": p[2], "layers": [{"blocks": [{"block_id": b, "flavor": TERMINAL}]}]}
            for b, p in PANES.items() if p[0] == session
        ]
        out = {"session_id": session, "windows": windows}
    elif args[:2] == ["client", "ls"]:
        out = {"clients": [{"client_id": "app", "info": {"kind": "app"}, "session_ids": list(GROUPS)}]}
    elif args[:2] == ["block", "call"]:
        block = after(args, "-b")
        pane = PANES[block]
        records, working, halted = pane[6], work(block), stopped(block)
        if halted:
            records = [{"state": "idle", "updated_at": stamp(halted)}]
        elif working:
            records = [{"state": "working" if working[0] else "done", "updated_at": stamp(working[1])}]
        out = {
            "title": {"title": pane[3]},
            "process": {
                "child": {"pid": 1, "name": pane[4]},
                "foreground": {"pid": 1, "name": pane[4], "cwd": "/home/me/" + pane[5]},
            },
            "program_status": {"records": records},
            "modes": {"screen": "primary", "modes": [{"name": "bracketed_paste", "number": 2004, "set": pane[4] == "claude"}]},
            "size": {"columns": 120, "rows": 40},
        }[args[2]]
    elif args[0] == "capture":
        block = after(args, "-b")
        sign = "❯ " if PANES[block][4] == "claude" else "notes % "
        state = prompts()
        working = work(block, state)
        said = ""
        if FORM and block == "b3" and not working and not stopped(block, state):
            # Claude Code draws a frame over the whole width above a question.
            sys.stdout.write(PANES[block][7] + "─" * 80 + "\n" + form_screen(state))
            return
        if working:
            said = "❯ " + working[2] + "\n\n" + ("● Çalışıyorum…\n" if working[0] else ANSWER)
        if stopped(block, state):
            said = ("❯ " + working[2] + "\n\n● Çalışıyorum…\n" if working else "") + INTERRUPTED
            if asks_plan(block) and not working:
                # A refused plan: it stays on the screen, the question goes.
                sys.stdout.write(PLAN + "\n" + sign + state.get(block, "") + "\n")
                return
        sys.stdout.write(PANES[block][7] + said + sign + state.get(block, "") + "\n")
        return
    else:
        # show, draft and send: nothing to do but note it.
        block = after(args, "-b")
        if args[0] == "send":
            text = sys.stdin.read() if not sys.stdin.isatty() else ""
            args = args + [text]
            typed = text.replace("\x1b[200~", "").replace("\x1b[201~", "")
            prompts(lambda state: state.update({block: state.get(block, "") + typed}))
        elif args[0] == "send-key" and "ctrl+u" in args:
            prompts(lambda state: state.update({block: ""}))
        elif args[0] == "send-key" and "escape" in args:
            # Escape stops the work of a session that is at work, and does
            # nothing anywhere else.
            working = work(block)
            at_work = working[0] if working else PANES[block][6] == [{"state": "working"}]
            # At a plan that waits for its answer, Escape refuses the plan.
            if (at_work or asks_plan(block) and not working) and not stopped(block):
                prompts(lambda state: state.update({"stopped:" + block: time.time()}))
        elif args[0] == "send-key" and FORM and block == "b3" and not work(block) and not stopped(block):
            # A question of Claude's own: the keys work on it, and only
            # the one that hands the answer in sets the session to work.
            def pressed(state):
                keys = args[args.index(block) + 1:]
                if form_keys(state, keys):
                    state["sent:" + block] = {"at": time.time(), "text": "(answered)"}
            prompts(pressed)
        elif args[0] == "send-key":
            # Enter sends the message, a digit answers a question: the
            # session works on it from now.
            def sent(state):
                state["sent:" + block] = {"at": time.time(), "text": state.get(block, "") or "(answered)"}
                state[block] = ""
                state.pop("stopped:" + block, None)
            prompts(sent)
        log(args)
        return
    json.dump(out, sys.stdout)


if __name__ == "__main__":
    main(sys.argv[1:])
