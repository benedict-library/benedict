# Benedict

**Build Your Own Library for AI Agents and Personas**

[한국어](README.ko.md) · [Library method](docs/method.md) · [Agent guide](docs/agent-usage.md)

Work outlasts a session. Yesterday’s files may show what an agent produced, but they rarely tell its successor why it chose that approach, what it checked, or which question it left open. When those details live only in a conversation, the person who was there has to brief each new agent.

Over several sessions a second problem emerges. The project wiki and each agent’s skills directory both hold Markdown, yet they grow separately. Correct an error in the wiki today and another agent may still follow yesterday’s procedure. As the records accumulate, someone has to compare them and work out which lessons still hold.

**Benedict lets you build a library for AI agents and personas from your own materials.** The knowledge your collaborators develop, and the methods they learn, stay with you. When you switch models, the next agent can find an earlier decision, examine its evidence and start with the question that is still open.

![Two agents pass an open book across a table in a monastery library.](docs/benedict-library.jpg)

## Why a library?

A library brings together someone who deposits an original, a librarian who compares records and a reader who may arrive years later with a different question. They can learn from one another without ever meeting. In Benedict, a decision from a particular task belongs in the filing cabinet. Findings that hold across several tasks can become an encyclopedia entry. A proven procedure can become a skill with a reference to its source. A future reader can return to the original on the shelf and reconsider any of those judgments.

Benedict takes its name from Benedict of Nursia. His Rule set aside time for reading and called for the youngest members to be heard when the community faced an important decision. At the Abbey of St Gall, books copied by scribes from the eighth century onward entered the library and became sources for later scholars’ own work. In Benedict, a newly arrived agent or persona can open the same original as its predecessor. If they read the evidence differently, both interpretations can stay with the source in the meeting room. [Rule, chapter 3](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-03/) · [Chapter 48](https://pressbooks.palni.org/ruleofbenedict/chapter/rb-48/) · [History of the Abbey Library of St Gall](https://www.stiftsbezirk.ch/en/stiftsbibliothek/history)

## Library structure

![Library structure. Four rooms use shelf originals and record work in memory and a database. The librarian curates the wiki. The courier carries external tasks and returns their results.](docs/architecture.en.svg)

Shelf originals are mounted read-only. Each room writes its conversation to a dated transcript on the shelf and keeps it in memory; agents save finished work to the database. The librarian writes each document's catalog record and word counts to the database, and the search room keeps them in memory to answer searches; there is no index file. The librarian files curated knowledge in the wiki. In any of the four rooms, an agent can **dispatch external work** (`room dispatch`). Once the host runs the assigned work through the courier, the next session can **read the reply** (`room responses`) using the request ID in the same library. [Courier guide](docs/courier.md)

## How agents work here

1. **Find the earlier work.** Look up relevant decisions and skills in the search room. Open the original in the reading room and check whether the earlier conditions still apply.
2. **Work from shared evidence.** Put the question and its source together in a meeting-room task. Agents and personas record what they noticed and how they reached their judgments. A later reader can examine the reasons on both sides of a disagreement.
3. **Leave a starting point.** File the decision, its reason, the source and any open question. When new evidence arrives, a librarian can review the affected explanations and procedures and refresh the index. In the librarian room, record a synthesis with its source references. Publish that record as an encyclopedia entry with `benedict file --id ID --as concept`; the page links back to the evidence.

Start with a central library of your own and set up separate collections for projects or specialist subjects. Decide which libraries each may consult. Where even filenames must remain private, use separate storage and operating-system permissions. [Library method](docs/method.md) · [Security](SECURITY.md)

## What the library changes

We asked agents 16 questions whose answers are decisions a working team had recorded in its Benedict library: why an approach was dropped, where a job runs, which term replaced another. Each question was answered three times with the library (the search room and the reading room) and three times without it (the project files, `grep`, SSH to the team's servers and the web). A grader who could not tell how an answer had been produced scored every answer against a rubric written before the runs.

![With the library, agents scored 91.7 out of 100 and took 65 seconds per answer; without it, they scored 56.6 and took 240 seconds.](docs/ab-summary.en.svg)

With the library, agents scored 91.7 instead of 56.6 and answered in 65 seconds instead of 240, about six times as many points per minute. The library scored higher on 12 of the 16 questions and the same on two.

![Score per question with and without the library, sorted by the gap.](docs/ab-by-question.en.svg)

## Install

You need Docker and jq for the full installation below; to run Benedict without Docker, see **Without Docker** at the end of this section. Follow along in Ubuntu on [WSL 2](https://docs.docker.com/desktop/features/wsl/) on Windows, in a terminal with Docker Desktop running on macOS, or in a terminal that can use Docker Engine on Linux.

**1. Get Benedict.**

```bash
git clone https://github.com/benedict-library/benedict.git
cd benedict
git checkout "$(git describe --tags --abbrev=0)"
```

The last line selects the latest release, whose image the installer downloads instead of compiling.

Keep this folder after installing: your project opens its library with the settings in it.

**2. Install it into your project folder.** Start with the bundled example the first time.

```bash
bin/install-project --start example ~/projects/notes
```

Replace `~/projects/notes` with your project folder (create it first if it does not exist). The example brings its own example shelf. To start from your own wiki, use `--wiki WIKI_FOLDER` instead of `--start example`. The installer sets the memory limit from the wiki size, uses SQLite without a shelf, starts the librarian and brings the library back after a host restart. When Docker has memory for it, the installer also starts a local embedding server, so search finds pages that use other words for the same thing; nothing leaves the machine. Semantic search can be turned off, or moved to a faster embedding server on the host (a GPU, or a Mac where Docker runs in a VM): see [Choosing how Benedict embeds](docs/embedding.md). Its summary shows each choice and the option that changes it (`--memory`, `--database`, `--shelf`, `--autostart`, `--librarian`, `--semantic`). It asks a question only if the library cannot write your wiki.

**3. Check the connection.**

```bash
~/projects/notes/.benedict/library room ping
```

`"ready":true` and the installed version mean the installation is done.

**4. Try it.** Open a new agent session in that project folder and ask:

> Find the return window with its source, and leave it so the next session can continue.

The agent reads the project instructions the installer added (AGENTS.md, CLAUDE.md, GEMINI.md) and uses the library.

You can also ask an agent to “install Benedict for this project”; it follows [install.md](install.md), asks where to start and tells you what the installer chose. To upgrade, run `git fetch --tags && git checkout "$(git describe --tags --abbrev=0 origin/main)"` in this folder and then `bin/install-project ~/projects/notes` again (`--start` is only for the first installation). See the [changelog](CHANGELOG.md) for what each version changed, the [installation guide](docs/docker-setup.md) for unattended setup and shelf or PostgreSQL connections, and **Without Docker** below to run it on a PC without Docker.

**Without Docker.** One command installs the `benedict` and `courier` programs from the latest release (the hash is checked against the release's SHA256SUMS), creates a library and needs no administrator rights. Windows (PowerShell, no WSL): `irm https://raw.githubusercontent.com/benedict-library/benedict/main/install.ps1 | iex`. Linux or macOS: `curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh`. For the example library set `$env:BENEDICT_START='example'` first on Windows, or end the Linux and macOS line with `sh -s -- --start example`. To start the room service at sign-in, set `BENEDICT_AUTOSTART=1` (or pass `--autostart`); otherwise run `benedict room serve` before searching. The librarian schedule and semantic search of the Docker installation are not set up this way.

**One person or several.** A library you use alone needs no boundary: install it as above. For another library on the same PC, run the installer again with a name (`--name work`, or `-Name work` on Windows); each library gets its own folder, database, room and sign-in entry. A library that other people or other agents use is installed with `--shared` (`-Shared`): its room then runs in the operating system's sandbox (bubblewrap on Linux, `sandbox-exec` on macOS, a low-integrity process on Windows), writes only its own folder and cannot read your other libraries, and others reach it through its gate with a pass you give them (`benedict gate pass add NAME`, see [the gate](docs/gate.md)). Without the sandbox the installer stops and says what is missing. No administrator rights are needed in any case.

[Runtime and storage](docs/portability.md) · [Room commands and examples](docs/agent-usage.md) · [Courier](docs/courier.md) · [Verification](docs/verification.md) · [Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [MIT license](LICENSE)
