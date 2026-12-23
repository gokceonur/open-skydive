# Security

## Reporting a problem

Please report security problems privately, not in a public issue:
**[Report a vulnerability](https://github.com/Rikinshah787/open-skydive/security/advisories/new)**
(the repository's Security tab, then Report a vulnerability).

Say what the problem is, where it is in the code (file and commit), and how to make it happen. A report with steps that show it working is checked first. You will get an answer in the advisory thread, and a fix is credited to you there unless you ask otherwise.

## What is in scope

Open Skydive sees the screen, clicks, types and can run from a phone, so these matter most:

- the phone page and anything that lets someone else reach it (see [docs/phone.md](docs/phone.md#who-can-open-it)),
- ways around the pause before it sends, posts, pays or deletes, or before it types into a password or card field,
- ways around the blocked commands and the terminal guard,
- API keys or screenshots leaving the computer other than to the model provider you chose.

Only the latest code on `main` is supported.
