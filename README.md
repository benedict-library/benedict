# Benedict

**Build your own library for AI agents and personas.**

[한국어](README.ko.md) · [Library method](docs/method.md) · [Agent guide](docs/agent-usage.md) · [Changelog](CHANGELOG.md)

## Install in one line

No Docker, no Python, no administrator rights. The installer checks the download against the release's SHA256SUMS.

**Windows** (PowerShell, no WSL)

```powershell
cd your-project
irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex
```

**Linux · macOS**, inside the project whose decisions your agent should know

```bash
cd your-project
curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh
```

**Then**, in a new terminal (the room already runs):

```bash
benedict search WORDS      # find a past decision of the project
benedict read PATH         # read the original the search names
```

- **Your project is the library:** the installer asks first; then its `.md` and `.txt` documents are found from the first search on, without what git ignores. The folder is only read. The room follows what you write there; `--folder DIR` (Windows: `$env:BENEDICT_FOLDER`) takes another folder.
- **Ask an agent:** "install Benedict for this project" follows [install.md](install.md): this one-line install, and Docker only when you ask for it.
- **Claude Code · Codex:** on Linux and macOS the installer adds a plugin that begins a conversation with the library and brings its earlier answers and the sentences nearest each request; they go with the request to the model your agent uses (Codex asks you to trust it in `/hooks`). Leave it out with `--no-hooks`. [Hooks](docs/hooks.md)
- **Search by words and by meaning:** the installer also sets up a small embedding server on your computer (340 MB once, 0.5 to 0.7 GB of memory while the room runs), so a question finds a document that says it in other words or another language. Words work at once; meaning follows in the background. Leave it out with `--semantic off` (Windows: `$env:BENEDICT_SEMANTIC='off'` first). [Embedding](docs/embedding.md)
- **No documents yet:** try the example library. Linux · macOS end the line with `sh -s -- --start example`; Windows runs `$env:BENEDICT_START='example'` first.
- **The librarian runs beside the room** on Linux and macOS: once a day it refreshes the index and looks for work the library needs, such as broken links. Leave it out with `--librarian off`.
- **The room starts by itself:** now and at every sign-in. To start it yourself (`benedict room serve`), add `--no-autostart` (Windows: `$env:BENEDICT_AUTOSTART='0'` first). An account without its own systemd, such as a container, is told to start it.
- **Another library:** run it again with `--name work` (`-Name work`).
- **Shared with other people or agents:** `--shared` (`-Shared`) runs the room in the operating system's sandbox; see [the gate](docs/gate.md).
- **Remove:** `--uninstall` (`-Uninstall`); the library folder stays.

![Two agents pass an open book across a table in a monastery library.](docs/benedict-library.jpg)

## Why a library?

- **Work outlasts a session.** Files show what an agent produced, not why it chose that way, what it checked or what it left open.
- **Wiki and skills drift apart.** Fix an error in the wiki and another agent may still follow yesterday's skill.
- **Benedict keeps both in one library you own.** The next agent, on any model, finds the earlier decision, checks its evidence and starts from the open question.
- **The name** comes from Benedict of Nursia, whose Rule set time for reading and heard the youngest member before a decision. [Rule, chapter 3](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-03/) · [Chapter 48](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-48/) · [Abbey Library of St Gall](https://www.stiftsbezirk.ch/en/stiftsbibliothek/history)

## What the library changes

16 questions whose answers are decisions a working team had recorded in its library, each answered 3 times with the library and 3 times without it (project files, `grep`, SSH to the team's servers, the web). A grader who could not tell which way an answer was produced scored them against a rubric written before the runs.

![With the library, agents scored 91.7 out of 100 and took 65 seconds per answer; without it, they scored 56.6 and took 240 seconds.](docs/ab-summary.en.svg)

- **Score:** 91.7 with the library, 56.6 without.
- **Time:** 65 seconds instead of 240, about six times as many points per minute.
- **Questions:** higher on 12 of 16, the same on 2.

![Score per question with and without the library, sorted by the gap.](docs/ab-by-question.en.svg)

**Earlier decisions in real work (0.5.20).** We took 62 decisions the lead of a working team had made in earlier sessions. In each one the lead had turned down the agent's recommendation, and a wrong guess would have been costly. A new agent got the same situation and options and picked what the lead would choose: once with the library, once without it (no library, no session logs). A third run was handed the recorded decision, to check that every case could be answered. Claude Opus 5.5, one run per case.

- **Correct:** 54 of 62 (87%) with the library, 21 of 62 (34%) without.
- **Split cases:** in 35 cases only one side was right, and 34 of them were the library side (sign test, p ≈ 1×10⁻⁹).
- **Check:** 62 of 62 when the decision was handed over.

## Library structure

![Library structure. Four rooms use shelf originals and record work in memory and a database. The librarian curates the wiki. The courier carries external tasks and returns their results.](docs/architecture.en.svg)

- **Shelf:** originals, mounted read-only.
- **Four rooms:** search, reading, meeting and librarian rooms; each keeps its work in memory and a dated transcript on the shelf.
- **Librarian:** writes each document's catalog record to the database and files curated knowledge in the wiki.
- **Courier:** carries external work (`room dispatch`); a later session reads the reply (`room responses`). [Courier guide](docs/courier.md)

## How agents work here

1. **Find the earlier work.** Search for decisions and skills, open the original in the reading room, check that its conditions still hold.
2. **Work from shared evidence.** Put the question and its source in a meeting-room task; each agent records what it saw and why it judged so.
3. **Leave a starting point.** File the decision, its reason, the source and the open question; publish a proven synthesis with `benedict file --id ID --as concept`.

- **Start central, then split:** one central library of your own, separate libraries per project or subject, and a rule for which may read which. [Library method](docs/method.md) · [Security](SECURITY.md)

## Install with Docker

Use this for PostgreSQL, or to keep the library in containers. The one-line install above already runs the librarian and searches by meaning. You need Docker and jq (Ubuntu on [WSL 2](https://docs.docker.com/desktop/features/wsl/) on Windows).

```bash
git clone https://github.com/benedict-library/benedict.git
cd benedict
git checkout "$(git describe --tags --abbrev=0)"
bin/install-project --start example ~/projects/notes
~/projects/notes/.benedict/library room ping
```

- **Keep the checkout:** the project opens its library with its settings.
- **Your own wiki:** `--wiki WIKI_FOLDER` instead of `--start example`.
- **Done when** `room ping` shows `"ready":true` and the version.
- **After an update** `room ping --shelf check` shows how many originals the shelf holds; `"empty":true` means no shelf is attached.
- **Try it:** open an agent session in that folder and ask, "Find the return window with its source, and leave it so the next session can continue."
- **Choices** are shown in the summary (`--memory`, `--database`, `--shelf`, `--autostart`, `--librarian`, `--semantic`). [Embedding choices](docs/embedding.md) · [Installation guide](docs/docker-setup.md)
- **Upgrade:** `git fetch --tags && git checkout "$(git describe --tags --abbrev=0 origin/main)"`, then `bin/install-project ~/projects/notes`.

[Runtime and storage](docs/portability.md) · [Room commands](docs/agent-usage.md) · [Verification](docs/verification.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
