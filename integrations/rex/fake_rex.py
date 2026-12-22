#!/usr/bin/env python3
"""A stand-in for the `rex` command, for trying rex_mcp.py without Rex.

Point REX_BIN at this file. It answers the commands rex_mcp.py runs with a
fixed set of four sessions, and changes nothing anywhere. With FAKE_REX_LOG
set, every command that would change something is added to that file.
"""

import json
import os
import sys

TERMINAL = "com.superlogical.terminal.shell"

# block: (session, group, window, title, program, folder, records, screen)
PANES = {
    "b1": ("s1", "shop-app", "w1", "Login hatasını düzelt", "claude", "shop-app", [{"state": "done"}],
           "❯ Login sayfasındaki hatayı düzelt\n\n"
           "● Hatayı buldum ve düzelttim. Sorun src/auth/session.ts dosyasındaydı: token süresi dolunca\n"
           "  kullanıcı login sayfasına yönlendirilmiyordu, boş bir sayfa görüyordu.\n\n"
           "  Yaptıklarım:\n"
           "  - refreshToken() artık 401 dönünce kullanıcıyı /login adresine yönlendiriyor\n"
           "  - Bunun için iki yeni test ekledim\n"
           "  - Bütün testler geçiyor: 48 passed\n\n"
           "  Henüz commit etmedim. Commit edip PR açmamı ister misin?\n\n"
           "❯ \n"),
    "b2": ("s1", "shop-app", "w2", "Ödeme sayfası tasarımı", "claude", "shop-app", [{"state": "working"}],
           "❯ Ödeme sayfasının mobil görünümünü incele\n\n● Dosyaları okuyorum…\n  Read(src/pages/Checkout.tsx)\n"),
    "b3": ("s2", "araştırma", "w3", "API rate limit araştırması", "claude", "notes",
           [{"state": "blocked", "kind": "permission"}],
           "● Bash(curl -s https://api.example.com/limits)\n\n"
           "  Do you want to proceed?\n  ❯ 1. Yes\n    2. Yes, and don't ask again for curl commands\n    3. No\n"),
    "b4": ("s2", "araştırma", "w4", "", "zsh", "notes", [], "notes % ls\nlimits.md  todo.md\nnotes % \n"),
}
GROUPS = {"s1": "shop-app", "s2": "araştırma"}


def after(args, flag):
    return args[args.index(flag) + 1] if flag in args else None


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
        pane = PANES[after(args, "-b")]
        out = {
            "title": {"title": pane[3]},
            "process": {"foreground": {"name": pane[4], "cwd": "/home/me/" + pane[5]}},
            "program_status": {"records": pane[6]},
            "modes": {"screen": "primary", "modes": [{"name": "bracketed_paste", "number": 2004, "set": pane[4] == "claude"}]},
            "size": {"columns": 120, "rows": 40},
        }[args[2]]
    elif args[0] == "capture":
        sys.stdout.write(PANES[after(args, "-b")][7])
        return
    else:
        # show, draft and send: nothing to do but note it.
        log(args + ([sys.stdin.read()] if args[0] == "send" and not sys.stdin.isatty() else []))
        return
    json.dump(out, sys.stdout)


if __name__ == "__main__":
    main(sys.argv[1:])
