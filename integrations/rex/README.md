# Rex sessions for Open Skydive

`rex_mcp.py` is a small MCP server. It lets the model work with the terminal
sessions in [Rex](https://www.superlogical.com/rex) through the `rex` command.
Most of those sessions run Claude Code, so in a call you can say:

- "Go to the payment page tab."
- "What did Claude say in the login session? Sum it up."
- "Which session is waiting for me?"
- "Tell Claude to fix the card field first, then run the tests."

Without it the model has to read small terminal text from a screenshot and
guess which key switches a tab.

## What you can say

The sentences are Turkish here, as in the calls this was built in. The
English words the server listens for work the same way ("send", "yes",
"stop Claude").

| You say | What happens |
|---|---|
| "Hangi session'lar açık?" | The sessions are listed: what each runs, and which one waits for you. A finished session whose answer ends in a question counts as waiting too. With more than twelve open you are told how many there are, how many wait for you and how many are at work. Those that wait are named, with what each prompt asks when three or fewer have a prompt open. |
| "Login session'ına geç", "checkout-tests tab'ına geç" | That session comes to the front in Rex. You name it by its title or by the name of its tab in Rex. |
| "bir öncekine dön", "geri dön" | The session you were at before this one comes to the front. |
| "sonraki tab'a geç", "soldaki tab'a geç" | The tab after the one you are at comes to the front, or the one to its left. |
| "O session'da en son ne oldu?" | You are told what Claude did there, and what it waits for. |
| "Login session'ı şu an ne yapıyor?", "notes tab'ında en son ne oldu?" | The same for a session you name. See "Asking about a session by its name". |
| "Login session'ına şunu yaz: testleri çalıştır" | A message is begun in that session, with your words. Without a name it goes to the session you last worked with. |
| any sentence after that | It is added to the message. "Şunu da ekle: ..." does the same. |
| "onu çıkar", "mesajı sil", "baştan yaz" | The last piece is taken out, the message is deleted, or you begin anew. |
| "vazgeç, gönderme", "iptal et" | The message is removed at once. |
| "gönder" | The message is sent. With several waiting: "login olanı gönder". It also sends a message you typed into Claude Code's prompt by hand. |
| nothing | When Claude has finished, or asks something, you are told without asking. |
| "evet", then "gönder" | Your answer to a question Claude asked in its text, as a message. |
| "evet", "hayır", "üç" | Your answer to a permission prompt or a plan. |
| "mavi", "muz ve kivi", "tamam" | Your answer to a question with choices: one by its name, several, and "that is all". |
| "Claude'u durdur" | Claude's work in a session is stopped. |
| "hayır", a moment after "gönder" | If the message has gone already, you are told so, and Claude is stopped there. |
| "ESC'ye bas", "diyaloğu kapat" | Escape is pressed once in the session you have in front. |

Each row has a section below, with what the server refuses and why.

## Tools

| Tool | What it does |
|---|---|
| `sessions` | Lists every terminal: number, title, program, state, group, folder. When your sentence asked about one session by its name, the list ends with what `read` gives for that session. |
| `show` | Brings one to the front in Rex. |
| `read` | Returns the newest text of one, for the model to sum up. |
| `draft` | Adds text to the message in one's prompt. Does not press Enter. |
| `send` | Presses Enter on the draft, when you said to send it. |
| `answer` | Answers the question one asks, with the choice your words pick. |
| `interrupt` | Stops Claude's work in one, as the Escape key does, when you said so. |
| `on_user_said` | Not for the model. The app calls it with each sentence you say, with `echo` when it doubts its record of the sentence, and with `at_card` and `tool` when the sentence approved the app's review card for a call to that tool, or with `refused` too when you refused that card. For a word that sends, it answers with the `send` call for the app to make, and for an answer to the one question you were just told of, with the `answer` call. |
| `on_tick` | Not for the model. The app asks it for news every two seconds. |
| `names_to_hear` | Not for the model. The app asks it before a call for the names you may say: the groups first, then the name of every tab, then the titles, each time the sessions that reported last first, without the words this server acts on. A name with a sign in it is given as its parts: "payment-webhook" as "payment webhook", because you say one part of it. The app takes only the first words of the list, so with many tabs their names are heard before any title. |

## Dictating a message

You say what Claude should be told, in pieces, with pauses. A message heard
wrong and sent to a coding agent can do damage, so it is written first and
sent only on your word:

1. "Tell Claude ..." opens a draft: the model calls `draft`, the text goes
   into the session's prompt without Enter, and the session comes to the
   front.
2. While the draft is open, every sentence you say is added to it. Open
   Skydive passes each sentence to the server (`on_user_said`), so a piece
   is not lost when the model takes it for a request to itself. For each
   piece the chat shows a line at once: `added to the message in 1. "..."`.
   The model's own words about a dictated piece are not shown, so this
   line is how a silent call tells you where the piece went.
3. The message is made of your words. The model may mend a word that was
   heard wrong: its wording of a piece takes the place of what was heard
   when it has as many words. Anything else it sends is left out: a longer
   "fix", a sentence of its own, a new order. It adds a piece only when the
   app left your sentence to it, which is after a minute without a new
   piece, or when you asked for a change. A sentence left to it is added
   only to that draft, and only when what the model writes is that
   sentence: as long as it, give or take a word, and with most of its
   words.
4. Pieces are set apart by a full stop when the piece before ends in no
   mark.
5. "Gönder" or "send" sends it. The server hears the word and names its
   `send` tool, and Open Skydive makes that call itself: see "Sending on
   your word" below.

The first piece is made of your words too, when your sentence opens the
message with words such as "şunu yaz":

| You say | The message begins with |
|---|---|
| "Login session'ına şunu yaz: testleri çalıştır" | "testleri çalıştır" |
| "şunu yaz: sonra sonucu özetle" | "sonra sonucu özetle" |
| "Claude'a şunu söyle: bitince haber ver" | "bitince haber ver" |
| "ekrandaki hatayı yaz ve düzeltmesini iste" | what the model writes: the error from the screen, and the request |

The opening words are "şunu", "bunu" or "şöyle" with "yaz", "ekle",
"söyle", "sor" or "ilet". What you said after them is the message's
beginning, whatever text the model sends for it. The model may mend a word
that was heard wrong, as in a later piece. In calls it had written other
things there for "şunu yaz: sonra sonucu özetle": the error text from the
screen, the opening words themselves, and once an example from the tool's
own description. Each time your "gönder" then sent that.

Before the opening words only the session may be named. "Slack'te şunu
yaz: ..." and "README'ye de bunu yaz, sonra commit et" open no message
here: the model decides what they ask for. Without opening words the text
is the model's, as it is when you ask for a thing from the screen.

A piece you add with such words goes in without them: "şunu da ekle:
sonra commit et" adds "sonra commit et".

When it is also clear where the message goes, the server begins it itself
and does not wait for the model. The chat shows a line at once:
`a message is begun in 1. "...": "..."`. Where it goes is clear in these
cases:

| Your sentence | The message goes to |
|---|---|
| names one session by a word of its title ("Login session'ına şunu yaz: ...") | that session |
| says the whole name of a tab ("shop api tabına şunu yaz: ...") | that tab, also beside a tab called "shop web" |
| names none ("şunu yaz: ...", "ona şunu söyle: ...") | the session last shown, read or written to in this call |
| "Claude'a şunu söyle: ..." | that session if it runs Claude Code or Codex, else the only one that does |
| "terminale şunu yaz: ..." | that session if it is a shell, else the only shell |

In calls the model let such a sentence pass one time in three. It told the
news of a session once more, or did itself what the message asked ("bunu
bana kısaca açıkla"). Nothing was written, and your "gönder" found no
draft.

A word of a name counts when it has four letters or more, begins like a
word of one session's names, and of no other's. With a word for a tab or a
session after the name, two more things count. A shorter word counts where
it is a whole word of that session's names: "api" beside "billing", "v2"
beside "depo". And the whole name of a tab names that tab, as it does for
"shop tab'ına geç": "db v2 tabına şunu yaz: ...", with a tab called
"db-v2". In a real Rex, 21 of 59 named tabs were not found by their own
whole name for a message before this. Twenty of them had a word under four
letters. All 59 are found now.

In every other case the model deals with the sentence as before: a name
that fits no session or two of them, no session worked with yet, a session
that is asking something, or one where a draft waits already. The model
may still mend a word of the first piece. If it begins the same message in
another session, that is refused.

If you say "şunu yaz: ..." for another app and name no app, the words go
into the Rex session you last worked with. They are not sent. Say "sil" to
remove them.

While a draft is open, say only what belongs in the message, or one of
these:

| You say | What happens |
|---|---|
| "gönder", "tamam gönder", "send it" | The draft is sent. |
| "vazgeç, gönderme", "iptal et", "mesajı sil" | The draft is removed at once, without the model. See below. |
| "gönderme", "mesajı gönderme", "henüz gönderme", "don't send it" | The draft stays as it is, and nothing is added to it. A "gönder" from before sends nothing. |
| "sil", "onu sil" | The model deletes the draft. |
| "düzelt: ...", "hayır, ...", "son cümleyi sil" | The model changes the draft. |

A message for a coding agent is full of "fix this" and "delete that line".
Such a sentence is a piece of the message: "önce bunu düzelt" is added like
any other. A sentence is about the draft only when it opens with "hayır",
"sil", "düzelt", "değiştir" or "iptal", when it asks to write it again
("baştan yaz"), or when it is short and names the message or a part of it.

A verb at the head of a sentence, or "iptal", opens one about the draft
only in these cases:

- it stands alone or before a sign: "Sil.", "Düzelt: ...";
- "et" or a word such as "onu" follows it: "iptal et", "cancel it";
- the sentence names the message or a part of it: "delete the last
  sentence".

So these are pieces of the message: "delete the unused imports", "change
the port to 8080", "iptal butonunu sola taşı". "Mesajı" after a word that
says which message is one of the work, and the sentence is a piece too:
"hata mesajını düzelt", "commit mesajını değiştir", "fix the error
message". Before, each of these was left out of the message.

A sentence that gives the whole message up, and says nothing else, removes
it on the word: "vazgeç, gönderme", "iptal et", "vazgeçtim", "mesajı sil",
"hepsini sil", "cancel it", "onu iptal et lütfen", "discard it". A
"gönderme" alone does not: you hold the message back, and may want to add
to it. With "sil" it does: "gönderme, sil". With "onu" or "bunu" beside
them the model reads the sentence, because you may mean the last piece:
"gönderme, onu sil". The server names its `draft` tool for Open
Skydive to call at once, as it does with `send` for "gönder", and you read
`Mesaj siliniyor (1. "Fix the login bug")`. In a test call the model had
answered "taslak temizlendi" to such a sentence and made no call. The
message stayed, and the question the user asked next was added to it.

The sentence has at most four words, and each of them is one of a few. A
word that deletes counts only with a word for all of the message beside
it: "sil" alone and "son cümleyi sil" stay with the model, which reads what
is meant. "Hayır" stays with it too, because it may be a reply. The `draft`
tool decides by its own rules, as for a call of the model's: only what the
server wrote is taken out of the prompt, and a message you typed by hand
stays.

After a minute without a new piece the draft stays in the prompt, but what
you say next is no longer added to it.

In a long call the app may write a short "gönder" down as something else.

- "Gönderildi.", "Mesaj gönderildi." and "İletildi." are known and send.
- A sentence close to what the model itself said a while ago is marked by
  the app as in doubt (`echo`). It is not added to the draft and does not
  count as your word to send or to answer. The model may not add it
  either. You are shown a line that says so. Say it once more: the app
  takes a sentence that comes twice in a row.
- Any other sentence is added to the draft like a piece you dictated, and
  nothing is sent. When the sentence has a word like "gönderildi" or
  "iletildi" in it, the line in the chat says the way out: say "onu çıkar"
  and then "gönder".

The model's claim that you said "gönder" never sends a draft and never
takes a sentence out of it.

Sometimes the model calls `send` at the first sound of your "gönder",
before the app has the word. The app's review card for that call is then
up when the word arrives, and the word approves the card. Without more, the
draft stayed unsent: once in twenty-four messages of a long call.

The same happens when the model calls `send` a moment before you say
"gönder": the card of its call is up when your word comes.

The app passes the sentence that approved a card on to this server, with
`at_card` and the name of the tool the card was for. This server takes one
thing from it:

- A word that sends, said at the card of `send`, lets that one call send.
  It counts once and for five seconds.
- A yes at a card ("evet", "tamam") is consent to the card and nothing
  more. It sends nothing and answers no question of a session.
- Nothing said at a card is added to a draft.

### Sending on your word

When you say "gönder", the server works out which message the word is for:
the one draft that waits, the one you are dictating, the one whose session
you name ("login olanı gönder"), or what stands typed in the prompt you are
at. It answers Open Skydive with a `send` call for that session, and the
app makes the call at once. It does not wait for the model.

The app's review card comes up first, as it does for a call of the
model's. It shows where the message goes and how it begins:
`Gönderiliyor (1. "Fix the login bug"): "testleri çalıştır"`. With
`behavior.confirm_sends = false` the card counts down
`behavior.review_seconds`, and the message goes unless you say "hayır" or
"dur" in that time. A card that you refuse uses up your word: the message
stays in the prompt, and it goes when you say "gönder" once more.

A message that is made of your own words goes as soon as you say the word.
A text that the model wrote or changed in the last two seconds does not:
you have not read it yet, and the word names no message then.

When the word names no message, the server names no call. The model then
calls `send` as before, and the refusal tells you why nothing went: more
than one message waits, you spoke to another app a moment ago, or nothing
is written. An older Open Skydive that does not make such calls gets none
either.

In a test set about one "gönder" in eight got no `send` call from the
model. The message stayed in the prompt, and the model said that it had
gone.

#### The word at the end of a sentence

You often say the last piece and the word in one breath: "Sonra commit et.
Gönder." The app writes both down as one sentence. The server takes the
first part into the message and the word as the word:

| You say | What goes |
| --- | --- |
| "Sonra commit et. Gönder." while you dictate | the message, with that piece at its end |
| "Şunu yaz: testleri çalıştır. Gönder." | a new message with those words |
| "Evet. Gönder." after Claude asked something in its text | "Evet" |
| "Bu kadar. Gönder." while you dictate | the message as it stands |

The word counts only as a sentence of its own, at the very end, of at most
three words. "Bitince raporu gönder." is a piece of your message, and so is
"Raporu hazırla. Müşteriye gönder."

While another app is in front, or right after you spoke to one, a message
that begins with such a sentence does not go with it. It waits in the
prompt without the word, and goes when you say "gönder" once more. A
message that you are already dictating still goes.

A closing remark right before the word is for the assistant and stays out
of the message: "tamam", "oldu", "bu kadar", "bitti", "that's it" and a few
more. The list is closed. Said with no word after it, such a remark is
dictated like any other sentence.

Before this, the whole sentence went into the message with "Gönder." at
its end, and you had to take it out and say the word again.

### A message you typed yourself

"Gönder" is about what you see in the prompt, whoever typed it. When this
server has no draft in a session, and text stands typed in the prompt of
Claude Code there, your "gönder" presses Enter: after the app's own card
for `send`, which counts a few seconds down and goes unless you say no.

In one call the user had a message in the prompt and said "gönder" in five
sentences. Each got "nothing is drafted". The model then wrote the message
anew over the user's own, pressed Enter itself, and the app's card for
that key waited for a spoken number.

What it does not send:

- What Claude Code draws in an empty prompt: a hint at the start, and
  after an answer a message it suggests you send next ("evet, muz ekle").
  Both are drawn dim, and the server reads the prompt with its control
  sequences to tell them from typed text. Sent on a "gönder", Claude
  would answer itself.
- Anything in a shell: there Enter runs what stands in the line.
- Anything while the session asks you something: Enter would answer it.
- A message in a session you are not at, unless your sentence names it
  ("login olanı gönder"). And after you spoke to another app, the session
  has to be named as well: your "gönder" may be for that app.
- A text that was typed or changed after your word. When you say
  "gönder", the server notes the session you are at and what stands
  typed there, to the letter. Only that text goes, in that session: the
  model can bring another session to the front before it calls `send`,
  and anyone can type in between.
- Anything on a word that was said for a draft, or after a write of the
  server's own failed and may have left a part of a text in the prompt.
- A prompt where typed text and dim text stand together, or with a
  control sequence the server does not know: there it cannot be sure
  what was typed, and nothing counts as typed.
- Anything that is not Claude Code's own input box: a rule, the line
  with the mark at its very start, a second rule, and the status below.
  The same mark stands in other places, and Enter does something else
  there. In shell mode the box begins with "!", and Enter runs the line.
  A dialog marks the choice it is on, and reports itself as at rest. The
  list of commands below the box marks one of them. In each of these
  nothing is sent.

  The top rule of the box may carry a label: rules from the left edge, a
  space, the label, a space and one rule ("──────── side-note 2 ─").
  Claude Code 2.1.358 draws one in some sessions. The server knew the top
  only as a row of nothing but rules, so in those sessions it found no
  box: text that you had typed there was not sent on your "gönder", and a
  draft was checked before Enter by its start alone. Your "evet" to a
  question that Claude asked in its text was not written into the
  prompt there either, because the server could not tell that the
  prompt was empty. On real screens that was so in seventeen of
  thirty-nine sessions at rest. The rule under the box carries no label.

  A box under a plain rule is read first, and as it always was. Only
  where that reading finds no box is a box under a label looked for. So
  on a screen where the server found a box before, it finds the same
  box now. It found none under a label, so each rule for such a box is
  a strict one. Where one of them fails, no box is found, as before
  this change. Each of them held on the real screens that were counted:

  - The bottom of the box is the last plain rule on the screen, and it
    begins at the left edge. Under it stand only the rows of the
    program's status: one to three, none of them empty, each exactly
    two columns in. Under 35 real boxes stood two or three such rows,
    and one stands there in a default setup. Anything else under that
    rule means that the box above it is an older picture: no row at
    all, four rows, a row further in, a dialog, a panel, more rows of
    the session.
  - The top is the last row above that rule that can be a top, and it
    carries a label and begins at the left edge. The line of the mark
    stands right under it.
  - Every row of your text after the first stands two columns in or
    more, and none is empty. A real session drew a text of several rows
    so: with two spaces, or with a move of the cursor to the right.
  - Every row from the top down holds, beside its text, only colours
    and moves of the cursor to the right. Any other sequence, of any
    shape, and any control character (a carriage return, a backspace, a
    tab) may put the text elsewhere than it reads. With one of them in
    such a row, before its first character or after it, no box is
    found. A move to the right with a count of 0 moves one column, as a
    terminal moves. A colour sequence that turns hidden text on is no
    colour here: a terminal draws nothing for the text after it.
  - No row above the top begins as the first row of a box does: with
    the mark, or with the "!" of shell mode, and a no-break space. Such
    a row is an older picture above the live box, or the start of one
    box that holds all these rows. The screen does not say which. On 45
    real screens 38 rows began so, each right under the top of its box,
    and none above another. An older message of yours on the screen
    begins with the mark and a plain space.
  - No row above the top holds any such sequence or control character
    either. One sequence is let through there: the link that Claude
    Code puts around a piece of text in its answers. It moves nothing.
    A link with a control character inside it is no link: a terminal
    may end it there, and what follows is then text.
    A row with a mark and another sequence may be drawn as the first
    row of a box, whatever stands in front of the mark as the row is
    written. And a sequence in a row with no mark may change how the
    rows under it are drawn.
  - Where a rule asks whether a row begins with the mark, the row is
    taken as a terminal draws it. A zero-width space, a soft hyphen, a
    combining mark or a vowel of Hangul gets no column, so it is passed
    over.
  - No row above the top is so long that a terminal may draw a mark in
    it at the left edge of the next row. The bottom rule of the box is
    as wide as the pane, and each character counts as two columns, the
    most a terminal gives one.
  - A last row of the screen with no text holds no such sequence or
    control character either. It is a row under the box, as the rows of
    the status are.

  "No box" is not a refusal. With no box the server goes by the mark
  alone, as it did before in these sessions: your typed text is not
  sent on "gönder", and a draft is checked by its start.

  A draft notes what stood typed in the prompt as it began. Under a
  label the older server could not read that, and it noted "not known".
  So it never cleared such a prompt, and it sent a draft only where the
  prompt began with the draft itself. Now the box is read and the note
  is exact: "nothing", or the text you had typed. That note is used
  only while the box is read. When a later screen shows no box for
  sure, the note counts as "not known" again, and each check is the
  older one. A third read found the reason: with a later box that could
  not be read, "Vazgeç." pressed Ctrl+U over text that was typed by
  hand, and "gönder" sent such text with the draft. The older server
  did neither.

  What `draft` tells the model follows the same note. "In front of it
  stands what the user typed there by hand … Both go as one message"
  is said for a text read under a label as the message begins, and
  later only while the box is read. Without the box nothing is said of
  that text, as before this change: "gönder" is refused there.

  Seven independent reads shaped these rules. A first form took the first
  labelled row with a mark under it. That was an older picture of the
  box on one screen, above a box in shell mode, and "gönder" ran the
  shell line. A second form wanted the two columns under a plain rule
  too, and found no box where a row stood otherwise. The server then
  sent text that somebody had typed after a draft, where it used to
  refuse. That form also read an older picture as the box where a
  dialog stood under it. A third form let nought to four rows stand
  under the box, each two columns in or more, and read an older
  picture as the box with shapes under it that no real box had. A
  fourth form knew a sequence only by two shapes, and counted a row
  with a carriage return after its two spaces as two columns in.

  A fifth read found two kinds of row that the last two rules now hold.
  A last row with no text was dropped before any check. One such row
  moved the cursor up into the box and took letters out of it. And a
  row above the top was read as it is written: with a move to the first
  column before its mark, it was no row of the mark for the server.
  Every such row was made up. On 49 real screens the 13 boxes under a
  label were read with these rules as before them.

  A sixth read found two more kinds of made-up row. A zero-width
  character stood in front of the mark in a row above the top, so the
  row did not begin with the mark as it is written. And a row above
  the top with no mark held a sequence that makes a terminal draw
  letters as line shapes from there on. In both, "gönder" pressed Enter
  where the older server pressed nothing. Now every row above the top
  is held to the rule for a row, and hidden text counts as a sequence
  that is no colour. On 48 real screens the rows held, beside colours
  and moves to the right, only that link. The 12 boxes under a label
  there were read as before.

  A seventh read found four more kinds of made-up row: a row of the
  mark behind a control character inside a link, a row longer than the
  pane with the mark where a terminal begins the next row, a vowel of
  Hangul in front of the mark, and hidden text with its face written as
  "08". Each gives no box now: a colour sequence with a number written
  with a zero in front is no colour under a label. On 50 real screens the bottom rule was as
  wide as the pane and no row was wider.

  One thing the server does not judge: colours. A text in the colour of
  its background is read as text, under a label as under a plain rule.

  A limit that this change leaves as it was: between two plain rules
  the server reads one box. With an older plain rule and mark above a
  box in shell mode under a label, it reads the shell line as typed
  text. No real screen showed a second start of a box.

  The row with the label is a frame for the model's reading too. It
  used to stand as the last line of what Claude said: some two hundred
  rules and the label. It is dropped only with the first row of the box
  right under it: the mark and a no-break space. A row of that shape
  from another program stays, also where a shell's own prompt stands
  under it. Over a box in shell mode, which begins with "!", the row
  stays as before this change. No mark stands in that box, and what
  Claude said is cut at the last mark among the last rows. With one row
  fewer, that mark was an older message of yours on one screen, and the
  newest answer was not told.

  Not read, as before: a box whose mark is drawn in a colour of its own.
  Claude Code draws it so in some sessions that are at work.
- A plain "gönder" within a minute after you spoke to another app by its
  name, or while another app than Rex is in front: it may be for that
  app. The session's name with the word still sends.

The model is told when such a message waits: where the session is shown
or read, and in the list for the session you are at. In calls it answered
"no draft is open" to a "gönder", because nothing it knew of waited there.

### Dictating after what you typed

Your typed text stays, and what you dictate goes after it with a space
between. You read a line that says so:

    Yazılı olanın arkasına eklendi (1. "Fix the login bug", "commit et"): "PR'ı da aç"

One "gönder" then sends both as one message. The server noted your text to
the letter as the message began. Before the send, the prompt has to hold
that text, the dictated words after it, and nothing else.

The server never clears a prompt that holds text you typed. Clearing takes
Ctrl+U, and that key removes a whole line: your text with the draft. In
test calls the model mended a word of the dictated part, and the prompt
was emptied with the typed message in it. So with your text in the prompt:

- A word the model mends by itself is left out. The message stays as it is.
- "Düzelt: ..." and "mesajı sil" are refused, and you are told why. The
  message can go as it stands, or you change it in Rex.
- After a write that failed, what it left is not cleaned up. Nothing is
  written there until you have cleared the prompt.
- The same holds when the prompt could not be read as the message began,
  and when you typed more by hand after a dictated message.
- A "yes" to a question in Claude's answer is not put after your text. It
  is a message of its own, and the model deals with it.

More sentences count as a word that sends: "bu mesajı gönder", "şu an
yazılı olan mesajı gönder", "mesaj yazılı zaten, enter'a bassan yeter".
They are matched whole. Their small words were not added to the list of
words that may stand beside "gönder": with "zaten" there, "zaten
gönderildi" would send.

A "gönder" sends the message it was said for, and no other:

- When you say it, it is tied to one draft and to that draft's text to the
  letter. `send` goes for that draft alone, and only while it still reads
  the same. A "gönder" from before does not send a message that was begun,
  added to or changed since, not even by one sign: in a shell a sign is the
  difference between `./tmp` and `/tmp`.
- Before this, such a word stayed good for twenty seconds, and the next
  message was one early `send` call of the model away from going without
  your word. `send` is refused, and the model is told to say that the
  message is written and goes when you say "gönder" now.
- A text the model wrote or changed less than two seconds before your word
  was heard is not one you have read. The word then names no draft. You
  are asked to read the message and to say "gönder" once more. A piece you
  dictated yourself does not start this wait: "gönder" right after it sends.
- When a message goes, every other "gönder" heard until then is forgotten.
- In Claude Code the prompt has to hold the draft and nothing else, to
  the letter, also nothing after it. Only the start was compared before,
  and a text typed after the draft, by anyone, went with it on a "gönder"
  that was said for the draft alone. Now such a send is refused, and your
  next "gönder" is for what stands there as you see it then. The one
  thing that may stand with the draft is text you had typed before the
  message began: see "Dictating after what you typed".
- Said once more within five seconds after a message went, it is taken as
  the same request and is not kept. In one call the second "gönder" was
  heard a second after the first had sent the message. Nothing the model
  does ends these five seconds.

The same holds for a "gönder" said at the card of a `send` call.

With one draft waiting, the word is for that draft. Its session's name
with the word sends it too, where the sentence has a word for the session:
"login olanı gönder", "login session'ındakini gönder". Without such a word
the sentence is a piece of the message: "login'i submit et", "bunu review'a
gönder", "formu gönder". A review found those sending the half-written
message, and one of them pressing Enter in another session.

Only "olan" and "the one in it" are such words. A word for a session in
another form names no draft: "login'i terminalden gönder", "login
session'ını gönder", "review'ı sessizce gönder". And "review tabına
gönder" says where something goes. It sends nothing, and the model deals
with it.

One case is not sure. Nothing went into the draft for five minutes, and
since then the model worked with another session, or another app is in
front as you speak. A plain "gönder" then sends what stands typed in the
session before you, if anything does. It does not send the old draft: the
model asks. In a review "rm -rf build" went to a shell ten minutes after
it was written, while the user was at another session.

With several waiting,
a plain "gönder" is for the one that is being dictated: the draft your own
words last went into, in the last minute. In one call a "gönder" was not
heard and its draft stayed open. The user went on to dictate a message for
another session, and without this rule their "gönder" for that one sent
nothing, for the rest of the call.

"Your own words" are what this server itself took from your speech: a
message that began with the words you said after "şunu yaz", and the
pieces you added to it. A draft the model wrote in its own words does not
count, also after you added a piece to it, and nor does one whose text the
model changed at your request ("düzelt: ..."). The draft must also be in
the session last worked with. If another session was shown or read since,
or you spoke of another session, it is not sure which message you mean.

In every other case with several drafts waiting, a plain "gönder" names
none of them. The model is told to ask which one, and you
name its session together with the word that sends:

| You say | What happens |
|---|---|
| "login olanı gönder", "ödeme session'ındakini gönder" | The draft in that session is sent. |
| "gönder", "tamam gönder" | Nothing is sent. The model asks which one. |
| "login testini gönder" | A piece of the message: it is added to the draft. |

A word names a session when it begins like a word of its title and of no
other waiting draft's title, as it does when several sessions ask
something. Which session is in front is not used: this server cannot know
it for sure, and the model can change it.

A sentence that names another session ("login session'ına şunu yaz: ...")
is not added to the open draft. The model writes it where it belongs. So
does a sentence that asks to see or to read another tab and says nothing
else: "notes tab'ına geç", "notes tab'ında ne var?". And so does a name
that no session is called by, where the sentence says a place first:
"Coupon tabına şunu yaz: ..." may be written down as "Joe prompt tabına
...". A session's name with "olanı" and the word that sends is for that
session: "review olanı gönder".

A piece that only speaks of a tab, a session or a terminal is a piece:
"sonra sonucu notes tabına yaz", "ayarlar sekmesine bir buton ekle",
"sonucu terminale yaz", "ikinci sekme yanlış". A review found each of
these dropped without a line, and the dictation ended by it.

What you answer to the model's "which session?" is no piece of a message
either: "birinci session'a", "review olan", "bu tab". Such an answer has
at most three words and ends in the word for the session. While the
message is not written yet, the same holds for "evet, oraya" and for a
question about the sessions: "hangi session'lar açık?", "kaç tab var?".

More that the server does with what it heard:

- A piece and the word in one sentence ("sonra commit et. Gönder.") send
  the message that the piece went into, or nothing. Before, with two
  drafts waiting, the piece could go into one and Enter into the other.
- "Bir de şunu ekle: ..." is for the message that waits, also after a
  long silence, also with "buna" or "ona" in it, and also after the
  model read another session for a question of yours. No new message
  begins for it in another session. With a place in it, it begins
  there: "bir de terminale şunu yaz: git status". It also begins a new
  message where you left every draft behind and are at another session:
  that session is in front, or you asked to see it.
- A sign after the opening words is no part of the message: "şunu yazar
  mısın? ...", "şunu yaz... testleri çalıştır". "Şunu yaz ve gönder:
  ..." is "şunu yaz: ... Gönder.": the message is written as you said
  it, and the word sends it as it does at the end of a piece. A place
  after the words is kept ("şunu yaz ve gönder notes tabına: ..."), and
  so is every sign of the message ("cd ..", "git add ."). "Şunu yaz ve
  gönderme: ..." writes it only. Inside a piece of a message that is
  being dictated the words send nothing: "sonra kanala şunu yaz ve
  gönder: deploy tamamlandı" is added as you said it. A sentence that
  begins a message for another session sends it there, also while one
  is dictated: "review session'ına şunu yaz ve gönder: devam et".
- A "./" or a "-" at the head of a command stays: "terminale şunu yaz:
  ./run.sh".
- A message that the server begins in a shell is a command line. It has
  no full stop at its end and a small first letter: "Git status." is
  written as "git status". A second piece goes on with the same line,
  after a space and with no full stop: "git log", then "--oneline",
  gives "git log --oneline". The model's own wording of the line
  ("Git status.") changes nothing in it. A first line that the model
  writes for a shell is a command line in the same way.

A sentence said to another app is not added either: "Slack'te bu epic'in
feature channel'ını aç", or "Slack, ..." as it is sometimes written down.
The app's name has to be the first word, in the form that says "in it" or
with a comma after it: "Slack entegrasyonunu düzelt" is a piece of a
message. The names come from `REX_OTHER_APPS` in the server's `env`, with
commas between them; without it the one name is "slack". In one call a
draft had stayed open, and the sentence for Slack went into it four times.
The channel was never opened. If such a sentence was a piece of the
message after all, say it once more in other words: the model gets no
leave to add it.

After such a sentence, and after one that speaks of another session, you
have turned away from the message, and what you say next may be for what
you turned to. Until you come back:

- A plain "gönder" sends no draft, not even the only one that waits. The
  model is told to ask.
- A plain sentence is not added to the draft.
- "Mesajı sil" or "düzelt: ..." does not let the model change the draft: it
  may be about a message where you turned to. With the draft's session
  named ("login session'ındaki mesajı sil") it does.

You come back with words that open a piece ("şunu da ekle: ..."), with a
new message ("... şunu yaz: ..."), or by naming the draft's session with
the word that sends ("login olanı gönder").

A sentence for another app is read as that before anything else: "Slack'te
mesajı sil" is no request to delete the draft.

`send` is refused when nothing was drafted, when you did not say a word that
sends, and for the first two seconds after the draft's words changed. The app also shows its review countdown before `send`
runs, because the tool is marked as one that changes something.

## The lines you read

When the server deals with a sentence itself, you read a line of its own on
the screen: that a message is begun, that a piece was added, that Claude
was stopped. The line is in the language of your sentence. A Turkish
sentence gets "Mesaj başladı (...)", "Mesaja eklendi (...)", "Claude
durduruldu (...)". An English one gets "a message is begun in ...", "added
to the message in ...", "stopped Claude in ...". One word alone says
little about the language, so it goes by the sentence before it.

Set `REX_LINES` in the server's `env` to `en` or `tr` to have one language
always. What the model is told by a tool stays English: the model answers
you in your language anyway.

## Answering a question

Claude Code stops and asks before it runs a command, and sometimes it asks
which of several things you want. `sessions` shows what is asked, for
example "waiting for the user: approve Bash: make test". You answer by voice:

| You say | The choice |
|---|---|
| "evet", "izin ver", "tamam", "yes" | The plain "Yes". |
| "hayır", "izin verme", "reddet", "no" | The "No". |
| "dört", "üçüncü seçenek", "ikincisi", "son seçenek" | The choice at that place. When Claude asks which of several things you want, also "ikinci dosya". |
| "mavi", "mavi olsun" | The choice with that name, when Claude asks which of several things you want. |
| "bekleyen session'a evet de" | The same: the answer is the end of the sentence. |

You can only pick a choice that you were told. So under a question with
three choices or more, the list of sessions carries a note of the server's
own for the model: how many choices there are, and that each is to be
named to you. In a test call a session asked which of three notes to
update, and the model named two of them.

The server picks the choice from the sentence Open Skydive heard you say and
passed on to it. It does not go by what the model says you said: text that the
model read in a terminal could make it claim a "yes". So `answer` needs
`hear_user = true`, and so does `send` then go by your own "gönder".

A bare "evet" answers a question only if you knew of it when you spoke. A
session can wait at a prompt for a long time while you work with another
one, and your "evet" to what that one shows must not allow a command in the
session that waits. You knew of the question when one of these holds:

- You had been told what the session asks, before you spoke: by the news
  of its question, or because the model listed the sessions or read that
  one. This holds for two minutes, and for that very question: the same
  session asking something else has to be told to you again. It ends when
  you turn to another session, which is shown, read or written to, or whose
  news you are told. Your "evet" is then more likely about that one.
- Your sentence names the session with a word that only its title has,
  among all open sessions: "review session'ına izin ver". A small word that
  goes with any yes names no session by standing in its title: "great, yes"
  is a bare yes, also for a session called "Great migration". Said outright
  it is a name: "great session'ına evet".

"Told" means that the model was given the question itself, from the
screen, to tell you from. A question is read from Claude Code's frame
down. When that frame is not on the screen, because the question is taller
than the pane, it cannot be told whole, and a bare "evet" answers nothing
there: name the session, or answer in Rex. The list of sessions shows, under each session
that asks, what stands on its screen. A read counts when the text it
returns holds the whole question. If the question on the screen is another
one when you answer, you were not told of that one.

The frame is a rule that begins at the left edge of the pane. Claude Code
draws it with "─" over a permission and over a question of Claude's own.
Over a dialog of its own it draws "▔". That one was read from real screens
of version 2.1.358.

A box whose last frame row is "▔" is such a dialog. It is told to you
whole, and no word picks in it, whatever Rex calls it. Its choices have
no numbers. A list without numbers is read row by row, from the marked
row down. So the place of a choice is not sure there: a choice may go on
in a second row, and the mark may stand below the first row. An
independent read found both: "ikincisi" confirmed the third choice, and
"hayır" confirmed a row that began with "no".

A box that is no dialog is read as before this change, to the letter.
A row of "▔" that is no frame (not at the left edge, or shorter than
eight) is a line of a box under "─", as it was, and so is a frame of "▔"
at the very bottom of such a box.

The server knows a dialog by that row alone. Frames at the very bottom
of the screen are left out first, of either rule: the bottom of the
dialog's own box, or the rule of an input box under it. Where a row of
"─" stands inside the dialog, or under it with more rows after, or where
the top of the dialog is out of sight, the box is read as any other box,
as before this change. So in a pane that is shorter than the dialog, a
sentence that names the session with your answer still presses in it.

The server keeps two records of what you were told, side by side:

- The older record, of a question in a box under "─". It is kept by the
  same code as before this change, at the same steps, and with the same
  reading of the screen, which knows the plain rule only. It alone
  decides what a word answers, which sentence is used up, where the hook
  looks, and what is pressed.
- A record of a dialog, with the dialog's own lines. It decides how a
  refusal or a line is worded: "pick a choice in Rex" in place of "call
  answer". It decides nothing else.

So at a dialog the server does what it did before, step by step, with
two differences that are meant. No key is pressed for an answer, and the
texts speak of a dialog. Until the first such key, the older record, the
notes of the screen and the sentences heard are the same as on the
server before this change.

Each record is true of the text that the model was given, and of no
other text. Where the older record is written, the model is given the
older text whole: the box from its "─" down, with the dialog's lines at
its end. At a dialog that stands alone there is no older text, and the
model is given the dialog's own lines. So it is where the older text is
too long to give.

An eighth read found the older record written and only the dialog's
lines given. It drew a permission with a row of "▔" over its last lines.
The model got those lines, without the command. On the next screen the
row stood one column in, so the box was no dialog any more. The older
record still held, and "evet" allowed a command that you were never
told.

Seven forms of this change kept one record for both, with the older
server's record as a note inside the dialog's. Each independent read
found a step where the note was not what the older server held: a note
written where that server wrote none, one that stayed where it dropped
its record, and one lost when the dialog closed. Each time a key or a
typed text followed. The seventh read's flow: you were told of a box, a
dialog then stood in that pane and a word was refused there, and the box
came back. The record of the box was gone, the model's `show` of another
session passed for a number, and your "evet" was typed there and sent.

The same rows under "▔" and then under "─" are two questions, and what
you were told of one does not count for the other. A fourth read drew a
permission's rows under "▔" and then under "─": the "evet" pressed,
because you counted as told. The older record knows no question under
"▔" alone, so that cannot come about now.

A dialog counts among the questions that you know of only where it
counted for the server before this change: where the box of an older
question stands above it under "─". There the older reading takes the
box and the dialog for one question. A dialog alone is not counted. So
with a dialog alone in one session and a question in another, a number,
the name of a choice or a word that is no answer goes by the question,
as if the dialog were not there. A third read found that such a dialog
counted as a second known question. The line 'I heard "…"' for the other
session then did not come, the model's `show` went through, and the next
"evet" was typed into a third session and sent.

With a dialog alone, one word that is no answer gets no line 'I heard
"…"', as before this change. The word may be the name of a tab, and the
model's `show` for it is not refused. (A form of this change gave the
line there. The `show` was then refused with "wait for them to say it
again", and no spoken answer can come for a dialog.)

Under an older box the server before this change knew the dialog as a
question. There each step goes as it went, and only the words differ:

- One word that is no answer gets the line 'I heard "…"'. That server
  listed the choices in it. Now the line ends with "pick a choice in
  Rex". The model's `show` of another session for that word is refused,
  as it was, and the refusal no longer says "wait for them to say it
  again".
- For a number or the name of a choice, the model's `show` or `read` of
  another session is refused, as it was. That server sent the model to
  `answer`, which pressed a key in the dialog. Now the refusal says that
  no word answers the dialog.
- With a question in another session as well, you know of two questions.
  Neither the line nor the refusal comes, as before.

A sixth read found the last two. A `show` went through where the older
server refused it, and the next "evet" was typed into the session shown.

Two refusals of `answer` end where they used to ask for one more call:

- The frame is not on the screen. The refusal says that the question
  cannot be read whole, and it names the two ways on: Rex, or the name of
  the session with your answer. It used to say "tell them now, and call
  answer again". You were told, you said "evet", and the same refusal
  came, for every try. What you were told of that session before no
  longer counts after this refusal, as before this change.
- No choice can be picked by voice. This is a dialog under "▔", or a box
  that counts as a permission and has no plain "Yes" and no "No", or a
  question of which every choice gives more than this one time. The
  refusal says that you pick a choice in Rex. It used to ask for "yes,
  no, the number of a choice or its name", and then it refused each of
  them.

The refusal for a dialog gives the model the screen for every word you
said, so that it can tell you the choices.

No other refusal asks you for a spoken answer to a dialog either. Three
of them used to: the one for an answer that names another session ("ask
whether their answer is for it"), the one for a permission that lasts
("they can say yes or no for this one time"), and the one for a session
that asks nothing while a dialog waits elsewhere. Each now says that no
word answers the dialog and that you pick a choice in Rex. Where a
question under "─" waits beside the dialog, the last one still asks
whether your answer is for that question. The last one knows the dialog
by the server's record of what you were told, and reads no screen for
it. For a dialog that you were not told of yet, its text is the older
one, and the `answer` that follows is refused with the dialog's own
refusal.

A fifth read found four more texts. A `draft` into the session of a
dialog was refused with "call answer with what they say". An `interrupt`
for it was refused with "a no (hayır) refuses it". After a key that led
to a dialog, the answer tool said "call answer when they have answered".
Each now says that no word answers the dialog and that you pick a choice
in Rex. And for a dialog with no list of choices, the refusal named one
step for Escape. It names the two steps now (see below).

These texts go by the dialog's record. It is kept while the session
waits at that dialog, also when you turn to another session: it decides
no answer. An eighth read found it dropped at such a turn, and a `draft`
was refused with "call answer with what they say" again. For a dialog
that you were never told of, each of these texts is the older one.

The dialog's record can be older than the screen. Rex may give one time
of asking for a dialog and for the question that follows it in the same
session. The refusal of a `draft` or an `interrupt` then still speaks of
a dialog, until the session is listed or read again. So does the refusal
of a `show` or a `read` of another session for a number or the name of a
choice. No key differs by it: an answer is checked against the screen,
and what a word answers goes by the older record alone.

Where Rex gives no time of asking at all, the record cannot be held
against the session. These refusals then have their older text, which
sends the model to `answer`. The `answer` tool reads the screen, and at
a dialog it refuses with the dialog's own text.

The news says the same for a dialog, also where Rex says that it asks
about a plan, also for a dialog with no list of choices to read, and for
a box that Rex reports as a permission with no plain "Yes" and no "No".
It used to say that you can say "evet" or "hayır", as for every
permission. The line 'I heard "…"', which names how a question is
answered, ends with "seçimi Rex'te yap" for each box under "─" that
counts as a permission with no plain "Yes" and no "No". For a box under
"─" that Rex reports as a question, the news is as it was: it names the
choices.

These refusals leave the server as every other refusal of an answer
does: the screen is noted as seen, and your sentence is used up. A first
form refused before both. An independent read found four flows by that:
a second call pressed a key in a question that came after, your answer
went into a message, and "ESC'ye bas" went to another session. Each has
a test in `TheRefusalLeavesTheServerAsTheOlderOneDid`.

At a dialog your sentence is used up exactly where the server before
this change used it up, and nowhere else. That server used a sentence
that names the session. It used a plain word only where it counted you
as told, and for a dialog it did so in one case: the box of an older
question stood above the dialog under "─", and it had told you both as
one question in the last two minutes. In every other case your word
stays heard. The code that decides it is the older code, with the older
record.

The reason is a word such as "iptal". It is a no, and it gives a message
up. A fifth read drew a dialog with a choice that a no picks. The
refusal used "iptal" up, and the model's next `draft` of a message that
you had given up was typed. A first repair kept every word at a dialog.
Then a word that the older server had used up was still heard, and the
model's `draft` of that word passed. So the two servers have to agree on
each sentence, and made-up flows are compared for that, step by step.

The same holds for the hook's own look. For a short answer the hook asks
the `answer` tool what your word picks, with nothing pressed. That look
notes the screen. For a dialog it is made only where the older server
made it, because the hook goes by the older record. The fifth read found
a look that only this change made: when the top of the dialog was out of
sight later, an answer was pressed by its note. The tests are in
`AWordAtADialogIsKeptAsItWas`.

The older server made that look in three cases: you were told of the
box, the app gives back the id of the news of that box, or your word is
the next one after the line 'I heard "…"' that listed its choices. This
server's line for a dialog lists no choice. The look for your next word
is made all the same, and it names no answer at a dialog.

The older record is written only where the older server wrote it. Its
`read` counted you as told only when every line of its question stood in
the text that the tool gave, and its question began at the older box.
With few lines read, or on a screen taller than `read` gives, it wrote
no record. The dialog's own record is then written alone. A sixth read
found the older record written there by an earlier form: a message that
you had given up was typed and sent.

Where the last row of the dialog, its row of keys, says "Esc to cancel",
the refusal and the news name the one thing you can do there without the
keyboard. A spoken Escape goes to the session in front, so there are two steps:
have that session shown, and then say "ESC'ye bas" (see "The Escape
key"). The same words in what the session wrote above the dialog do not
count.

If neither holds, nothing is pressed. The model is told to say what that
session asks, and your next answer counts. That a session was the one last
shown or read is no proof that you knew what it asks: the model shows and
reads sessions when it likes.

Your answer counts for twenty seconds, for one question, and only if you gave
it after the question was asked. Only your last sentence can answer. If you
say anything after your "evet" and before it was pressed, such as "dur,
bekle" or "bir saniye", the yes is over, and nothing is pressed. A sentence
that was added to a draft is not an answer. In a question with choices of
its own, a sentence that does not end in an answer presses nothing.

A permission and a plan take a yes or a no that does not stand at the end:

| You say | What happens |
|---|---|
| "evet yapsın", "yapsın", "onu çalıştırsın", "tamam yap", "evet hemen" | The plain "Yes" |
| "evet commit etsin", "evet dosyayı oluştursun" | The plain "Yes": one word for what is done may stand before the verb |
| "hayır teşekkürler", "yapmasın", "bunu yapmasın", "hayır onu silmesin" | The "No" |
| "sakın yapmasın", "istemem", "kabul etmiyorum", "gerek yok", "ona dokunmasın", "asla" | The "No" |
| "testleri çalıştır", "şunu yap", "tamam gönder" | Nothing: this tells the model to do something, or sends a message |
| "evet deme", "yapsın mı", "evet yapmasın", "evet sonra" | Nothing: a verb turned round, a question, a yes and a no, a word that refuses |

A verb alone is a yes only with small words beside it ("onu", "hemen",
"lütfen"). The verbs are the closed lists `TELLS_TO` and `TELLS_NOT_TO`.

A no in everyday words is a closed list too (`SAYS_NO`). "Sakın", "hiç",
"aman" and "yok" make a no stronger: they count only before a word that
refuses. Alone they press nothing. "Kalsın", "dursun" and "boşver" press
nothing either, because they may be about the session and not about its
question. The model then asks you.

"Tamamdır" is a yes as "tamam" is. Said alone, both are left to the
model: people also say them to show that they listen.

You may say which session first and the answer after it:

| You say | What happens |
|---|---|
| "review session'ı yapsın", "review olanı devam etsin", "review tab'ı hemen yapsın" | The plain "Yes" in the session called "review" |
| "review session'ı yapmasın", "review session'ı asla yapmasın", "review session'ı kabul etmiyorum" | The "No" there |
| "evet, review session'ı yapsın", "sakın review session'ı yapmasın" | The same: the word before the name says what the words after it say |
| "fix session'ı yapsın", while only "review" asks | Nothing: the model tells you which session asks |
| "review session'ı testleri çalıştırsın", "review session'ı yarın yapsın" | Nothing: more than an answer follows the name |
| "evet, review session'ı yapmasın", "review session'ı yapsın, gönder" | Nothing: a yes and a no, or a word that sends |
| "review session'ı baksın", "review session'ı okusun" | Nothing: this hands work to that session, and the model reads it |
| "review session'ı çalıştır", "review session'ına dokunma", "review session'ını silsin" | Nothing: an order about that session, and no answer to what it asks |
| "review session'ını çalıştır, tamam", "review session'ına dokunma, olmaz" | Nothing: the same order, with a yes or a no said after it |
| "review session'ı izin alsın", "review session'ı onay alsın" | Nothing: this says to get leave, and gives none |
| "veritabanı için onay alsın", "verileri silsin, onay alsın" | Nothing: a word that begins with "ver" gives no leave. Only a few forms of "ver" do: "ver", "verin", "veriyorum", "verdim", "verildi", "verebilirsin" and four more |
| "onay ver, alsın", "onay veriyorum, alabilir" | Yes: leave is given |
| "review olanını çalıştır, tamam", "review olanına dokunma, olmaz" | Nothing: an order about that session, as with "session'ını" |

The sentence has one word for a session, for a tab or "olan", and that word
stands for one session: not "session'lar" and not "session'ındaki". Every
word after it belongs to the answer. The words before it have to name the
session that asks, as for "review session'ına evet".

A verb alone answers only a question you were told of, by a notice or by
the model: "review session'ı yapsın", "review session'ı düzeltsin". People
hand work to a session with the same words, and the name does not show
that you know of a prompt there. Not told, the model says what the session
asks, and your next answer is taken. The session also has to be the one
that does it: "review session'ı", not "review session'ına" or "review
session'ını". A plain yes or no after the name answers at once, as before:
"review session'ına evet", "review session'ı devam etsin", "review
session'ına hayır".

An order to the one who listens is the same, wherever the name stands:
"tamam, review'ı çalıştır", "review session'ı yapma". It asks the model to
do something, so it answers only a question you were told of.

A choice is named with its own words: every word you say has to begin like
a word of that choice, and of that choice alone. A file's name is taken as
a transcript writes it: "todo md" names "todo.md". "Mavi" names "Mavi"; a
word that two choices share names neither, and then the number picks.

For a permission, only the plain "Yes" and the "No" are picked by voice.
What is on the screen decides whether it is one: choices that open with a
yes or a no are a permission's, whatever the program calls the question.
Every other choice gives more than this one time, such as "Yes, and always
allow ..." or "switch to auto mode": you pick those in Rex.

A plan is the one exception, because it has no plain "Yes" and no "No".
When Claude Code asks whether to go on with its plan, its choices read like
this: "Yes, and use auto mode", "Yes, manually approve edits", "Tell Claude
what to change".

| You say | What happens |
|---|---|
| "evet", "onayla" | The choice "Yes, manually approve edits". Claude goes on with the plan and still asks before each change. |
| "hayır", "reddet" | Escape, which refuses the plan. Claude waits, still in plan mode, and you say what to change as a message. |
| "üç" | The choice at that place, if it is the one above. |

A choice that switches the asking off, such as "use auto mode", is not
picked by voice here either. The rule holds only when the program itself
reports that it asks about a plan, when exactly one choice says that it
keeps asking, and for the no when the screen says that Escape refuses.
When Claude has made a plan, the model is told to say what the plan is
before it asks you for a yes or a no.

Claude Code has two more forms of a question, and both are answered by
voice.

**Several choices can be picked.** Each choice has a box. Say the names or
numbers of the ones you want, in one sentence or in several: "çilek", "muz
ve kivi". Each ticks its box, and said again it unticks it. You are told
what is picked now, and the question stays open. Say "tamam" or "bu kadar"
when you have picked them all: the server moves the mark to the line
"Submit" and presses Enter there, after it has read that the mark stands
on that line. With nothing picked, nothing is handed in. An answer of your
own ("Type something else") is not typed by voice.

**Several questions in one.** You answer them one after the other. The
answer to one part tells the model the next part at once, as the screen
shows it, so you are told without a wait. After
the last one Claude Code shows your answers and asks whether to hand them
in: "evet" or "tamam" does, "hayır" gives them up.

When you ask for a permission that lasts ("her zaman izin ver", "bir daha
sorma", "always allow"), nothing is pressed, and the model is told to say
so: that this is picked in Rex, and that you can say yes or no for this
one time. In one call the server answered such a sentence with "the user
has not answered". The model called `answer` five times and then told the
user that it had given the permission. Every refusal of `answer` now ends
by saying that nothing was pressed.

When several sessions are asking at once, name the one you answer with a
word that only its title has: "login session'ına izin ver". A bare "evet"
answers nothing then, and neither does a word that fits two of them.

### Answering on your word

When you were just told what a session asks and you say "evet", the server
names its `answer` tool for Open Skydive to call at once, as it does with
`send` for "gönder". The key does not wait for the model to make the call.
You read a line that says what your word picks:
`Cevap (2. "Login page review"): 1. "Yes"`. The model is told what the tool
answered, and tells you how it went on.

The tool decides by its own rules, as for a call of the model's. The
server asks it first, with nothing pressed. More rules hold for this call,
because no model stands between your word and the key:

| Rule | Example |
| --- | --- |
| The sentence is short, at most six words. | "evet", "hayır, izin verme", "ikinci seçenek" |
| You were shown the question right before you spoke. | See below. |
| Only one session asks, and you are not at another app. | With Slack in front, "evet" is left to the model. |
| The sentence is nothing but the answer. | "şuna evet de" is left to the model. |
| A yes is a plain one. | A lone "tamam" or "okay" is left to the model: people say it while they think. |

"Shown right before you spoke" is the app's word, not the server's. The
server gives the question to the app as news. The app holds news back
while you speak, so the server cannot know when you were told. The server
therefore gives each piece of such news an id of its own. Open Skydive
gives that id back with your sentence (`after_news`). It does so only with
the first sentence you say after it showed you the model's telling of that
piece. The server takes a bare "evet" only with the id of the question
that stands on the screen, and only within 45 seconds. Two questions that
read alike have two ids. A question that the model got in another way,
such as in a list of sessions, does not count here.

You can also name the session: "review olanına izin ver". The name has to
be a word that only its title has, you were told of its question at some
time, and the sentence says nothing beside the name and the answer.

If you press Stop or type a message before the call is made, it is not
made, and your word answers nothing later.

Everything else goes as before: the model calls `answer`, and a refusal
tells you what is missing. That holds for boxes to tick, for a permission
that lasts, and for an Open Skydive that does not make such calls.

### When your answer was not heard as you said it

A short answer is one word, and one word alone is what speech recognition
gets wrong most easily. In one call "iki" was heard as "epic", a word of
the user's own vocabulary list. Nothing was pressed, as it must be. But the
model had heard the sound, told the user that it was passing the second
choice on, and the session went on waiting with nothing to say why.

So when you say one word that is no answer, within 45 seconds after you
were told what a session asks, you read a line of the server's own:

    Duyduğum: "epic". 2. "Login page review" hâlâ cevap bekliyor:
    seçeneğin numarasını ya da adını söyle: 1. limits.md; 2. todo.md

Say the answer once more in a longer form, such as "iki numara" or the
choice's name. The model's own words for that sentence are not shown, and
it cannot show another session for it: in that call it had also taken the
word for the number of a session. The line comes only for one word alone
that is nothing else: not an answer, not the name of a choice, of a
session or of an app.

The answer you say next goes without the model, as an "evet" does after
news of a question. The line has shown you every choice, so the server
names its `answer` tool for Open Skydive to call at once. In a test call
the user said "iki numaralı olan" after such a line. The model took it for
the second session, and the question went on waiting. This holds when:

- the sentence is the very next one you say, within 30 seconds;
- the same question still stands there, and you are not at another app;
- the sentence is nothing but a choice: "iki", "ikinci seçenek", "mavi
  olsun";
- the line showed each choice whole. A choice of more than 40 characters
  is cut there, and then the model calls `answer` as before.

It does not hold for a question that is answered with yes or no. The line
does not say what would be allowed, so a bare "evet" after it is left to
the model and to the rules above.

## Asking about a session by its name

"Login session'ı şu an ne yapıyor?", "notes tab'ında en son ne oldu?",
"review session'ı bitti mi?": the answer is on that session's screen. The
list of sessions says only whether a session works, asks or is done. The
model is told to read the session before it says more.

In the calls of a test set the model did not always do that. About one
time in ten it called `sessions`, never called `read`, and answered from
the list: "session'ı tamamlandı", of a session that was reading files.

So the server reads the session itself. When your newest sentence asks
about one session by its name, the answer of `sessions` ends with what
`read` gives for that session. The model has the text after one call.

| You say | What the list ends with |
|---|---|
| "Login bug session'ı ne yapıyor?", "review session'ı bitti mi?" | The text of that session. |
| "Notes tabını özetle", "review session'ına bir bak" | The text of that session. |
| "What is the review session doing?" | The text of that session. |
| "Notes tabındaki Claude ne dedi?", "notes tabındaki son mesajı oku", "notes tabına bakalım" | The text of that session. |
| "Notes tabında bir sorun var mı?", "notes tabı hâlâ çalışıyor mu?", "notes tabı beni mi bekliyor?" | The text of that session. |
| "Notes tabı çalışıyor.", "notes tabına haber ver" | Nothing more: the first tells something, the second is said to the session. |
| "Login session'ı ne yapıyor?", with two sessions called "login" | Nothing more. The model asks which one, or reads. |
| "İkinci tab ne yapıyor?", "sonraki tab'da ne var?" | Nothing more. The model knows which row or which tab is meant. |
| "Review session'ına ne yazayım?", "hangi session'lar açık?" | Nothing more. |

The rules:

- The sentence has a word for a tab or a session, and a word that asks:
  "ne", "durumu", "bitti", "cevap", "özetle", "oku", "bak", "what",
  "status", "done". "Çalışıyor", "bekliyor", "soruyor", "sorun" and
  "haber" ask only in a question: with "mı" or a question mark.
- "Claude", "mesajı", "işi" and a few more small words may stand beside
  them. Fourteen of 32 everyday forms of such a question were not known
  before these were added.
- Every other word is a word of one session's name, and of no other's.
  A sentence with any other word in it asks something else.
- The sentence is your newest one, and at most twenty seconds old.
- The text is given once for a sentence, and not while you dictate a
  message. While you dictate, only the first, shorter lists of words
  count, for a tab that is shown as well: a sentence that asks for
  another tab ends the dictation, and no more sentences than before do
  that.

This is a read like the model's own. The session is the one last worked
with afterwards. If it asks something, you count as told of the question
when all of it is in the text.

In a real Rex with 61 sessions, a question was built from each session's
own name, 174 in all. For 144 the server found the session that was meant,
for 30 it found none, and for no question another session.

## The session in front

With `see_front = true`, Open Skydive passes the app in front and the title
of its window with each sentence you say. Rex's window carries the name of
the tab in front, a dash, and the label of its group. The name of a tab is
the one you gave it, or else the title of the pane that has the focus in
it. The server takes the pane whose title, or whose tab's name, makes up
that whole title with its group's label. So it knows which session you are
looking at. It is then the session you mean:

- by "this": "bu session", "bu epic", "bu PR". "Slack'te bu epic'in feature
  channel'ını aç" is about the session in front, also as the first sentence
  of a call;
- by a message without a name: "şunu yaz: testleri çalıştır" goes to it;
- by "Claude'u durdur" without a name, when Claude is at work there;
- by a short answer to what Claude asked there in its text: "evet", then
  "gönder". You read the question on the screen yourself.

Without the setting, or while another app is in front, it is the session a
tool last worked with, as before. A name in your sentence always decides.

One thing it does not do: a "yes" to a question with choices, such as a
permission, still needs you to have been told what is asked, or to name
the session. That a session is in front is no proof of that: the model can
bring a session to the front itself.

The title of the window in front stays on your computer. It goes to this
server only, which runs locally, and the server compares it with the titles
of the sessions and keeps nothing of it. For another app the title is not
looked at.

## Going back to the session before

"Bir öncekine dön", "geri dön", "önceki session'a geç" and "go back" bring
the session to the front that you were at before this one. Said again, it
takes you to where you came from, so two sessions can be gone between back
and forth.

"Before" is about time, not about the list. In a test call the user went
from the first session to the third and said "bir öncekine dön". The model
showed the second one, the one above the third in the list. The server
keeps the order in which sessions were shown, read and written to, so it
knows the answer and the model does not have to work it out:

- Open Skydive makes the `show` call itself for such a sentence, as it
  does with `send` for "gönder".
- A `show` call of the model's for that sentence goes to the same session,
  whatever session the call names. The answer says which one it is and why.
- For a sentence that the server does not know as such a request, the
  model can pass `"previous"` as the session.

The server takes a sentence as such a request only when it says nothing
else. "Önceki mesajı göster" and "bir önceki adıma dön" are left to the
model. "Notes tab'ına geri dön" names a tab: that tab is shown (see "Going
to a tab by its name"). So is every such sentence while another
app is in front, or while the session you are at asks something. While you
dictate, it is the next piece of your message.

With `see_front = true`, the session you are at is the one in front in Rex.
If you went there by hand, "geri dön" is the session that a tool last
worked with.

## Going to a tab by its name

"Teslimat tab'ına geç", "review session'ını göster", "webhook olanına geç"
and "go to the billing tab" bring that session to the front. Open Skydive
makes the `show` call itself for such a sentence, so it does not hang on
the model. In a test call the model took "Teslimat tab'ına geç" for a tab
of the browser and asked to open Google Chrome.

The server takes a sentence as such a request only when all of this holds:

- It has a word for a tab or a session, or "olanına", and a verb that goes
  there: "geç", "git", "dön", "göster", "aç", "go", "switch", "show".
  More forms count as well: "tamam, teslimat tabına geç", "teslimat
  tabına geçebilir misin", "beni teslimat tabına götür", "teslimat
  tabını öne getir", "teslimat tabına geçiş yap", "teslimat tabını
  görelim", "bring up the billing tab". Nine of 34 everyday forms named
  no call before these were added.
- Every other word is a word of one session's title or of the name of its
  tab, and together they fit no other session. "Shop api" names one of
  "shop web", "billing api" and "shop api". "Shop" alone names none of
  them, and the model asks which one you mean.
- It says nothing else. "Review tab'ında ne var", "review tab'ına şunu
  yaz", "review tab'ını kapat" and "review tab'ına geçme" are left to the
  model.
- "Geri" or "back" beside the name changes nothing: "notes tab'ına geri
  dön" and "go back to the notes tab" show the notes tab.
- The whole name of a tab, said whole, names that tab. With a tab called
  "shop", "shop tab'ına geç" shows it, also beside "shop web" and "shop
  api". A short number in the name is no place then: "shop 2 tab'ına geç"
  shows the tab called "shop-2". A number alone stays a place ("2
  tab'ına geç"). When two tabs have the name, or a title is this name
  too, the model asks. The same holds for a question about a tab ("shop
  tab'ında ne var?").

In a real Rex with 58 named tabs, six were not found by their own whole
name before this rule. All 58 are found with it, and no sentence of the
count names another tab than before.

Left to the model as well: a tab by its place ("ikinci tab'a geç"), a new
tab ("yeni tab aç"), the name of another app ("Slack tab'ına geç"), and
every such sentence while another app is in front.

For a sentence that is left to the model, Open Skydive keeps one thing from
going wrong. With `drives` set (see "Set it up"), it refuses the model's
`open_app` after a sentence about a tab or a session that names no app. So
`open_app` puts no browser and no editor over the terminal for such a
sentence.

This holds for your first sentence after the app starts too. The server
has read no session then, so it reads Rex for a sentence with a verb that
goes there. It reads nothing for any other first sentence: an "evet" said
before the server saw a question is no answer to it.

A `show` call that comes a second time for the same sentence and the same
session answers that the session is in front already. In a test call the
model called `show` five times for one "sonraki tab'a geç".

## The tab beside the one you are at

"Sonraki tab'a geç", "sıradaki tab", "sağdaki tab'a geç", "sonrakine geç"
and "next tab" bring the tab to the front that comes after the one you are
at, in the row of tabs of the same Rex session. "Soldaki tab'a geç" brings
the one to its left. After the last tab comes the first, as with Rex's own
keys. A tab with no terminal in it is passed over. Where a tab has several
panes, it is the one with the focus there.

"Önceki tab" is not the tab to the left: it is the session you were at
before, as above.

The list of sessions does not say where you are, so the model cannot count
to the next tab. The server knows where you are, in the same way as for
going back:

- Open Skydive makes the `show` call itself for such a sentence.
- A `show` call of the model's for that sentence goes to the same tab,
  whatever session the call names.
- For a sentence that the server does not know as such a request, the
  model can pass `"next"` or `"left"` as the session.

The server takes a sentence as such a request only when it says nothing
else. "Sonraki mesajı göster", "sonraki adıma geç" and "sonrakini aç" are
left to the model. So is every such sentence while another app is in
front. While the session you are at asks something, the sentence needs a
word for a tab or a session: "sonrakine geç" may be about its questions.
When the server does not know which session you are at, the model is told
to ask you for the tab's name or number.

## Answering what Claude asks in its text

Claude often ends an answer with a question in plain text: "Commit etmemi
ister misin?". No choices are on the screen then, so there is nothing to
press. Your answer is a message.

You are told what Claude asked. Say "evet", or "hayır, önce testleri
çalıştır", and the server writes your words into that session's prompt.
You read "a message is begun in ...". It goes when you say "gönder", as
every message does. More that you say in the next twenty seconds is added
to it.

The server does this only when it is clear that your sentence is such an
answer:

- It is the first thing you say after you were told what the session
  shows, by the news of a finished session or after you asked to read it,
  or after the session was shown at your word and you read it yourself.
- Claude's answer there ends in a question: one of its last three lines
  ends in a question mark.
- Your sentence begins with "evet", "hayır", "yes" or "no". "Tamam" and
  "olur" do not count: a sentence to the app begins with those as easily.
- It speaks of no session and of no other app, and it is no question:
  "evet, şimdi ödeme session'ına bak" is said to the app.
- No message is being written, and Claude is still at rest in that session.
- You were told about one session only since you last spoke. After two,
  an "evet" goes to neither: the model reads what it likes, and which
  session gets your answer must not be its choice.

In every other case the sentence is dealt with as before. A "yes" to a
question with choices, such as a permission, stays an answer to that.

## Stopping Claude

Say "Claude'u durdur" while Claude is at work, and the server presses
Escape once in that session. That is the key that stops Claude Code. The
work is at rest within a second, and you read "stopped Claude in ..." on the
screen. What is typed in the session's prompt stays there: a message you
were dictating can go on and be sent.

Which session is stopped:

- A word of its title says it: "login session'ını durdur". The word has to
  stand in that title and in no other.
- With no name it is the session you last worked with, if Claude is at work
  there. If not, it is the only session where Claude is at work.
- When several are at work and neither rule picks one, nothing is pressed.
  The model asks you which one.

The server does this itself when it hears the sentence, so it does not
depend on what the model makes of your words. The model also has the tool
`interrupt`, and the server lets it through only on a sentence of yours
that says to stop that session. Each such sentence stops one session once.

Which session your sentence means is settled when you say it. A sentence
that names a session stops no other one. A sentence with no name, said
while several were at work, stops a session later only when no other is at
work any more. The model cannot settle it by showing or reading a session
after you spoke.

"Stopped" is said only when that was read after the key: Claude Code is
still the program there, it asks nothing, and it reports that it is at
rest. If the session cannot be read, or asks something, or is still at
work, the line you read says so.

The sentence is read narrowly, because a sentence with "durdur" in it may
also be a piece of a message. It is short. It has a word for Claude or for
a session. A word that stops ends it, or in English begins it ("stop
Claude"). "Sonra sunucuyu durdur" and "Claude'a şunu yaz: testi durdur" stay
what they are: words for a message. "Claude'u durdurma" stops nothing.
"Claude Code durdur" is the same sentence: in a call that is how "Claude'u
durdur" was written down.

What is not stopped from here:

- A session that asks you something. Escape would be an answer there. Say
  "hayır" to refuse what it asks.
- Claude at rest. Two presses of Escape at rest open Claude Code's list of
  earlier messages, so no Escape is pressed when nothing is at work. The
  state is read again right before the key.
- A command that runs in a shell, and Codex. Neither has been tried.
- Anything, when the app does not pass your words on (`hear_user` is off).

A plain "dur" or "durdur" with no word for Claude in it is the app's own
Stop: it stops what the app itself is doing. This server gets it marked as
such a word (`stopped`), and takes nothing from it as a sentence. It acts
on it in one case only, right after a message went: see below.

### A no after the message went

You say "gönder", and a moment later "hayır" or "gönderme". If the no comes
while the card counts down, the message stays. If it comes after that, the
message has gone, and nothing takes it back. The server then does the next
best thing itself:

- You read that the message had gone: `Mesaj gitmişti (1. "Fix the login
  bug"), geri alınamaz`.
- If Claude is at work in that session, the server presses Escape once
  there, as with "Claude'u durdur", and the line says what came of it.

In a call of a test set the "hayır" was heard two seconds after the
message had gone. The model answered "İşlem iptal edildi.", and Claude went
on with a message that the user had taken back.

This holds for ten seconds after a message went, and only for a sentence
that says no and nothing else: "hayır", "gönderme", "iptal et",
"vazgeçtim", "no", "cancel". One message, one such no. The sentence is
left to the model in every other case: with more words in it ("hayır, önce
testleri çalıştır"), while a new message is being written, while another
app is in front, and when the session asks something by then.

One more case is left alone. Claude has answered already, its answer ends
in a question, and you were told of it right before your "hayır". The
"hayır" is then your reply to that question. This holds only while Claude
is at rest: where it is at work on the message, a no always stops it.

"Dur" and "stop" count in the same way. They are the app's own Stop, and
the app passes them on marked `stopped`. Within those ten seconds the
server takes such a word as it takes a "hayır". At any other time it
presses nothing for it.

Such a word also ends what you said before it. A "gönder" sends nothing
later, an "evet" answers nothing, and a word to stop a session stops none.
If the model calls `send`, `answer` or `interrupt` after your "dur", the
call is refused as if you had not spoken. A message that is being written
stays as it is.

## The Escape key

"ESC'ye bas", "escape'e basar mısın", "diyaloğu kapat", "press escape":
when your whole sentence is one of these, the server presses Escape once
in the Claude Code session you have in front in Rex, and you read what
that session does after it:

    Escape'e basıldı (2. "Login page review"): artık bir şey beklemiyor

In one call a session reported an open dialog with nothing to choose
from. The user said "ESC'ye bas" four times. The tool that stops Claude
refused, because the session "asks something", and the tool that answers
could read no choices. The model pressed the key itself in the end, twice.

Escape grants nothing in Claude Code: it closes a dialog, refuses what is
asked, or stops work, and at rest it leaves the prompt as it is. So no
card is shown for it. What keeps it narrow:

- Only the pane that is known to be in front, from what the app says of
  Rex's window (`see_front`). Where that is not known, the only session
  of Claude Code's that waits for you. Never the session a tool last
  worked with: the model chooses that one.
- Not while another app is in front, and not within a minute after you
  spoke to another app: the key may be meant there.
- Once. The same sentence a moment later presses nothing: two Escapes in
  a row open another dialog in Claude Code.
- After the key went to something the session asked, what you said
  before answers nothing there any more.
- A longer sentence with the key's name in it is not this: "çıkmak için
  esc'ye bas" may be a piece of a message.

## News without asking

After you send a message or answer a question, the server watches that
session. When Claude has finished, or asks the next thing, the model is told
and tells you in a sentence or two. You do not have to ask "is it done?".

- Only the sessions you sent to or answered in this call are watched.
- A session that asks is reported at once. One that has finished is reported
  after it was at rest in two looks in a row, about four seconds.
- News waits while you dictate, while you speak, and while the model is busy.
- The model is told to speak about Claude, not as Claude. Claude writes
  "I ran the tests. Shall I commit?", and in calls one summary in seven
  said it in the first person too: "Testleri çalıştırdım. Commit etmemi
  ister misin?". It should be "Claude testleri çalıştırdı ve commit için
  onayını bekliyor".
- The model is also told to say what Claude waits for, when it ends with a
  question. In an eval run one summary told the fix and the tests, and left
  out that Claude was waiting for a yes to commit.

This needs `tell_model = true` for the server, which is off unless you write
it. With it the server can start the model speaking when you did not ask,
and the end of a finished session's screen goes to your realtime provider.

That screen is text from outside, and it could ask the model to do
something. So in a turn that news started the model can only speak. Every
action is refused until you say or type something.

## What the server refuses

Text sent to a terminal can act as key presses, so the server is strict:

- A draft is plain text on one line. Control characters, such as Escape and
  Enter, are removed, and so are characters that show nothing.
- Where the program supports it, the draft goes in as a paste. A program
  reads a paste as text, never as keys.
- Nothing is written into a session that is asking you something, such as a
  permission prompt. Anything typed there would be the answer. `send` is
  refused there too, because Enter would be the answer.
- Nothing is written into a program without a prompt, such as an editor or a
  pager. Only Claude Code, Codex and the common shells are accepted.
- A message is begun only when you asked for one. In the last minute, and
  after the last message was begun, you must have said a sentence that
  asks to write ("şunu yaz", "ona söyle", "ekrandaki hatayı Claude'a
  gönder"), that says yes to what the model offered to write, or that holds
  a word of the text. In one call a session asked whether to commit, and
  the model wrote "Commit et ve PR aç." into it though nobody had spoken of
  a commit. The draft stayed in the prompt, the next dictated message was
  added to it, and both went. This is no gate for sending, which your
  "gönder" is: it keeps a message you never spoke of out of the prompt.
- A message begins in the session you named. When your sentence gives a
  name right before the word for a session or a tab ("Coupon tab'ına şunu
  yaz: ..."), the model cannot begin the message in a session that is not
  called so. In a test call with 59 sessions the name was written down as
  "Joe, prompt". The model picked a tab by itself, the message was written
  there, and "gönder" sent it. Now nothing is written, and the model asks
  you which session you mean.
  - The name is the words right before "session'ına" or "tab'ına". One
    word of the session's title, of its tab's name, of its group or of
    its folder is enough. So is a word written nearly as one of them: a
    name is often written down as it sounded, "kupon" for "coupon".
  - The sentence may be without "şunu": "Coupon tabına yaz: ...",
    "coupon session'ına söyle, ...", "coupon session'ına ... diye yaz",
    "coupon tabına mesaj at: ...", "coupon tabına de ki ...". Then the
    word for the session has to be in the form that follows a name
    ("session'ına", "tabına", "sekmesine"), and a word that says what is
    sent ends the name: "hatayı coupon tabına gönder" names "coupon".
    The word right before the word for a tab is of the name all the
    same: "sunucu tabına", "stok raporu tabına".
  - Such a sentence may ask for no message: "review session'ına söyle
    devam etsin" answers what that session asks. So its place is for
    that sentence alone. Your next request with no place in it ("şunu
    yaz: ...", "Claude'a de ki ...", "söyle ...") goes where it went
    before this check. A question says no place: "sunucu tabına ne
    yazdım?".
  - A piece that tells Claude to say something is no new request, and
    the place holds for it: "sonra sonucu bana söyle", "bitince bana
    bildir", "sorun çıkarsa dur".
  - A place that no refusal noted ends when you turn to a session in a
    later sentence, and a tool shows or reads one for it. You ask to
    see a session ("review session'ını göster", "ikinci session'a geç")
    or you ask about one ("review session'ı ne yapıyor?"). Your
    sentence has to say so, with a word for a tab or a session in it.
    A call of the model's alone ends no place, and a minute does not
    either. The list of the sessions ends none: the model calls it to
    look for the name you said. A review found the place of "kupon
    tabına şunu yaz: ..." dropped after a second piece, when the model
    looked at another session, and the message written there.
  - A piece is no such sentence: "sonra login tabına geç", "terminali
    aç", "show the session cookie", "tab'a basınca sonraki alana geç".
    So after a place that fits no session, "review ne yapıyor?" and
    "review'a geç" do not end it either. Your next plain "şunu yaz:
    ..." is then refused, and the model asks which session you mean.
  - A send alone ends no place. An aside about a session that is there
    ("review session'ına sor bakalım bitti mi?"), said while a message
    was dictated, is over once that message is sent and then a minute
    has passed, or a session was shown or read for a later sentence of
    yours. A name that no session has holds, and so does a place with
    the opening words. Reads before the merge found a wrong Enter
    behind every rule that let a send end a place by itself: the
    model's draft for "review tabına söyle ..." passed in a session of
    its own pick, seconds after you had sent the message in hand.
  - Where a message goes is read twice. One reading takes a piece that
    speaks of Claude or of a session for a piece. The other takes it
    for a new request, as the rule did before. After such a piece the
    two can stand at two places: "notes tabına yaz: ls", then "sonra
    Claude'a haber versin", then "kupon tabına sor bakalım bitti mi?".
    A message is written only where both readings let it.
  - A piece that speaks of a session or of Claude is no new request,
    and the place holds for it: "login tabındaki butonu da düzelt",
    "Claude'dan gelen cevabı da logla".
  - The place may stand after the opening words, or with another word
    for the session: "şunu yaz coupon tabına: ...", "coupon tabındaki
    session'a şunu yaz: ...", "coupon olanına şunu yaz: ...".
  - After the opening words the place needs a sign after it, a colon
    or a comma. Without one the words are the message: "şunu yaz notes
    tabına arama kutusu ekle" is a task about a tab of your own
    product. A review found that sentence written into the session
    called notes, a shell, and sent there.
  - A task that names a tab or a session says no place either: "ayarlar
    tabına yeni bir buton ekle", "kullanıcı oturumuna süre ekle",
    "Claude'a söyle kullanıcı session'ına timeout ekle". The request
    stands before the word for the session, or what is added or
    written stands between that word and the verb. "Notes tabına yaz:
    ...", "notes tabına şu mesajı yaz: ..." and "notes session'ına ...
    diye yaz" say a place.
  - After the model's question you may say the name ("coupon tabı"), say
    yes to the session the model offers ("evet", "tabii ki", "öyle
    olsun", "bu", "this one"), or point at one ("bu session", "mevcut
    session", "açık olan", "ikinci tab", "üç numaralı session"). You may say the place once
    more ("coupon tabına yazacaktın"), or which one it is not: "login
    değil, coupon olanı". The last thing you say of it decides. These
    words are no piece of the message. Your answer counts for as long as
    you go on speaking, also when the model's question took a while.
  - A "hayır" or "o değil" leaves the question open. Any other sentence
    is more of the message: "bir de terminali temizle", "bitince haber
    ver, tamam", "tamam mı", "o da olsun". It is added, and the model
    still has to ask.
  - While the model asks which session you mean, a "yes" is your answer
    to the model. It is not typed into the session in front as a reply
    to a question in Claude's text.
  - The name holds until you say another place, give the message up
    ("boşver", "boş ver", "neyse, boşver", "tamam, vazgeçtim", "never
    mind"), or the message begins. A message you gave up
    cannot be written after that. A piece with no place goes with the
    message: "bir de şunu ekle: ...", "commit mesajına da şunu yaz:
    ...". The app begins such a piece in no other session by itself.
  - A "gönder" before anything is written sends nothing. It does not
    end the name, and it does not send a message that waits in another
    session: the model tells you that yours is not written yet.
  - Nothing is checked where you gave no name: "ona şunu yaz", "bu
    session'a", "ikinci tab'a", "çalışan session'a", "mevcut session'a",
    "Claude Code session'ına". A name of fewer than four letters is not
    checked either.
  - The session you had in front in Rex when you said the sentence is
    never refused. The fault is a blind pick of another session. And a
    word for the one in front that is in no list here ("favori
    session'a") would else cost you a question. A session that the model
    only read before is not in front: you would not see the message
    appear in it.
- Before Enter is pressed, the prompt is read and compared with the
  message: Enter sends all that stands there, and in a shell it runs it.
  Spaces and line breaks are left out on both sides.
  - Claude Code: the text after the prompt's mark has to begin with the
    whole message. A message taller than the screen has its start above
    what can be read (in a pane of 24 lines, from about a thousand
    letters on). Then the screen has to begin with a later part of the
    message, and what stands above cannot be compared.
  - A shell without a prompt mark: its input line is noted before the
    message is typed, and has to stand in front of the message with
    nothing between them. To note it, the line is emptied with Ctrl+C and
    Ctrl+U first. Those keys are pressed only when a shell is known to
    wait at its input line. When that is not known, or the line shows an
    open command ("dquote>"), nothing is sent there by voice.
  - Codex: how it draws its prompt has not been tried, so the message is
    only looked for in the prompt, as before.
- When a write into a session fails, no draft is known there any more.
  What the write may have left in the prompt is removed before the next
  message begins. If it cannot be removed, nothing is written there.
- `send` is refused when the program in the session changed after the draft.
- You count as told of what a session asks only when the model was given
  the question whole and was told to tell it. In a list of more than twelve
  sessions the model is told to be short. When more than three of them
  have a prompt open, the questions are not in the list, and your "evet"
  presses no key before that session was read to you.
- In such a long list the sessions with a prompt open stand once more at
  the end, with what each asks. In a test call with 59 sessions the model
  named the three that waited and said of none what it asks: their lines
  stood up to fifty lines above the note that tells it to.
- `draft`, `send`, `answer` and `interrupt` take the arguments they list and
  no other. A call with one more is refused, and nothing is done. In a test
  call you asked for the error on the screen to be written into a session.
  The model called `draft` with a "title" of its own, and its text went on
  with code that was not on the screen. The server left the title out and
  wrote the text. Such a call shows that the model thinks the tool does
  something it does not.
- `read` is refused while a message is being dictated. In real calls the
  model took a piece such as "and sum up the result for me" as a request to
  read the session.

### A refusal that did nothing

A refusal is an answer with `isError: true`. Some refusals come after a
part of the work: a draft was typed and could not be checked, or a key
was pressed and Rex did not confirm it in ten seconds. An app that tells
the model "nothing was done" after every error would then say something
false.

So the server marks the refusal of a call that changed nothing in Rex.
Such an answer carries `structuredContent: {"nothing_done": true}`
beside `isError: true`. The mark means that this call typed nothing,
pressed no key, sent nothing and brought nothing to the front. A marked
answer always has a text.

The mark speaks of this one call, and of Rex. It does not say more:

- It does not say that nothing was done for what you said. The app's own
  call for the same sentence may have typed your message a moment
  before. The model's call is then refused and marked, and the text of
  the refusal says that the message is written already.
- It does not say that the server's own notes are as they were. A
  refused `send` may forget the draft, and it uses up your "gönder".

So an app that adds a note for the model says "this call did nothing",
and it does not say that against the text of the refusal.

The server does not set the mark by hand at each refusal. It counts the
`rex` commands of each call that change something: `send`, `send-key`,
`focus`, the switch to another tab, bringing the app to the front, and
every command it does not know as a reading one. A reading command is
known by all of its arguments: one that begins as a reading one and has
another argument counts as one that changes something. The count goes
up before the command runs, because a command that fails may have been
carried out. A refusal gets the mark only with a count of zero.

No mark stands on an answer without an error, on a refusal after such a
command, or on a fault of the server itself ("the Rex server failed on
this call"). An app treats an error without the mark as a deed that may
have been done.

## Set it up

It needs Python 3 and the `rex` command. Add the server to `config.toml`:

```toml
[[mcp.servers]]
name = "rex"
hear_user = true
tell_model = true
see_front = true
hear_names = true
drives = ["Rex"]
command = "python3"
args = ["/path/to/open-skydive/integrations/rex/rex_mcp.py"]
```

`hear_user` lets the server take dictation: Open Skydive passes it each
sentence you say in a live call. It is off unless you write it. Without it
the tools work, but a piece of a dictated message is lost when the model
takes it for a request to itself, and no question is answered by voice.

`tell_model` lets the server bring news: see "News without asking".

`see_front` lets the server know which session you are looking at: see
"The session in front". It is off unless you write it.

`hear_names` lets the server give the names of your sessions for the words
the app's record of your speech should get right: see "Hearing two
languages and the terms of your trade" in docs/live-calls.md. It is off unless you write it. Without it the title
of a session is written down right only if its words are in
`realtime.vocabulary`.

`drives` names the apps this server is the way into. While Rex is in front,
Open Skydive then refuses the model's own typing and key tools, and tells
the model to use the server's tools. It is off unless you write it. Without
it the model can press a key in a session by hand, and such a key passes
none of the checks in "What the server refuses". In test calls the model
did that in about half of the calls where the server had refused a choice.
The mouse still works in Rex, and so does opening another app. What the
server has no tool for, such as a new tab, is then not done by voice.

With `drives`, Open Skydive also refuses the model's `open_app` after a
sentence that speaks of a tab or a session and names no app. In test calls
"Teslimat tab'ına geç" opened a browser, and another such sentence an
editor. Rex itself is not refused there, because the tab may be in Rex:
the model may bring Rex to the front and then use this server's tools. The
app that is in front already is not refused either.

A sentence that names its app opens it ("Chrome'da yeni tab aç"). So does
one with a word for a browser ("tarayıcıda yeni sekme aç"). An "evet" to
the model's question whether to open an app opens it too.

Only `open_app` is refused. Another way to bring an app to the front, such
as a link, is not covered. The rule holds while this server is not
connected too: the model then says that the server is missing. See "An app
that a server drives" in docs/live-calls.md.

Restart Open Skydive. The server appears under MCP servers in Settings, with seven tools.

### The names of a session

A session has two names. Its title is what the program in the pane wrote,
such as Claude Code's own summary of the work. The name of its tab is what
Rex shows on the tab. In a Rex with a name on every tab, most titles shared
no word with the name of their tab, and a shell had no title at all.

The list gives both: `tab 3 of 8 named "checkout-tests"`. A tool finds a
session by a part of either. When two sessions fit, the model is told to
ask you which one. Where the model is told of one session, in a read, when
a session is shown and in news, it gets the name of the tab as well.

The whole name of a tab means that session, also when another name has
these words in it. A whole title does not get past the others in this way.
A title is written by the program in the pane, and a program could write
the name of another session's tab there. A tab is named with Rex's own
commands.

The checks before a key is pressed go by the same two names. "Billing
session'ına izin ver" names the session whose tab or title has that word,
when no other session has it. A word that stands in one session's tab name
and in another one's title names neither, and no key is pressed.

The word for a tab goes with a name as the word for a session does:
"kampanya tab'ına şunu yaz: ...", "billing tab'ına izin ver", "checkout
tab'ındakini gönder".

Where your sentence names a session and the app acts on it with no model
in between, every session is read again first: a message that you begin
with a name ("checkout-tests session'ına şunu yaz: ..."), an answer
("billing olanına izin ver") and a send ("checkout olanı gönder"). The
same words must still name that session and no other. A tab may have been
named anew since the list was read. Where the names differ, the app makes
no call for that sentence, and the sentence is no piece of a message. The
tools read every session before they act in any case.

A sentence about another session is no answer to the one that asks.
"Checkout session'ına evet" presses no key in the billing session, also
when that is the only one with a question open. The same holds for:

- a name that two other sessions share ("billing'e evet", with
  "billing-api" and "billing-web" open);
- a name that fitted another session when you said the sentence, and is
  gone by the time the model calls;
- in a permission, the place of another session before "olan" ("üçüncü
  olana evet"), and a name that is no session's there ("foo olanına izin
  ver").

With a word for a session or a tab in it, a sentence answers only where
everything else in it is the answer, this session's name, or its place.
After the word for one session there may also stand a word for what is
asked there: "review session'ındaki plana hayır de", "review session'ı
izin istiyor, evet". That is a closed list (`ABOUT_THE_ASK`). Any other
word says which session: "bu session'a değil, api'ye evet" and
"session'lardan api'ye evet" answer nothing here.
The name has to be this session's alone. "Login session'ına evet" names
neither of two sessions with "login" in their names, also when only one of
them asks. And "logistics" is no "login", though the two begin alike.
Where the model calls `answer` for a session that asks nothing, the
refusal names the session that does ask, with its question. The model
then tells you both and asks whether your answer is for that one.

None of these is an answer for another session: "foo session'ına evet",
"üçüncü session'a evet", "session 3'e evet", "session numara 1", "tab 1",
"session on bir'e evet". The model then tells you that the session you
named asks nothing, and which one does. "Bekleyen session'a evet" and "bu
session'a izin ver" name no session and stay answers.

A number that says which session is no number of a choice. Before, "hayır,
session 1" picked the first choice, which is a yes. A place goes with the
word it stands with: "tab 3'teki session'a evet" is for the session in the
third tab, and not for the third session of the list. A short name such as
"api" counts only where one session has it.

With a word that refuses in the sentence, only a choice that refuses is
picked, however the sentence picks it. "Hayır, bir" and "vazgeç, bir" do
not pick a first choice that is a yes. "Mavi olmaz" and "mavi değil" do
not pick "Mavi", and "çilek olmaz" ticks no box. Before, the name or the
number in such a sentence picked its choice. The words are in `REFUSING`:
every no, every word that takes back or stops, "değil", "hariç", "sakın"
and the like, and each verb of a yes turned round ("onaylama", "etme").
A choice refuses when its first word is a no ("No, keep it", "Cancel").
A choice's first word still picks it: "stop" for "Stop here", and not for
"Continue and never stop".

No such list is ever whole: Turkish turns every verb round with an
ending, and "sonra yaparız, tamam" refuses with no such verb at all. So
the list is of the ways to grant. A permission and a plan are granted
only by a sentence whose every word this server knows:

- a yes, with small words: "evet", "tamam izin ver", "sanırım evet", "iyi
  olur", "sorun değil evet";
- this session's name or place, with or without a word for a session:
  "review session'ına izin ver", "ikinci tab'a evet". Before "olan" the
  name may be two or three words: "payment webhook olanına izin ver".
  Together they have to be this session's name and no other's;
- a verb that tells to do it, and one word before it: "bunu yapsın evet",
  "dosyayı silsin evet", "push etsin evet". The verbs are a closed list
  (`TELLS_TO`): "reddetsin" has the same ending and is none;
- one word before "için": "commit için evet".

The one word before the verb or before "için" says what is done. It is no
word that says when, whether or how often (`NOT_DONE_TO`), and no verb that
says "if" or "when": "yarın yapsın evet", "eğer yapsın evet", "hep yapsın
evet", "bitince yapsın evet" and "neden yapsın evet" press nothing.

Anything else presses nothing, and the model asks you again: "silmesen
iyi olur", "silmemeni istiyorum tamam", "foo evet", "onaylama, bir".
Beside a number every other word has to be a small word or name this
session, in any question: "yapsın, bir" presses nothing.

In a question with choices of its own the words are a choice's name, so
any word may stand there. But a verb that may be turned round picks
nothing, unless it is a word of the choice's own name: "maviyi seçme",
"seçme, bir". Such a verb is known by "-ma" or "-me" inside the word, so
"deneme" and "zaman" read as one too. "Deneme" still names a choice
"Deneme ortamı". "Silme" does not name a choice "Sil".

A place before "olan" is a choice's in a question with choices of its own
("ikinci olanı seç"). In a permission and in a plan it is one only with a
word for a choice ("bir numaralı olan"). Otherwise it is a session's
("üçüncü olana evet", "birinci olanı seç"), and it is then no number of a
choice either.

Small words name no session: "commit için evet" is not about the session
called "Login için test", and "just yes" names no session called "Just fix
it". A title is often a whole sentence. Nothing is done in a session
because a small word of its title was said. A refusal still counts them:
with a tab called "sonra", "sonraya evet" is about that tab.

In a question with choices of its own, a word that picks a choice by its
name is not taken for the name of a session ("mavi olsun", with a tab
named "mavi-tema"). In a permission and in a plan it is: a yes there is
given to one session and to no word of its choices.

| In a Rex with 59 panes | By the title alone | By title and tab name |
|---|---|---|
| Sessions that one word of yours can name | 34 | 55 |

A name with a sign in it is also called by its parts: a tab called
"billing-api" by "api". In that Rex 22 of the 59 tabs had such a name.

### How the server reads Rex

Before each tool call the server reads every terminal pane: its title, the
program in it, and what that program reports. It reads the panes of one Rex
session with one call, `rex do` with a short script. The script is the same
for every Rex. It gets the panes as arguments, and it calls three methods
that read: `title`, `process` and `program_status`.

| Reading a Rex with 59 panes | Time |
|---|---|
| Three `rex` calls for each pane, as before | 1.4 seconds |
| One call for each Rex session | 0.2 seconds |

A Rex without `rex do` is read pane by pane, as before. So is a pane whose
answer did not come whole. Both ways give the same list.

## What leaves your computer

`read` gives the model the text of a terminal, and the model runs at your
realtime provider. Ask it to read a session only if that text may go there.
`sessions` gives it the titles, programs and folder names of every session.

With `hear_names = true`, words of the sessions' titles, of the names you
gave the tabs and of the groups go to the provider when each call starts,
whether the model asks for the list or not. They are the words its record
of your speech should get right. Without the setting no title leaves
before the model calls `sessions`.

To keep some sessions away from the model, name the groups it may see.
`REX_ONLY` in the server's `env` takes the labels or IDs of Rex sessions,
with commas between them:

```toml
[mcp.servers.env]
REX_ONLY = "personal,notes"
```

The other groups do not exist for the server then. Their sessions are not
listed, read, written to or watched, and no word of their titles is given
for `hear_names`. Without `REX_ONLY` it sees every group.

## Try it without Rex

`fake_rex.py` answers like `rex` with four made-up sessions and changes
nothing. Set `REX_BIN` to its path in the server's `env`. The tests use the
same idea:

```sh
python3 -m unittest discover integrations/rex
```
