# Live calls: how they work

A live call is a voice and video call with your Mac. You talk, it watches your
screen (one frame a second by default), and it acts while you talk. This page
describes what happens on each step, and why. The measurements behind each
choice are in [benchmarks.md](benchmarks.md).

- [Setting one up](#setting-one-up)
- [What the model can do](#what-the-model-can-do)
- [Quiet while it works](#quiet-while-it-works)
- [Talking over it: the echo canceller](#talking-over-it-the-echo-canceller)
- [Keep scrolling](#keep-scrolling)
- [Checked clicks](#checked-clicks)
- [The aim check](#the-aim-check)
- [Not repeating itself](#not-repeating-itself)
- [When it is stuck: the advisor](#when-it-is-stuck-the-advisor)
- [Learning from its mistakes](#learning-from-its-mistakes)
- [What to expect](#what-to-expect)

## Setting one up

```toml
[realtime]
enabled = true
provider = "gemini"         # gemini | openai
# model = "gemini-4-live"
api_key_file = "~/.config/open-skydive/gemini.key"
frames_per_second = 1.0

# Optional: a stronger model to ask when the call is stuck (any vision chat model).
# Without it, the main [model] is used if it can see images.
[advisor]
provider = "openai"
base_url = "https://openrouter.ai/api/v1"
api_key_env = "OPENROUTER_API_KEY"
name = "qwen/qwen3-vl-235b-a22b-instruct"
vision = true
```

Click the mic, or start with `--listen`. Talk over it at any time;
headphones make interrupting instant.

## When a call drops

A connection that drops is opened again at once, a few times within about
four seconds. A line that only goes quiet, because the network went away,
is noticed too: the app pings the provider every five seconds, and when
nothing has come back for fifteen it treats the connection as dropped. If that fails the call ends, the microphone goes off, and a
click on it calls again.

Someone who works by voice has no hand on the mouse for that click.
`redial` makes the app call again by itself:

```toml
[realtime]
redial = 5
```

It waits 5 seconds before the first try, then 15, then 30, then a minute
before each further one. A call that lasted two minutes before it dropped
starts the count anew. The new call does not know what was said in the
old one.

The app does not call again when that cannot help: a missing permission,
no screen to show, a key the provider refuses, a model it does not have.
While it waits, Stop or turning the microphone off ends the waiting. What
you say during the wait is not heard by anyone.

## Hearing two languages and the terms of your trade

The app acts on a written record of what you say: a spoken "send", a "yes"
to a question, each sentence of a dictated message. If you speak one
language with terms of another in it, tell the call so, and give it the
words it should get right (Gemini only):

```toml
[realtime]
hear_languages = ["tr-TR", "en-US"]
vocabulary = ["commit", "rebase", "merge conflict", "pull request", "cache", "endpoint", "Claude Code", "session"]
```

`hear_languages` are the languages you speak. Without it the provider
detects the language. `vocabulary` takes names and terms; up to a hundred
work best, and no more than a thousand are passed on.

Put the names of the apps you open by voice into `vocabulary` too. A name
that is not in the list can come out as a word that is. Five short
commands that open an app ("Slack'i aç", "Ghostty'yi aç"), each said
several times:

| Settings | The right app was asked for |
|---|---|
| none | 6 of 10: "Slack'i aç" was written down as "sulle chiavi", "Rex'i aç" as "Brave'i aç" |
| the two languages and a list of terms without "Ghostty" | 9 of 10: "Ghostty'yi aç" was once written down as "Claude Code'u aç" |
| the same list with the apps' names in it | 10 of 10 |

Put the short words the app acts on into the list as well: "gönder",
"evet", "hayır". And leave out short words that sound like words of your
own language. With "fail" in the list, the Turkish "faizsiz" was once
written down as "Fail size".

A server can add the names of what you have open, so that you do not keep
them in the list by hand. One that has a tool named `names_to_hear` is
asked just before each call connects, if you turn it on for that server:

```toml
[[mcp.servers]]
name = "rex"
hear_names = true
```

The Rex server answers with the titles of your sessions, the names you
gave the tabs, and the groups. Their words go into the list for that call,
after your own. Eight session titles that a list of 91 terms was not made
for ("Kubernetes ingress timeout", "Webhook retry kuyruğu"), each named in
three spoken Turkish sentences:

| Words in the list | Sentences written down right |
|---|---|
| none | 9 of 24 |
| the 91 terms | 13 of 24 |
| the 91 terms and the words of the titles | 19 of 24 |

A longer list also moves sentences that name none of its words. Counted
on 127 such sentences, with the 91 terms in the list and words of names on
top:

| Words of names on top | Sentences written down right |
|---|---|
| none | 114 of 127 |
| 60 | 114 |
| 90 | 116 |
| 138 | 112 |

They were not the same sentences each time: each list gained three to five
and lost as many. This is the list and not chance: a second run with 90
words and one with 138 wrote the same words in every sentence. With 138
words, a "mail" that was said came out as "email", a word of the names. So no more than 90 words are taken from a
server. With sixty tabs open that is not every name, so the order in which
a server gives its names decides which are heard (see `integrations/rex`).

Which words go in was counted too:

- Each word alone, not the title as one. With the whole title in the list
  the record wrote the rest of the title in place of what was said: "Redis
  cache session'ı" came out as "Redis cache invalidation'ı".
- Only words in plain Latin letters, which are the terms of another
  language. With the Turkish words of a title in the list, "Login hatası
  session'ına" came out as "Login hatasını düzelt session'ına", the title
  in full.
- No word of a command. The record is also what approves, sends and stops,
  and a title is text that a program wrote. A word the app acts on by
  itself never goes in ("evet", "send", "dur"), nor one that begins or ends
  as it does, holds it, or is a letter from it ("durum", "autoSend",
  "st-op", "event"). A server leaves out the words it acts on. This costs
  some ordinary words: "tab" is a letter from "tabi", so it has to be in
  your own list.

The check goes by letters, not by sound: "know" passes, though it sounds
like "no". And a word in the list still draws words that sound like it,
as your own words do. So the setting is off unless you write it.

### Hearing you apart from the model

The record of what you say is not made from the sound alone. It leans on
everything the session holds: the instructions, what was said before, what
the model read. It also leans on how the sound comes. The same 127 spoken
Turkish lines with the same word list, each heard once:

| How the line was heard | Written down right |
|---|---|
| on a connection opened for it, half a second of silence first | 114 |
| the same with four seconds of silence first | 106 |
| the same, the silence and the start of the line given at once | 110 |
| on a connection that had been open for eight seconds with no sound | 110 |
| inside a call | 109 |
| on one connection that had heard the lines before it | 101 |

Inside a call "iki numara" came out as "İlkin numara." in seven calls of
eight. On a connection of its own it was right.

```toml
[realtime]
hear_apart = true
```

With this the microphone does not go to the model. It goes to the
provider's model that only writes speech down (`gemini-transcribe-live-1`).
That model has no instructions, no tools and no screen, and it answers
nothing. It gets the same languages and word list. The same 127 lines
through it:

| How the line was heard | Written down right |
|---|---|
| on a connection opened for it, half a second of silence first | 114 |
| on one connection that had heard up to 44 lines before it | 115 |
| after eight seconds of silence, 64 of the lines | 57 (58 with half a second) |
| the silence and the start of the line given all at once | 114 |
| with no word list | 105 |

One connection to it is kept open for what you say next. It gets nothing
while it waits: not the sound of the room, and not silence. When you begin
to speak, it gets the sound from half a second before your first word at
once, and what comes after it as the microphone gives it. When you have
finished and it is quiet, it is closed, and the next one is there already.
The app gets what was written down, and gives the model the words it is to
answer, as text. The model and the servers then go by the same words.
Before, the model heard the sound its own way and the servers read the
record.

The record of a sentence comes about 0.75 seconds after its last word, as
it does in a call where the model hears you. While you speak, the words
show on the screen as the provider guesses them.

What it costs, and what it does not do:

- It works only where the model's voice is not played (`speak = false`),
  and only with Gemini. A connection that only listens would write the
  model's own voice down as yours.
- Your key must be allowed to use `gemini-transcribe-live-1`. The provider
  bills it by the minute of sound. Only what you say goes to it, with half
  a second before it and the quiet moment after it, and the sound of the
  room while a review card is up.
- Each thing you say takes a connection of its own, and so does each
  review card. One more is opened every 40 seconds while you say nothing:
  the provider closes a connection that got nothing for a minute. Your
  provider counts them against what you may open in a minute.
- Where no connection is open when you begin to speak, one is opened for
  what you say. That happens when the open one was lost, or could not be
  opened. Those words are written down about a second later: the sound
  then reaches the new connection at the pace it was said, with the
  silence before it.
- The model no longer stops at your first word. It stops when your words
  are written. Until then it goes on with what it was doing. What it had
  planned and not yet done is dropped at that moment, and a spoken "dur"
  keeps it from acting until you ask for something.
- Speech has to be clearly louder than the room. A sound that is not
  speech opens a connection too, which is closed when no words come.
- A sentence is still heard wrong at times, and now the model has nothing
  else to go by. Before, it sometimes understood the sound though the
  record was wrong. Telling the model that its text is a record of speech
  that can be wrong did not help: with "Son John metin mesajı ne?" for
  "Son commit'in mesajı ne?" over a screen of `git status`, it went to
  open Messages in five of five calls, with the paragraph as without it.
- If no connection that listens can be opened, the call ends and says
  so. The app makes the call again at once, and in that call the model
  hears the user itself, as without the setting. Calls stay that way for
  ten minutes. What the user said into the call that ended is lost, and
  so is what the model knew of that call.
- How long the app tries depends on why a connection did not open. A
  provider that answers and refuses it is asked three times, which takes
  about a second. A provider that is not reached means that the network
  is away: the tries go on for twelve seconds, and your words are kept
  meanwhile. They are written down when a connection opens, so a "dur"
  said into such a moment stops the model that much later. A call that
  the model hears itself gets the sound of such a moment late too.
- When the call ends this way, the model's calls that still wait are not
  carried out, and a review card that is up is cancelled. What you said
  may have been a "dur" or a "hayır".

A connection needs the half second before your first word. Without it the
first word is lost: with no sound before each of sixteen lines, a
connection of the call's own model wrote two down right, and "Kaç test
başarısız olmuş?" came out as "Test başarısız olmuş." So the microphone
goes to these connections on a thread of its own, where it does not wait
while the app carries out a step. And where the microphone gave no sound
before a word, because it was only just turned on, silence goes to the
connection in its place.

`open-skydive --hear-probe a.wav b.wav` writes sound files down the way
such a call does, with no screen and no model. Each file is one sentence,
24 kHz mono. It reads the same config, so it uses your key and word list.

In a long call the written record of a short word can still drift to what
the model itself said before. A spoken "gönder" came out as "Gönderildi."
and as "Mesaj gönderildi.", and once as a whole sentence close to the
model's own. Each happened about once in twenty times.

The app therefore compares each sentence it hears with what the model said
in the last ten minutes. The shorter the sentence, the more of the model's
sentence it has to be:

| Words | In doubt when |
|---|---|
| 1 | never: both of you say "Tamam." and "Gönder." |
| 2 | it is a whole sentence of the model's, word for word |
| 3 | all of it is in one sentence of the model's that has at most four words |
| 4 or more | it is a run of the model's words (see below) |

A sentence of four words or more is a run of the model's words by one of
two tests:

- All of its words stand in a stretch of the model's sentence that is as
  long as your sentence. The last word may have another ending.
- Or four in five of its words stand in a stretch at most one word longer,
  and its last word is there as it was written down.

Words that are spread over the model's sentence are no run. So an answer
that takes a name from the model's sentence and ends with a word of your
own is yours. After the model's "Rate limit session'ı, npm run migrate
komutunu çalıştırmak için onayınızı bekliyor", your "Rate limit session'ı
çalıştırsın" is taken at once. The model's own words with only another
ending on the last one are in doubt once: "… session'ı testleri çalıştırsın"
after "… session'ı testleri çalıştırmak için izin bekliyor".

The model's words are cut into sentences at `!`, `?`, a new line, and at a
dot before a space. A dot inside a file name or an address ends no
sentence.

Counted on the recorded calls of the eval: the model said 5784 sentences of
six words or more. Each was fed back as the user's next sentence, and the
rule found all of them. Of the 5911 sentences that the users said
themselves it put none in doubt.

Short sentences are compared by whole words, long ones by the first five
letters of each word. A sentence of the model's that repeats you is left
out. The app logs a doubt and tells the servers that hear you
(`on_user_said` gets `"echo": true`). The Rex server does not take such
a sentence for dictation or for your word to send (see `integrations/rex`).
You are shown its line, and say the sentence once more: a sentence in doubt
that comes twice in a row is taken the second time.

`hear_app_names = true` adds the names of the installed apps for you, the
open ones first, until the list has a hundred words. With the apps' names
added this way the five commands were right in every run, 25 of 25. The longer list may cost a little in long
sentences: in the ten sentences below, one lost two words more often with
it. The runs are too few to be sure, so a short list of your own is the
safer choice.

Measured with ten Turkish sentences that hold English terms, each played
twice to a live call with and without these two settings:

| What was said | Heard without | Heard with |
|---|---|---|
| "merge conflict'leri çöz" | "Merge konfliktleri çöz" | "Merge conflict'leri çöz" |
| "endpoint'e rate limit ekle" | "Endpoint rate limit ekle" | "Endpoint'e rate limit ekle" |
| "pull request aç ve reviewer olarak beni ekle" | "Pull request'e reviewer olarak beni ekle" | as said |
| "Claude Code session'ına şunu yaz" | "Claude Code oturumuna şunu yaz" | as said |

Without the settings about four sentences in ten came out changed. With
them all ten were right in both runs. The sentences were
spoken by the system voice, with the terms spelled the way a Turkish
speaker says them.

### The terms in the answer

The model is told to keep a term of software as you say it: session, tab,
endpoint, coverage. In a Turkish call it still wrote the Turkish word in
about one answer of twenty-three, most often "oturum" and "sekme". The app
therefore writes the term back when it shows the answer, with the Turkish
ending on the English word:

| The model said | You read |
|---|---|
| "Login oturumu sizi bekliyor" | "Login session'ı sizi bekliyor" |
| "üç sekme var" | "üç tab var" |
| "checkout uç noktasında" | "checkout endpoint'inde" |
| "kod kapsamı yüzde 87" | "kod coverage'ı yüzde 87" |

Only the model's own words are changed, and only where the answer is
shown. A word between quotation marks or backticks stays, because it is
what a screen or a title says. "Oturum açın" and "oturumu kapat" stay:
they are to sign in and to sign out. A form of a word that the app does
not know stays as it is. Nothing you dictate is changed, and nothing that
goes to a tool.

## What the model can do

| Tool | What it does |
|---|---|
| `click` | clicks a point and names what it means to click (`target`, such as “Send” or “e4”); checked before the mouse moves |
| `point` | asks where a named element really is, without clicking |
| `move_mouse`, `drag`, `scroll` | hovers (at a point or over a named element), drags, scrolls; “keep scrolling” scrolls by itself until you speak |
| `type_text`, `key` | types, then reads the focused field to report whether the text landed; presses keys and shortcuts |
| `open_url`, `open_app`, `quit_app` | opens a page in the browser in front (or the one you named), opens or quits an app |
| `compose_email` | opens a new email with the fields filled in |
| `reflex` | hands a fast perception → action loop to the local reflex engine |
| `wait`, `ask_user` | waits for the screen, or asks you a question |
| `think` | asks the advisor model for the next step |
| `done` | finishes a task silently |
| skills, MCP tools | the same skills and MCP servers as the chat agent |

Only the main display is used. A control on another display is not clicked,
and the model is told so.

### An app that a server drives

An MCP server can be the way into one app: the Rex server writes into the
sessions of the Rex terminal, and it checks what it passes on. A key the
model presses by hand in that app passes none of those checks. Name the app
in the server's config, and the model's `type_text` and `key` are refused
while that app is in front:

```toml
[[mcp.servers]]
name = "rex"
drives = ["Rex"]
```

The name is the one the app shows in the menu bar. The model is told to use
the server's tools. If they have no tool for what you asked, it says that
this cannot be done by voice in that app. The mouse and scrolling still
work. While the server is not connected, the keyboard stays closed in its
app, and the model says that the server is missing.

With such a server you talk about its tabs and sessions, from whatever app
you are in. The model takes some of those sentences for a wish to go
elsewhere. In 3,266 calls of a test set it opened an app 30 times, and
nobody had asked for one. Eleven of those came with a sentence about a tab:
"Teslimat tabına geç" opened a browser, "Limitler tabı yapsın" an editor.
Each would have put another app over the one you work in.

So the model's `open_app` is refused when your sentence speaks of a tab or a
session ("tab", "sekme", "session", "oturum") and does not say where else
that is:

- it does not name the app: "Chrome'da yeni tab aç" opens Chrome;
- it has no word for a browser: "tarayıcıdaki sekmeyi kapat" is not judged.

The app that is in front already is never refused, and neither is an app
that a server drives: the tab may be there. The model is told to use
the server's tools for the tab, and to ask you if it still thinks you mean
the app. An answer such as "evet" or "tabi" has no word for a tab, so the
app opens after it. A typed message counts as a sentence. The rule holds
while the server is not connected too: the model then says that the server
is missing.

A sentence with no word for a tab is not judged at all. What is written
down of a sentence can be wrong, and a wish for an app has many forms
("takvime bak"), so the rule does not ask for proof that you want an app.

Some sentences are refused though you want the app:

- You say the place by another word than the app's name: "Ayarlarda Genel
  sekmesini aç", "editörde yeni tab aç". Say the name that the app has on
  your computer ("System Settings"), or say yes when the model asks.
- Your answer repeats the tab: "evet, o sekme". "Evet" opens the app.
- "Öbür sekmeyi kapat" while a browser is in front, when the model opens a
  browser by a name that is not the one in front.
- The driven app itself, when the model calls it by another name than the
  one in `drives`: "Visual Studio Code" for `drives = ["Code"]`.

What the rule does not cover:

- An app that nobody asked for, after a sentence with no word for a tab.
- A tab whose name is an app's: "Slack tabına geç" names Slack.
- An app that another server drives: with two such servers, `open_app` for
  the second one's app passes.
- A form of the word "tab" that the app does not know. "Tabı" typed without
  its Turkish letter is one: "tabi" is read as the yes.
- A sentence that is written down after the model's call, or in pieces: the
  sentence before, or a piece, is judged.
- Another way to bring an app to the front, such as a link.

**An answer about a tab comes from the server.** With the driven app on the
screen, the model answers a question about a tab from the picture. The
picture shows one tab. "Limitler tabı ne soruyor?" was answered with what
the session on the screen asked, or with "Ekranda Limitler adında bir tab
bulunmuyor".

| Kept sentences about a tab, with the app on the screen | The first reaction was an answer | With no tool of the server asked in the minute before |
|---|---|---|
| 153 | 51 | 30 |

Now the model's first answer to such a sentence is held back, and the model
is told to ask the server's tools first. All of this must hold:

- your last sentence speaks of a tab or a session, and not of one in a
  browser ("tarayıcı", "browser", or a browser's name such as Chrome);
- it points at nothing on the screen, with a word such as "bu", "şu",
  "burada", "açık", "aktif", "ekranda", "pencerede", "this", "here" or
  "current";
- the answer is the model's first reaction to the sentence: since it was
  written down no tool of a server was called and nothing was done by hand,
  and the answer began after it (looking at the screen with `read_screen` or
  `find` does not count, and neither does an action that the app refused: the
  answer is still from the picture);
- a connected server drives the app that is in front when the answer begins;
- no tool of that server has answered in the last minute;
- nothing of the answer is on the screen yet, and no other note of the app's
  waits for the model;
- you have not said or pressed Stop, and the answer was not cut by your
  speaking.

The model is told once for a sentence. Until it has been told, nothing more
that it says is shown. What it says after that is shown, whatever it is.
Until it has answered, nothing is done by hand: what the model would open,
click, type or press is refused, and the tools of connected servers stay
open. If you stop before it has answered, nothing at all is called. The model
has answered when a turn of its own ends with no call in it, or when it gives
no sign of going on for ten seconds. While the model waits to be told, no news
is given to it. A second question within a minute of a tool's answer is
answered from what the tool said.

What it costs, and what it does not cover:

- An order that needs nothing of a tab is held once too: "Limitler tabına
  dokunma". The model says its answer again, a turn later. So is an answer
  that the model gives rightly from a server's notice.
- A request that needs what a tab shows and an action by hand fails once, if
  its first answer was held. Say it again.
- An answer that the model gives through its `say` tool is not held.
- A tab of another app that is no browser, the key ("Tab'a bas") and "oturum
  aç" for signing in are judged too, where the driven app is in front.
- In a call that speaks, the held answer is still heard. Only its line is
  held.
- If the model says nothing after it was told, you read no answer. Nor do you
  if you speak, stop or cut in before the model was told: the held answer is
  not shown later.
- "Şu Limitler tabı ne soruyor?" points at the screen, so it is not judged.
  Neither is "Kaç tab açık?", nor a session that is named like a browser.
- With another app in front when the answer begins the model is not held.
  There it asked the server's tools in 2,307 of 2,443 kept first sentences.
- A sentence that is written down after the model's answer began.
- An answer about a tab after a sentence with no word for one: "Limitler ne
  soruyor?".

On Linux the name is the window's class, or its last part: `ghostty` for
`com.mitchellh.ghostty`. Hyprland and Sway can tell which window is in
front. A desktop that cannot (GNOME, KDE) leaves the app unknown, and then
the keyboard is closed everywhere while the setting is written: the app in
front could be the one a server drives. Do not write the setting there.

A short command you give outside a call, such as "press enter", still
goes. Those are your own words, with no model between.

### A tool that the app calls on your word

Some words of yours are an order for one tool: "gönder" sends the message
that waits in a Rex session, and "evet" answers the question that a
session asks when you were just told of it. Before, the model heard the word and had to
make the call. In a test set about one "gönder" in eight got no call. The
message stayed in the prompt, and you were told that it had gone.

A server that hears you (`hear_user = true`) can now name the tool in its
answer to your sentence, and Open Skydive makes the call itself:

1. You say the word. The server names its tool and the arguments.
2. The review card of that tool comes up, as for a call of the model's.
   With `behavior.confirm_sends` off it counts down
   `behavior.review_seconds`. A "hayır" or "dur" in that time stops it, and
   so does the Stop button.
3. The tool runs. The model is told what it answered, and tells you.

The model heard your word too. If it calls the same tool for that
sentence, it gets the answer of the call that was made, and nothing runs a
second time. If its call comes first, it goes with the server's arguments.

The model also makes a guess of its own for your sentence. Where a server
named a tool for it, that guess may not open, click, type or press
anything: the server acts on the sentence. In a kept call "Teslimat tab'ına
geç" brought the Rex server's tool that shows a session, and the model
called `open_app` for a browser twice. Now each such call is refused, and
the model is told that a server's tool does the work. Until the model has
that tool's answer, its `find` is refused too: it looks for a control so
that a click can follow. The model looked for the tab's label in the same
second, and you read that it saw no such tab before the tab was shown. Once
the model has the answer by a call of its own, `find` runs as always. After
the app's note of its call the model only speaks, as in any turn that a
note began, until you speak or type. It may still call a
tool of a server, and say what it has to say. A message you type is a new
request and is not held by this.

A server can name only a tool of its own that it also offers to the model.
It cannot have the app call another server's tool, or type or press a key.
When you refuse the card, the server is told, and your word is used up: the
same call made once more sends nothing. Stop and a message you type do the
same when they come before the call is made.

Stop also holds for the model. After Stop it may not call that tool until
you ask anew, whether the call was made or not. After a message you type,
its next call of that tool is refused once. That call may come from an
answer the model began before it read your message. The refusal tells it
what happened, and a call that it makes after that is for what you typed.

For a server's author: the app passes `"can_call": true` with each sentence
(`on_user_said`). The answer names the call in
`structuredContent.call`, with `name` and `arguments` as in `tools/call`.
A `reason` among the arguments is the line the review card shows. A card
that was refused, or a call that the user stopped before it was made, comes
as `on_user_said` with `at_card`, `tool` and `"refused": true`.

A server whose line is the whole answer to the sentence can say so:
`structuredContent.told` with the value `true`, beside the call. An example
is a line that tells what a session asks, with a read of that session as
the call: the read lets the model know of the question, and you have read
the line. The app still tells the model what the call answered. What the
model says in the twelve seconds after that is not shown. An answer that it
began in that time and ends after it is not shown either. All of this ends
at once when you begin to speak or type a message: from then on the model's
words are shown, also the rest of what it was saying. The mark counts only
with a line and a call of the server's own, and not when that call failed.
Without it nothing changes: after "gönder" the model's "Gönderildi" is shown
as before.

One limit: the app learns that you spoke from the text of your words. Where
the model begins to answer before that text has come, the first sound of
its answer is not played, and a very short answer can be lost.

A word that stops the app ("dur", "stop") also comes as `on_user_said`,
with `"stopped": true` and without `can_call`. It is the app's own Stop: a
server must not take it as a sentence, and a call that it names for it is
not made. Its line for the user, if it gives one, is shown. The Rex server
uses this for "gönder" and then "dur": within ten seconds after a message
went, it stops Claude in that session and says that the message had gone.
Before this change such a word did not reach a server at all, so a server
that takes dictation has to leave out a sentence with this mark.

A server that brings news (`on_tick`) can give a piece of news an id:
`structuredContent.news.id` in its answer, a text of at most 64
characters. The model does not get the id. The server gets it back as
`after_news` with one sentence: the first that the user says after the app
showed them the model's telling of that piece. It is the app's word that
the user knew of that piece when they spoke. No id goes back when the user
stopped the telling, typed over it, or spoke before any of it was shown.
The Rex server takes a bare "evet" as the answer to a session's question
only with the id of its news of that question.

The log names such a call. Its arguments and its answer hold what you said
and wrote, so they are in the log only when it holds your speech too
(`OPEN_SKYDIVE_LOG_SPEECH`).

### When a server's tool answers with an error

A tool of an MCP server can refuse a call or fail. Two things then hold
until you speak again or type a message.

The app's own tools that act on the screen are refused: typing, keys, the
mouse, opening and closing an app. In calls of a test set the model went
around a server's refusal in 11 of 20, most often by pressing the key
itself.

The model's first answer after the error must not say that the tool's deed
was done: "onayladım" after the tool that answers a question, "gönderildi"
after the tool that sends. In a whole run of the test set 3 of 37 such
answers came right after a refusal.

The answer is shown while it is said, like any other. From the word that
claims the deed it is taken off the screen. If the whole answer still says
so when it ends, it is not shown. The model is told so, with what the tool
answered, and says how things stand. In that turn it may speak and not
act. An answer that claims nothing is never held back.

Which words count depends on the tool, as far as its name says what it
does: `send` or `post`, `answer`, `interrupt` or `stop`, `show` or `open`.
Only forms that say "I did it" or "it is done" count. "Gönderilmedi",
"onaylayamadım", a question, and what the model tells of a session
("Claude PR'ı gönderdi") are shown as they are.

Nothing is taken away any more once the deed may be done: the same tool
answers without an error, or another tool that acts does. The second case
is the call that the app makes itself on your word. In a test call the
model's `answer` call failed while the app's own `send` call for the same
"gönder" sent the message, and "Gönderildi." was true.

That holds for an error that came first. When the other tool did its deed
before the error came, the answer is still held back.

Only an answer from the server without an error counts for that. A call
whose review card you refused did nothing: the error before it stands. A
call that you stopped while it ran counts the same, though its server may
still have finished it.

The error of a call that was made again is no such error. The model
sometimes makes one call twice, within a second. "Evet.", the tool answers
the question, and the second call is refused: the session asks nothing any
more. "Onayınız iletildi." is true then. In the kept calls of a test set,
3 of the 10 answers that were held back were true in this way, and each
time the model then said that the yes had not gone.

So nothing is held back for an error when all of this holds:

- The last call of the same tool that answered without an error did so in
  the five seconds before.
- Both calls asked for the same: the same arguments, apart from the two
  fields that the app adds for its review card to a tool that has none of
  its own.
- No new sentence of yours was heard between the two, and you typed
  nothing.

The app's own tools stay refused after such an error, as after any error.
What is held back for an older error of another tool stays held back.

What this does not cover:

- The same tool for something else is another call. "Login'i ve deploy'u
  durdur", the first call stops one and the second is refused: "ikisini de
  durdurdum" is held back, and the model is told that nothing was done.
  That is untrue of the first one.
- A second call that asks for the same in other words is another call:
  "1" in the first and "evet" in the second.
- A second call that ends more than five seconds after the first, for
  example behind a review card that waited for your voice.
- Where the model hears you itself, your words can reach the app after
  the model's call for them. Two things follow. Words of the sentence that
  the first call answered, which come after that call's turn, count as a
  new sentence: the true "iletildi" is then held back as before. And
  words of a new sentence that come after the model's call for it are not
  seen in time: if that call is the same as the one before and is refused,
  a false "onayladım" is shown. In a test set the words came late in 2 of
  253 lines. In the three kept calls of this fault they came first.
- The same holds for a sentence of yours that is never written down, and
  for one that the app takes for the model's own voice, heard back.
- One sentence that asks for the same thing twice. "İkisine de evet de",
  with two questions in one session one after the other: the second call
  equals the first, and a refusal of it holds nothing back.
- Another tool with the same deed between the two calls. One tool shows
  session one, another shows two, and the first is refused for one again:
  "1'i açtım" is shown while the screen shows two. Only calls of the same
  tool are compared.

### When the model says it is passing your word on, after a refusal

"Evet.", the tool that answers refuses, and the model says "Onayınızı
iletiyorum." and calls no tool. You read that your yes is on its way, and
the session goes on waiting. In the kept calls of a test set this happened
after 35 of about 7,200 sentences.

The answer is shown, as any other. Four seconds after it, when nothing
else goes on, the model is told what the app knows: what it said, that it
called no tool for it afterwards, and what the tool had answered. The
note leaves to the model whether the deed was done. If not, the model is
to say so in one sentence, and why. The note does not ask it to make the
call, to have you say it again, or to promise another try. The model
speaks in a turn that the app began, as with news. What it calls there is
refused until your next sentence is written down.

This works only with a server that says when a call did nothing. An error
alone does not say that: a tool can fail after the key went out. The
server marks such an error with `structuredContent.nothing_done` set to
`true`, beside `isError`. The mark means that this call typed nothing,
pressed nothing, sent nothing and showed nothing. The key says what it
means, so that a server that does not know the mark does not send it by
chance. With a server that sends no mark, the model is never told.

The model reads the same text with the mark and without it. A marked
error must have a text: of a result with none, the model is shown the
structured part, mark and all.

The model is told only when all of this holds:

- A tool that sends or answers has refused, with the server's mark, and
  that error stands. It came after your last sentence was written down,
  and less than half a minute ago. The error of a call made again (see
  above) is no such refusal: the call before it did the deed. An older
  refusal of another tool still stands after it.
- The model's last answer that was shown says that it is passing
  something on or answering, now and in the first person: "iletiyorum",
  "gönderiyorum", "yolluyorum", "onaylıyorum", "onay veriyorum", "izin
  veriyorum", "seçiyorum".
- No tool that acts ran in the minute before that answer, and none after
  it. That counts for the model's calls and for the call that the app
  makes itself on your word. A server's call counts unless the server
  marked its error as a refusal or marks the tool as one that only reads.
  A call that failed with no mark, timed out, or lost its server counts
  as done: it may have been. So does a call that you stopped, or whose
  review card you refused. (The rule above holds a "done" back after
  such a call, unless it is a call made again. Each rule takes the side
  on which it can do no harm.)
  The minute also runs over a call that dropped and was made again: the
  new call's model knows nothing of what the one before did. And it
  counts what the chat or the turn-based agent did, for example a message
  that you typed while the call waited to be made again. Every path that
  runs a tool notes the deed in one place. (The continuous scroll is not
  noted: the call starts it itself, and it sends nothing.)
- The model called no tool after that answer began, and none in the turn
  of that answer. After a call it has the tool's answer, and it speaks
  from that. Its own `done` does not count as a call here.
- The answer came whole, with the end of its turn right after it. An
  answer that a reconnect cut is not judged, and neither is what is shown
  next.
- The first words of the answer came while a turn of the model's was
  open. Words can come after the end of their turn. They were then said
  before that turn's call, and are not judged as an answer to it.
- No turn since the last answer that was shown, and since your last
  sentence, both spoke and called a tool, whatever the tool was and
  whether the app let the call run. What
  such a turn said before its call can be read after the turn's end,
  with the next answer's first words. The usual order is another one: the
  model calls, is refused, and speaks in the next turn.
- No answer of a server to your sentence is still on its way.
- You have not spoken, typed or stopped since the answer began, and you
  did not cut the answer.
- It was not told since your last sentence.

These are no promise, and nothing is told for them:

- An offer, or a deed that waits for you or for something else, in any
  sentence of the answer: "isterseniz gönderiyorum", "sorun yoksa
  onaylıyorum", "onayladığınızda iletiyorum", "Lütfen onaylayın. Hemen
  gönderiyorum.", "seçiminizi yapın, iletiyorum", "onayınızı alayım,
  gönderiyorum". ("Lütfen bekleyin" and "bir saniye lütfen" are said with
  the deed. They take nothing away where "bekleyin" or "saniye" stands
  near "lütfen": in the two words before it or the three after it.)
- What the model says it does as a rule: "ben yalnızca yanıtınızı
  iletiyorum".
- An answer with a question anywhere in it.
- What is passed on to you: "yanıtı size iletiyorum", "Claude'un yanıtını
  iletiyorum", "soruyu iletiyorum". So "iletiyorum" counts only with
  something of yours before it ("onayınızı", "seçiminizi", "onayı"), with
  a name that it goes to right before it ("Claude'a iletiyorum", also
  with a word like "hemen" between), or with nothing named ("Tamam,
  hemen iletiyorum."). "Onayı" is not yours with an owner in the two
  words before it: "Claude'un verdiği onayı iletiyorum".
- Words between quotation marks.
- What a session wrote, what you said, or what you are to say: "Claude
  şimdi gönderiyorum diyor", "onaylıyorum dediniz", "onaylıyorum demeniz
  yeterli", "taslakta onaylıyorum yazılı", "onaylıyorum demek istediniz".
  Nothing is judged after such a sentence, after a colon, after "şu,", or
  after a sentence that says the model reads something out ("Taslağı
  okuyorum.").
- A choice of a list that is read out: "Bir, onaylıyorum.", "Birinci
  seçenek onaylıyorum."
- A sentence that goes on with "ama", "ancak" or "fakat" after the deed.
- An answer that says somewhere that something is not so, failed, was
  not done or cannot be done: "kabul etmiyor", "gönderilmedi", "bekleyen
  bir soru yok", "sesle seçilemez", "taslak boş", "araç reddediyor".
- A telling of news.

These lists hold what the model was seen to say, and what readers of the
rule thought of. They are not whole. A sentence of a kind that is not
here can still pass for a promise, and the note then says something
untrue of the answer, though no deed is at stake: nothing was done. One
such kind is known: choices that are read out with no number ("İki
seçenek var. Evet, onaylıyorum. Hayır, reddediyorum."). A real promise is
missed when a word of these lists stands in the answer for another
reason: "Tamam, sorun değil, hemen gönderiyorum."

Some words are not on the list because the model says them of other
things: "yanıtlıyorum" of its own answer, "durduruyorum" of its own
reading, "reddediyorum" of its own no to you. "Açıyorum" is most often
Claude's word in a session that the model reads out.

The rule errs to the side of telling nothing. A note after a deed that
was done could lead to a second "gönder", which sends twice.

What this does not cover:

- A promise with no refusal before it. "Kabul etmiyorum.", and the model
  says "iletiyorum" and calls nothing: nothing is told. The words alone
  are not safe to judge, because the model says the same words of what it
  reads out to you.
- Words and a call in one turn. The model begins to speak, calls the
  tool, is refused, and ends the same answer with "onaylıyorum". The app
  gets that answer in one piece, and cannot tell which words came after
  the call. Nothing is told.
- Only the last answer is judged. "Onaylıyorum.", and then an answer
  about something else: nothing is told.
- The answer after a turn that spoke and called. "Tamam." and the call in
  one turn, the call is refused, and the next turn says "onayınızı
  iletiyorum": nothing is told, though it is a promise. The same holds
  after "Bir bakayım." with a tool that only reads. An answer that is not
  shown does not end this: the next one that is shown is not judged.
- Words that are read still later. What a turn said can be read two
  turns late, or the words stand in one turn and their call in a silent
  turn after it. They can then be judged as said after the call. No deed
  is at stake there: the call was refused.
- A turn whose end the app does not see. A connection that drops in the
  middle of a turn and is resumed sends no end of that turn. And a
  message that you type during a turn that spoke and called cuts it.
  After either, the next promise may not be judged.
- The words are Turkish. An English "I'm sending it" is not judged.
- The rule was measured with Gemini only. A provider that sends the
  first written words of an answer before its sound has every answer
  taken for late words, and nothing is told. The OpenAI provider most
  likely does so.
- The app learns that you speak from the first written piece of your
  words. Where the model hears you itself, that piece comes more than a
  second after you began. A note can go in that time, and two things can
  follow. The model can say "it was not done" after the app has passed
  your new word on. The app's note about its own call follows about a
  second later, and the model then says how things stand. Or the model's
  call for your new sentence is read before the sentence. That call is
  refused, and you have to ask again.
- What the model says to the note is shown as it is. It is not judged
  again.
- A sentence that the app takes for the model's own voice, heard back,
  opens the calls in the note's turn too. That is as with news.
- A promise is dropped when no quiet moment comes within half a minute
  of the refusal, for example while the call was paused.
- News waits while such an answer stands. That is four seconds, and
  longer while a server's answer to your sentence is still on its way.

## Answering a review card by voice

An action that sends, pays or deletes waits at a review card for your OK
(`behavior.confirm_sends`, on by default). In a live call you can give it
without the mouse:

- The card shows a number, such as 47. Say **"evet 47"** or **"yes 47"**
  to approve. A "yes" without the number does nothing: someone else in
  the room may say one.
- A "yes" with a wrong number locks the card. It then takes no spoken
  approval at all, so the number cannot be guessed. Click *Continue*, or
  cancel.
- **"hayır"** or **"no"** cancels. "dur" or "stop" stops the task.

With `confirm_sends = false`, and for a server's own tool that sends, the
card shows no number. It counts `behavior.review_seconds` down and the
action then goes, unless you say no:

- A "hayır", "gönderme", "iptal" or "dur" counts whenever it comes in
  while the card is up, also in its first seconds. Only a spoken approval
  has to be said after the card came up.
- A sentence comes in about two seconds after it is said. So when the
  count is over and your voice was heard while the card was up, the card
  waits before the action goes. For two seconds after your voice was last
  heard it waits, whatever was written down that did not answer the card.
  After that it waits two seconds more for a sentence that has not come,
  and goes on once one is written down that was no "hayır". It never
  waits longer than five seconds past its own time. The card cannot tell
  which of your sentences was written down: one that you said before the
  "hayır" also ends the second wait. A sound that brings no words holds
  the card for the four seconds. Before this, the card waited only the
  first two seconds, and in 1 of 9 such calls of a test set a "hayır" was
  written down a moment later: the message had gone. And before that, a
  card of two seconds could not be refused by voice at all: no sentence
  counted in its first two and a half seconds.
- With `hear_apart` your words take longer, and not always as long. So
  there the card goes by what is still on its way. When the count is over
  it waits for words that are not written down yet, and the action goes
  when they have come and were no "hayır". If they have not come 25
  seconds later, or if nothing can hear you any more, the card cancels.
  It also cancels when a voice while it was up brought no words at all:
  that may have been a noise, or a "hayır" that was not written down. It
  does not go on as if you had said nothing. Say "gönder" once more.
- With `hear_apart` a spoken approval counts by when you began to say it,
  not by when it was written down. A "yes" that you said before the card
  came up does not approve it, however late it is written.
- With `hear_apart` a voice has to be clearly louder than the room to be
  heard. A card must not take a "hayır" that you said low for nothing
  said. So while a card is up, one more connection gets all the sound of
  the room. A "hayır" or a "dur" that it writes down refuses the card.
  Nothing else it writes is used, and it cannot approve a card. When the
  count is over, the card waits while that connection is writing a
  sentence. After a low sound it waits until the connection has shown
  that it was there long enough to begin to write, three seconds at
  most. If a low sound came and no such connection had it, the card
  cancels.
- Each of these connections is asked for a sign of life twice a second.
  One that gives none for two seconds counts as gone, and another one is
  opened. A connection that goes is not opened again by itself: a new
  one has heard nothing of what was said.

What you say while the card is up is for the card. It is not taken as a
request, it is not added to a message you are dictating, and it does not
answer a question of a coding agent. The model hears those words too, so
three things keep it from acting on them:

- What it said while the card waited is not shown. In a test it said "the
  draft is deleted" while the card was still up, and the card was then
  cancelled.
- A tool it called while the card waited is not run. It is told to call
  again if that is still needed.
- It is told which words were for the card, and until you ask for
  something new it cannot save a note. In a test it had saved "the user
  stated 72" after a "yes 72".

## Quiet while it works

The call acts without announcing each step. It finishes a task with `done`,
which is answered silently. After that it says at most one short line, and
anything more is dropped until you speak again or it acts again. Your
microphone keeps streaming while the call waits for the screen after an
action, so you can interrupt in the middle of a task.

## Talking over it: the echo canceller

On speakers the microphone hears the model as well as you, and usually
louder. Sent on as it is, that sound would make the model think it had been
interrupted. So while the model's voice plays, the microphone is held back
from the model, and your words are recognised on your computer: three new
words, or a "stop", cut the voice and go through.

Those words are picked out from under the model's voice. With
`echo_cancellation` on, the voice is taken out first (`src/aec.rs`):

1. **What was played.** The player keeps every sample it hands the output
   device, the silence between sentences too.
2. **Side by side.** The microphone and those samples are both brought to
   16 kHz and put next to each other by counting samples, from the moment
   the call's output opens.
3. **The delay.** The microphone hears the speakers a little later: the
   device's own latency, the air, the buffers. It is found from the phase of
   the two signals over the last two seconds, up to half a second. Until it
   is found the microphone passes as it is, so nothing waits. That takes
   about half a second of the model's first sentence.
4. **The path.** A filter learns the way from the speakers to the
   microphone (volume, room, what is left of the delay) and subtracts what
   it expects of the played sound. It keeps learning while you talk over
   the model, and leaves your own voice as it is.

What comes out goes to the recogniser on your computer, to the level meter
in the bar, and to the model when you cut in. With headphones the microphone
hears no speakers, no delay is found, and the microphone passes untouched.
The same happens five seconds after the echo is gone, when headphones go in
during a call. When the output changes (a Bluetooth speaker), the delay is
found again. A call whose voice plays on your phone is not touched: the
phone's browser does this itself.

The filter is linear. It takes out what the speakers played, not what a
small speaker adds by distorting at high volume. The checks on the words
themselves (is this the model's own sentence?) stay in place behind it.

It is off unless you set it, in **Settings › Live › Echo** or in the config.
It is measured in a simulated room, and on real speakers at a low volume
only. So it stays off until it is measured at a normal volume.

```toml
[realtime]
speak = true                # a silent call has no voice to take out
echo_cancellation = true    # the default is false: the microphone as it is
```

It needs both lines. With `speak = false` the setting does nothing, and
`hear_apart` works only in such a silent call, so the two never meet.

With it on, the microphone of a live call is brought to 16 kHz as it comes
in. `privacy.keep_call_audio` still keeps what the microphone heard, with
the model's voice in it. The log says when the speakers are found
(`echo: the microphone hears the speakers 43 ms later`), and every ten
seconds of the model's voice how much quieter the microphone came out
without it. Numbers, and a probe for your own speakers:
[benchmarks.md](benchmarks.md#echo-cancellation).

## Keep scrolling

“Keep scrolling till I say stop” starts a scroll that goes on by itself, about
ten small steps a second. It stops as soon as you say anything, when the model
does something else, when you move the mouse, when you press Stop, or after
90 s. Say “faster” or “slower” and it starts again at the new speed.

## Checked clicks

Vision models name things well but point at them badly. In our probes Gemini
Live named the right button every time and aimed 240–440 pt away from it.
So every click carries a point *and* the label it means, and macOS
Accessibility checks the point before the mouse moves:

- **On target:** the element under the point carries that label. The click goes
  ahead.
- **A little off:** the best-named element within 160 pt gets the click at its
  centre, and the model is told where the click really went.
- **Far off:** the click jumps only to the one element in the window whose name
  matches the target exactly. A second, merely similar match far away doesn't
  count.
- **On something else:** the click is refused once, and the model is told what
  is really there. The same click again goes ahead.
- **A chess square:** when the target names a square (“e2”, “pawn at e7”) and
  nothing confirms the point, the click goes to the square's centre. That is
  worked out from the board's file and rank labels, so it is right from
  either side of the board.
- **Unknown:** no Accessibility information (canvases, games). On
  a screen that hasn't been checked yet, the [aim check](#the-aim-check) runs
  first. On a checked screen, the click goes where it was aimed and the result
  says it couldn't be confirmed.

A control's name is the start of its label, up to the first comma. After a
click, the call waits up to 2.5 s for the screen to react. A text box taking
focus counts as a reaction. If nothing changed, the model is told so, and its
next `done` is held until it has looked again.

## Finding things by name

Before clicking anything with a label, the live model calls `find` with that
label and clicks at the x, y it returns. Pointing is the weak part, so `find`
reads the position from Accessibility instead of from the frame:

- **One control with the label:** its exact centre.
- **Several with the label** (“View job” on every job card, “Reply” under each
  comment). The middle of the screen says nothing about which one is meant,
  so `find` never picks by that. It goes:
  - by **position**, if the target has one: “second View job” or “last Reply”
    counts the same-named controls top to bottom, left to right. A label that
    really says “First name” is not a position.
  - by **kind**, if the target names one: “the Share button” or “the Search
    field” keeps the button or the field when a link also says “Share”.
  - by **aim**, if the model passed `x, y` with `find`: the one nearest that
    point.
  - by **the task**, with a decider configured: Jev picks one of exactly those
    controls, given the request.
  - otherwise it **lists** their positions, and the model calls `find` again
    with the x, y of the one it means.
- **No such control:** with a decider, Jev looks for it on the newest frame.
  Otherwise the model is told to scroll, or to aim from the frame.

Clicks by name without a point never guess among duplicates either: the
model is asked for x and y.

### Reading the page (optional, faster in browsers)

With **Settings → Find buttons on web pages by reading the page** on, `find`
first asks the browser itself. A short script runs in the visible tab: it
only reads the page and changes nothing. It returns the boxes of the visible
controls that have every word of the label and aren't covered by a dialog.
This takes tens of milliseconds and gives exact positions where the
Accessibility tree is slow or thin. The page is placed on screen through its
Accessibility web area, so zoomed pages land right too.

It is used only when it gives one clear answer: the one control labelled
exactly so, or the only control with those words. Duplicates, no match, or a
browser that can't run page scripts all fall back to the steps above.

- Works in Chrome, Brave, Edge, Vivaldi and Safari, not Firefox or Arc.
- The browser must allow it: **Chrome → View → Developer → Allow JavaScript
  from Apple Events**; in **Safari**, the same item in the Develop menu.
- The first time, macOS asks whether Open Skydive may control the browser
  (System Settings → Privacy & Security → Automation).
- The log says what happened, for example `page: "Apply" is "Apply" at
  (512,340) in Google Chrome, read from the page in 41 ms`, or why it fell
  back.

## Optional: a decision model (Jev) for unsure clicks and done

TypeSafe's [Jev](https://docs.typesafe.ai/introduction) is a decision model. It answers typed questions with probabilities in about a tenth of a second (a little more with a screenshot), so it can sit inside a live call. It is optional, and recommended for the best click accuracy: in the end-to-end run below it turned 0/3 clicks on unnamed icons into 3/3. With a key set, the app asks it in four places. Its answer is used only when it is sure. Otherwise, after 1.5 s without an answer, or without a key, the rules above decide as before.

1. **Which element a click means.** The app asks when the name rules are unsure: the point is off its target, the thing under it has another name, or nothing there can be read. Jev picks from the named controls near the point, nearest first, or "none of these: click where it aimed". It sees your request and the name the model gave, and its pick counts at a confidence of 0.7 or more. Clicks already on their target never ask.
2. **Where the target is on the screen.** When nothing at the point can be read (icons, canvases, unnamed buttons), the same question also carries the newest screenshot. Jev says whether the target is on it (used at 0.7+) and boxes it (used at 0.5+, and only if the box is control-sized). The click then goes to the box's centre. TypeSafe calls image questions experimental. Screenshots are sent only for these clicks.
3. **Whether it's really done.** After a click that couldn't be confirmed, or one that changed nothing, the model's `done` waits for Jev to look at the screen:
   - at 0.8 or more that it's done, it goes through without the slower advisor;
   - at 0.3 or less, the model is told the screen doesn't show it and to finish or fix it;
   - anything in between goes to the rule above (hold once).

   Each `done` is checked once.
4. **Whether a phrase was meant for it.** Spoken input between tasks that isn't clearly a request (a call, a TV, someone in the room) is asked about as text; below 0.2 it is ignored, and the chat says so.

It can't make a click riskier than the rules would. It never lets a click through that the rules refused, and a click on close, delete, remove, discard, trash, quit, unfollow, unsubscribe, leave, log out or sign out is never moved more than 24 pt on its say-so: such buttons come many to a name (every tab has a "Close").

It is off unless a key is set. The easy way is **Settings → Decision model (Jev)**: tick the box, paste the key, press *Save key*, then *Save*. *Check connection* sends one tiny question and shows how long Jev took to answer, or why it failed. Or in the config:

```toml
[decider]
api_key_file = "~/.config/open-skydive/typesafe.key"   # or api_key_env = "TYPESAFE_API_KEY"
# Through OpenRouter instead (element picks only: images reach Jev only through TypeSafe's API):
# base_url = "https://openrouter.ai/api"
# model = "~typesafe/jev-latest"
# api_key_env = "OPENROUTER_API_KEY"
```

Optional: `min_confidence` (0.7) and `timeout_ms` (1500).

Measure it on your own key:

- `TYPESAFE_API_KEY=… cargo test --release jev_probe -- --ignored --nocapture` replays clicks that went wrong in real calls.
- `PROBE_FRAME=shot.jpg PROBE_TARGET=Like PROBE_SPOT=0.33,0.52 cargo test --release jev_box_probe -- --ignored --nocapture` boxes a target on a screenshot and says whether the right spot is inside the box.
- `PROBE_AFTER=after.jpg PROBE_BEFORE=before.jpg PROBE_REQUEST=… PROBE_SUMMARY=… cargo test --release jev_done_probe -- --ignored --nocapture` asks whether a screen shows the task done, with and without the screen before.
- `PROBE_PHRASES="open my mail|no, I already sent it" cargo test --release jev_addressed_probe -- --ignored --nocapture` says which phrases would be taken as meant for the agent (it reads `[decider]` from your config).
- `cargo test decider` runs the 18 offline tests, no key needed.

The results, with every timing, are in [benchmarks.md](benchmarks.md#the-decision-model-jev).

Every answer is in the log: `decider: "Close": Answer { … } -> Some(Pick(Aim)) in 104ms`, `decider: done "Liked the post": 0.12 in 310ms`.

## The aim check

On a screen with no Accessibility names, nothing can correct a click, so
everything depends on the model's aim. Its first points on a new screen are
often hundreds of pixels off. After it has pointed at two named things on that
same screen, it lands within a few pixels. So the first unconfirmed click on
each new screen is held:

1. The click is held, and the model is told it hasn't been clicked yet.
2. Two short, unique texts on the screen are picked from Accessibility: the one
   nearest the aim, and one at least 150 pt away, so both axes are covered.
3. In two turns of their own, the model is asked to `point` at each one. After
   each, it is told where the text really is (“you pointed 22 right and 0
   above of it”). It says nothing during this, and anything it does say is
   dropped.
4. It is asked to click its target again, and the screen (app plus window
   title) is marked as checked.

The check costs about 1.8 s per new screen. On the plain chess board it raised
hits from 50% to 91% (benchmarks.md has the details). If you speak, the check
is cancelled, and it gives up after 20 s.

## Not repeating itself

- After a click that changed the screen, the same click on the same target is
  held once if it comes again within 2.5 s. The model is told to look at the
  newest frame first and click again only if the first click didn't work.
- Pages open in the browser in front, unless you named another one.
- Advice from the advisor never carries pixel coordinates, so the model can't
  copy a stale point.

## The model's notes to itself are not shown

What you read is the record of what the model said, and now and then the
model says a note about its own work. Two kinds are kept from the screen:

- Text that the model writes into its turn beside the sound is its
  thinking, or a tool call that it wrote out. None of it is shown.
- A sentence in which the model speaks of one of its tools, such as "I will
  use the `done` tool to complete the task." after "Gönderildi.", is left
  out of the line. The rest of the answer stays.

The second is narrow on purpose. A sentence is left out only when it has
the English "I" as a word, has the name of one of the call's tools between
backticks, and has "call" or "use" right before that name or "tool" right
after it. A terminal may show `find`, which is also the name of a tool: a
sentence that only reads it from the screen stays. Of 6922 recorded
answers, seven were changed by this rule, and all seven held such notes.

## When it is stuck: the advisor

A refused click, clicks that change nothing, or a `done` that hasn't been
proved are signs the call is stuck. The advisor, a stronger chat model, then
gets the screenshot, your request and the last 8 steps, and answers with the
next step in words. The model can also ask it with `think`. Each consultation
takes several seconds, so it happens at most twice per request, plus once more
when the model asks.

## Learning from its mistakes

Mistakes the checks catch are written to `lessons.json` next to the config: a
click that changed nothing, a click that missed, and a `done` that hadn't been
proved. The 8 most recent go into the next call's prompt, and the file keeps
60. Delete it to start over.

There is also a bundled skill, [`recovering`](../skills/recovering/SKILL.md).
It tells the model what to do when an action didn't work: look again, try
another way, and don't repeat what failed.

## From your phone

A call can also run from your phone: the phone's microphone and speaker take the place of the Mac's, and the screen shows on the phone. While the agent talks, the phone's microphone is held back so its own voice doesn't cut it off; tap the orb to cut in. See [phone.md](phone.md).

## Away from the Mac: staying awake, lid closed

While a task or a live call runs, the app keeps the Mac from sleeping (`caffeinate`, tied to the app so it can't outlive it). It lets go a minute after the work ends. Settings → Behavior → *Keep the Mac awake while it works* turns this off.

A closed lid puts a Mac to sleep whatever an app holds. **Settings → Behavior → Keep working with the lid closed** turns system sleep off (`pmset -a disablesleep 1`). macOS asks for your admin password; the app never changes this by itself. While it is on:

- the Mac doesn't sleep at all, even closed in a bag, until you switch it off: keep it on power;
- if the Mac locks when the display turns off (System Settings → Lock Screen), the agent can't get past the lock screen.

With the lid closed and no monitor plugged in, macOS has no display left. So while the lid is closed and the agent is working (or a phone is connected), the app adds a virtual display in software, the size of the built-in one. macOS moves the desktop onto it, and the live feed and the phone follow it. It goes away when the lid opens. It uses a private macOS API (`CGVirtualDisplay`, as DeskPad and BetterDisplay do). If a macOS update removes that API, the log says so, and an HDMI dummy plug does the same job.

## Long calls: keeping the request in view

A live model has a fixed context window. Every screen frame costs it a few
hundred tokens, so a call fills the window within minutes. Gemini then drops
the oldest turns, and the request you made at the start goes with them. Left
alone, the model carries on without knowing what it was asked to do.

- **Unchanged screens aren't re-sent.** A frame goes out when the screen
  changes, after each action, and at least every 10 seconds. An idle screen
  no longer uses up the window.
- **The request comes back after a trim.** When the context shrinks by a
  quarter or more, the oldest turns were dropped. The next tool result then
  carries a reminder: your request and the last four steps.
- **The picture of the screen comes back too.** See the next section.
- **A reset doesn't lose the task.** If the connection has to start a fresh
  session in the middle of a request, the new session is told the request and
  the steps already done, and carries on. It doesn't ask you to repeat it.
- **The log shows it:**
  - `gemini: context at 30000 tokens (VIDEO 26000, AUDIO 3200, TEXT 800)` at
    every 10k;
  - `gemini: context full, oldest turns dropped (…)` when old turns are cut;
  - `realtime: sent N screen frames, held back M unchanged ones` at the end.

## Long calls: keeping the screen in view

The model sees the screen only in the pictures it was sent. On a screen that
does not change, the only picture is an old one, and it goes when the server
drops the oldest turns. The server does not take a picture that looks like
the one before it, also when that one is gone from the context. So the frame
that goes out every 10 seconds does not bring the screen back.

What a call did after its only picture was dropped:

- Of eight questions about the page on the screen it answered none right.
- It said that nothing of the kind was on the screen, or made an answer up.
- It tried to ask a Claude Code session, to open a browser and to look into
  the mail. The call ran with hands off, so none of that happened.

The app now reads from the server's reports whether the context holds a
picture:

- **When it holds none**, an empty picture goes out and, a second and a half
  later, the screen's. The server takes both, and the model sees the screen
  from the user's next turn on. The one turn in which the drop happened is
  still answered without a picture.
- **Before that happens**, the same two go out when the newest picture is
  20,000 tokens of talk back. The server keeps about half of its window, so
  a picture that young is not dropped.
- **When the reports never show a picture** for a minute and a half, the app
  stops sending for them. Each picture costs about 550 tokens.

| Call | Small numbers read from the page |
|---|---|
| The picture was dropped, and nothing sent again | 0 of 8 right |
| Old turns dropped many times in 13 minutes, with this | 13 of 14 right |

The log shows `gemini: the context holds no picture of the screen any more`
or `the newest picture of the screen is far back in the context`, and then
`live: the picture of the screen goes to the model again`.

## What to expect

- Named controls in browsers and Mac apps (buttons, links, menus) are found by
  name, and wrong clicks are refused.
- Unlabelled surfaces such as boards, canvases and maps depend on the model's
  aim. The aim check makes the first click on each screen reliable in most
  sessions, but not all: the worst session in our runs still missed 2 of 8.
- Experimental: OpenAI Realtime gets the same tools and checks, but most
  measurements here are on Gemini Live.
