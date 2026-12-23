# Taking upstream changes into a fork

This is for someone who keeps a fork with work of their own. The app runs
with the Accessibility and Screen Recording permissions, so what comes in
from upstream is read before it is merged.

## The branches

- `main` mirrors upstream and gets no commits of the fork.
- `dev` holds the fork's work, and is what gets built and run.

## The steps, about once a week

```sh
git fetch upstream
BASE=$(git merge-base dev upstream/main)
git log --oneline $BASE..upstream/main      # what came in
git diff --stat $BASE upstream/main         # which files
git diff $BASE upstream/main                # read all of it
git checkout -b take-upstream dev
git merge upstream/main
cargo test --release --locked
```

Then open a pull request from `take-upstream` into `dev`, so that the
checks run on the merge before it lands.

## What to look for in the diff

| Look for | Why |
|---|---|
| A new address the app talks to | Screen frames and speech go where the app sends them. |
| A new program that is started | It runs with the app's permissions. |
| A build script (`build.rs`) or a change to one | It runs on your computer at build time. |
| Changes in `Cargo.lock` or `Cargo.toml` | A new or changed library is code nobody here has read. |
| Changes to the guard, the review card or the private mode | These are what keeps an action from happening unseen. |

When the diff is too long to read with care, take it in parts: merge up to
a commit you have read, and leave the rest for the next time.

## What was read so far

| Up to upstream commit | Read on | What it held |
|---|---|---|
| `17c8c00` | at the fork | the whole code |
| `38d27a7` | 2026-12-22 | wording about the Rust toolchain in three documents; two fixes in the Markdown display, with tests. None of the five things above. |
| `99a5d6c` | 2026-12-23 | a Windows job in the checks; the chat tooltips name the shortcut keys of the system they run on; code that Windows does not use yet is marked so; documents. One of the five things above: when Tailscale is in none of the known places, the app now starts the `tailscale` it finds on the PATH. No library changed. |
