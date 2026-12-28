# Everything it does

The [README](../README.md) shows the main features. This page lists the rest, grouped by what they are for. Live calls have their own guide, [live-calls.md](live-calls.md), and so does the phone, [phone.md](phone.md).

## Clicking and typing

- **Every click is checked.** Each click names its target, and macOS Accessibility checks the point before the mouse moves. See [Checked clicks](live-calls.md#checked-clicks).
- **Unsure clicks go to a decision model.** With a [TypeSafe Jev](https://docs.typesafe.ai/introduction) key, a click the name rules are unsure of is settled in about 0.1 s: Jev picks the element meant, or finds the target on the screenshot when nothing there can be read. Recommended for the best accuracy. See [the decision model](live-calls.md#optional-a-decision-model-jev-for-unsure-clicks-and-done).
- **Aim check.** On a screen with no names to check against (such as a chess board), the model's aim is checked once first. See [The aim check](live-calls.md#the-aim-check).
- **Keeps your mouse.** A button or link that the click check confirms is pressed through Accessibility, so the pointer doesn't move (about 2 ms). Anything else, such as a text field, a canvas, a double or right click, or a second click on the same element, uses the pointer. Turn it off in Settings › Behavior.
- **Keys go to your app, not ours.** You type requests into Open Skydive, so it is often the app in front. Before any key or text (from the model or an instant command), the app you were in before comes back to the front. If it can't, nothing is typed and the model is told why.
- **Instant commands.** Short phrases run at once, with no model call: "scroll down" (or "a little", "a page", "3 times"), "page up", "open Slack" (an installed app, matched by name), "press cmd shift t", "open github.com" (a web address with a real domain), "click" / "double click" / "right click" (at the pointer), "type Hello there", "next tab", "previous tab", "zoom in", "undo", and in a browser "go back", "reload", "new tab", "close tab", "reopen closed tab", "address bar", "find" and "scroll to the top". After one, "again", "more" and "a little more" repeat it for 15 s. Anything longer, such as "scroll down to the comments", goes to the model. They don't run during a live call, where the model is already acting.

## When a call gets stuck

- **Advisor.** A stronger model is asked when the call is stuck. See [the advisor](live-calls.md#when-it-is-stuck-the-advisor).
- **Done is checked.** With the decision model, a `done` after a click that couldn't be confirmed, or one that changed nothing, waits for a look at the screen.
- **Lessons.** Past mistakes go into the next call's prompt. See [Learning from its mistakes](live-calls.md#learning-from-its-mistakes).

## Ways in

- **From your phone.** Turn on Settings › Phone, run `tailscale serve --bg 8787` once, and scan the QR code. The page shows your screen live (full screen, pinch to zoom), takes a voice call through the phone's microphone and speaker, has a chat box, clicks where you tap, and plays the Mac's sound. It works from anywhere over [Tailscale](https://tailscale.com), and with the lid closed. A task from the phone waits for your Approve / Cancel. See [phone.md](phone.md).
- **Telegram.** In the same section, pair a bot from @BotFather to text or voice-note tasks from anywhere. The bot answers with its steps, its replies and a screenshot when it's done, and asks Approve / Cancel before a sensitive action. `/screen`, `/status`, `/stop`, `/new`. Only the paired chat is obeyed, and messages older than two minutes are not run. Messages and screenshots go through Telegram's servers; private mode applies. Voice notes need `ffmpeg`.
- **MCP server.** Other agents (Claude Code, Cursor) can give it tasks and see the screen with `open-skydive --mcp`, once turned on in Settings. See [mcp-server.md](mcp-server.md).
- **Guide mode.** Turn it on in Settings › Behavior to learn a task. Each step is circled on screen and said in one line, and you do it; nothing is clicked, typed or opened. It is skipped while a phone is connected, since no one is at the Mac to do the steps.

## On your screen

- **Write anywhere.** Every answer is written on the screen itself, above every app. The model can say where (“write it on the right”) and how large; without a place, the app looks at the newest frame and picks an empty part near where you or the agent are working. Clicks go through the text to the app below. A note or a drawing stays until you ask to clear it, close it with its ×, or a new task begins.
- **Bigger.** “Bigger”, “I can't read it”, “daha büyük” and the like act at once, without the model: the text on the screen grows by half and stays that size for later answers. An answer that left the screen in the last minute comes back larger. While a drawing is there, the drawing grows and the text size stays. **Settings › Overlay › Text size** sets it by hand.
- **Draw.** The `draw` tool takes a whole picture in one call. A picture is a line drawing with a marker, so the screen shows through: strokes through points or as SVG paths, circles, boxes, curved arrows and texts, each with its own colour and width. Black lines turn white where the screen is dark. Three things make up for what a model is bad at:
  - `anchors`: it first writes down where the parts meet, and then uses these numbers.
  - `mirror`: it gives one half, and the app draws the other half.
  - `body`: for people and animals it gives the trunk and the limbs with their thickness, and the app draws one clean line around them.

  The lines are drawn one after another. Where a picture is alike on both sides, a cord that the model gave on one side only is added on the other. A picture that the model begins again replaces the first one. A plain picture is asked for its details, so it is drawn in up to three parts, outlines first. In a picture a unit across is as long as a unit down, so a wheel is round on a wide screen. Areas are filled only when you ask for a picture that is coloured in. `change_overlay` makes a drawing bigger or moves it.
- **Headings.** A line of a text that begins with `# ` is set in a colour of its own.
- **Colours.** Cards are black, and white where the screen is dark. Ask for other colours, or set them in **Settings › Overlay**; then they stay as you set them.
- **The bar and the cloud.** The bar sits under the menu bar. While the microphone is on and you don't use the bar, it folds into a cloud with a pill that names the task in your own words. Reviews and the paused state open below it. **⌘D** switches between voice and typing, and **Return** goes on after a pause. Drag either anywhere, near the top it settles in the middle or in a corner; right-click for the chat window and the settings.
- **What it heard.** Your words as they were understood are in the chat window. To see them below the bar too, so a mishearing shows at once, turn on **Settings › Overlay › What it heard**.
- **Reviews stay clear.** While a review asks for your OK, nothing that the model wrote or drew is on the screen. It is back when you have decided, and an answer is in the chat all the time. So a text that a web page made the model write cannot cover what you approve.
- **One cursor.** On macOS the system's pointer is hidden while it lies under the agent's own cursor. Move the mouse and it is back.

## Staying awake

- The Mac doesn't sleep while it works. An opt-in switch keeps it working with the lid closed; then, with no monitor plugged in, the desktop moves to a virtual display so it can still be seen and clicked. See [The lid closed](phone.md#the-lid-closed).

## Privacy and safety

- **Private mode.** In Settings › Privacy. Models see only the app in front and the menu bar; other apps' windows are blacked out in every frame sent out.
- **Links open only on the web.** `open_url` opens http, https and mailto links only. `file:`, `ssh:`, `smb:`, `javascript:` and other apps' schemes are refused, as are hosts with `user@` in them (`https://bank.com@evil.io`), so a page can't talk the model into launching another program.
- **Keys stay out of errors.** When a provider echoes a request back in an error (a `?key=` query, an `Authorization` header, a raw key), the app shows and logs `[redacted]` in its place. This covers every key it loaded and common token shapes (`sk-…`, `AIza…`, `Bearer …`, `user:pass@` in URLs).
- **Wait for your OK before it sends, posts, pays or deletes.** Clicking Send, Post, Buy, Delete and the like waits until you approve (Approve, say “go ahead”, or tap Approve on your phone). The check reads the button the click really lands on, not only what the model calls it. Pressing Return in a message box, ⌘Return in any text box, and Reply, Comment or Share after it typed something count too; search and address bars don't. Turn it off in **Settings › Behavior** to get the old countdown back.
- **Review before other risky steps.** Typing into a password, card-number, security-code or one-time-code field, judged from the field in focus, not from what the model says, pauses with a countdown. Destructive commands are blocked.
