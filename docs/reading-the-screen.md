# Reading the screen in a live call

In a call the model sees the screen as a picture, 1280 pixels wide. Three
things decide how well it reads the words in it.

## How finely it looks: `media_resolution`

```toml
[realtime]
media_resolution = "high"   # "low", "medium" or "high"; unset leaves it to Gemini
```

With "high", Gemini looks at each frame in more detail. We showed the model a
page with text 8 pixels high and asked for a number on it, "320 px":

| Setting | Read it right | Tokens for one frame |
|---|---|---|
| unset | 0 of 7 | 260 |
| "high" | 4 of 4 | 551 |

Without it the model said "520" or "500", and it did not know that it had
misread. Text 10 pixels high and larger was read right at every setting. A
frame takes about twice as much of the context with "high".

### On a screen the size of a laptop's

The same was tried through the app itself, with a picture of a whole screen
(2940 pixels wide, as a 14-inch laptop gives) in place of the screen. The
app made it 1280 pixels wide, as it does with every frame. With "high" the
model was asked about four things on it, twice at each of three widths:

| What it was asked for | Size of the text | Read right |
|---|---|---|
| An amount in a table | 13 pt | 6 of 6 |
| A time in a small line under it | 11 pt | 6 of 6 |
| A version number in a tiny line at the bottom | 9 pt | 6 of 6 |

`capture.image_width` of 1600 or 1920 read no better than 1280, so there is
no reason to raise it. A file name and a line number in a terminal's error
were asked for last; the two answers that came before the run ended were right.

## The exact words: `read_screen`

The model can call `read_screen`. It gets the text of the window in front
from the accessibility tree, from top to bottom, exactly as written, up to
6000 characters. Text scrolled out of the window is left out, and so is what
is typed in a password field.

The model calls it when it cannot read the frame. In our runs it did not
call it when it believed it had read a number right, so `read_screen` does
not replace `media_resolution`.

Measured on real windows in front, a few times each: a browser gave about
5000 characters in 60 lines, a chat app about 4500 in 60 lines, each in a
quarter of a second.

Some windows do not offer their text: a canvas, a game, some drawing apps.
The model is told so and reads the frame. For a terminal in Rex the Rex tools
read better (see `integrations/rex`).

## The language of the answer

When `realtime.language` is not English, the prompt names the user's
language and says to answer in it also when the screen is in another one.
Asked in Turkish about an English page, the model answered in English about
half the time before, and in Turkish in 10 of 10 answers after.

## What you read is a transcript

In a silent call (`realtime.speak = false`) the words on the screen are a
transcript of what the model would have spoken. The model reads "14:37" and
"src/cart.rs" right. The transcript then often writes a thing the way it is
said, and not the way it is written:

| On the screen | In the transcript |
|---|---|
| 14:37 | "14 37", "14.37", or "on dört otuz yedi" |
| 4.18.2 | "4.18.2" in about half the runs, else "4 nokta 18 nokta 2" |
| src/cart.rs, line 214 | "src slash cart nokta r s dosyasının iki yüz on dördüncü satırında" |
| E-4071 | "E tire 4071" in about one caption in four |

### What the app writes back

The app writes a mark that was said, where the words around it show what it
is (`src/text.rs`):

| The transcript | The caption |
|---|---|
| "dört nokta on sekiz nokta iki" | 4.18.2 |
| "src slash cart nokta r s dosyasının iki yüz on dördüncü satırında" | src/cart.rs dosyasının 214. satırında |
| "src slash shipping slash old tire api nokta ts" | src/shipping/old-api.ts |
| "nokta github slash workflows slash ci tire linux nokta yml" | .github/workflows/ci-linux.yml |
| "POST slash api slash checkout" | POST /api/checkout |
| "feature slash kargo tire takibi branch'indesiniz" | feature/kargo-takibi branch'indesiniz |
| "Hata kodu E tire 4071" | Hata kodu E-4071 |
| "saat on dört otuz yedi'de" | saat 14:37'de |
| "yüzde bir virgül dört" | yüzde 1,4 |
| "iki bin yedi yüz otuz lira" | 2730 lira |

- **A dot** between numbers, and before a known file ending.
- **A slash** before a path, after the method of a request, and in the name
  of a branch. "Bölü" between two numbers stays a word.
- **A hyphen or an underscore** ("tire", "dash", "underscore", "alt çizgi")
  inside a path, in the name of a branch, and in a code such as E-4071.
- **A colon** in a time of day after the word "saat".
- **A number said in words** is written in digits. A number said digit by
  digit, and a small number that is also an everyday word, stay words.

A sentence that only holds such a word stays as it is: "araya bir tire
koy", "kritik nokta şu".

**A name the call has read.** The transcript also drops marks without a
word for them: "src auth session ts". Marks that were not said cannot be
guessed. But where the call read that file's name a moment before, the
caption gets it as it was read: src/auth/session.ts. The call reads names
in a tool's result, in the text of the window in front, and in the news of
a server such as Rex.

### What can still be missing

- A mark that was not said, in a name the call has not read: "feature kargo
  takibi branch'indesiniz", "package json", "API KEY" for `API_KEY`.
- A transcript that got the words wrong: "src bölü cart noktasına uzantılı
  dosyada" for `src/cart.rs`.

Counted over the 5655 captions of the eval's runs, with the rules above: 14
still hold a mark as a word.

Two other ways were tried and did not work:

- The provider's formatted mode for this transcript wrote the numbers out
  in words ("on dört otuz yedi").
- Telling the model to show exact things with the `say` tool, which shows
  its text as written: it did so for one answer in four, and then spoke the
  answer as well.

For the exact text, look at the screen itself.

## The words show while they are said

The transcript comes at the pace of speech, also when the voice is off:
about three words a second. A reply was first shown only once it was
complete, so the screen stayed empty for as long as the reply would have
taken to speak.

| Reply | Whole reply shown after | First words shown after |
|---|---|---|
| What a session did, 24 words | 10 s | 1 s |
| What a session is doing, 18 words | 9 s | 1 s |
| Claude's answer to a message, 22 words | 11 s | 1 s |

Now a reply is shown from its first words on:

- In the chat, one line grows with the words. The whole reply takes its
  place at the end.
- The caption on the screen shows the end of the reply, the newest 150
  characters, and stays there when the reply is complete.
- Words that are not for you are not shown this way either: what the model
  says while you dictate a message, during a review card, or after a task's
  last line.

