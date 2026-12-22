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

## The exact words: `read_screen`

The model can call `read_screen`. It gets the text of the window in front
from the accessibility tree, from top to bottom, exactly as written, up to
6000 characters. Text scrolled out of the window is left out, and so is what
is typed in a password field.

The model calls it when it cannot read the frame. In our runs it did not
call it when it believed it had read a number right, so `read_screen` does
not replace `media_resolution`.

Some windows do not offer their text: a canvas, a game, some drawing apps.
The model is told so and reads the frame. For a terminal in Rex the Rex tools
read better (see `integrations/rex`).

## The language of the answer

When `realtime.language` is not English, the prompt names the user's
language and says to answer in it also when the screen is in another one.
Asked in Turkish about an English page, the model answered in English about
half the time before, and in Turkish in 10 of 10 answers after.
