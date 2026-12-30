# Changelog

All notable changes to this project are written here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- `LIBRARY_SHELF_CLOSED`: originals whose path matches, such as identity papers, are kept by name only and `read --pages` does not open them for an agent. Originals kept by `LIBRARY_SHELF_PRIVATE` could be read by naming their pages, and still can ([docs/agent-usage.md](docs/agent-usage.md)).

## [0.7.0] - 2026-12-30

A library can be shared through a private git repository, many can search at once without waiting for each other, a document just written is found by the next search, and mail on the shelf is read with its attachments. The [README](README.md#what-the-library-changes) has a new example of what a library is for: an agent checks in the decision records who chose an existing approach.

### Added

- `benedict share` puts a library's pages in a private git repository for another library to read. The first time it shows what would go and sends it after one `--yes`: the pages the library made and, when it has a shelf, its text originals (`--scope` chooses otherwise). A document with a secret value or personal data is held before git sees it, and a repository anyone can read is refused ([docs/share.md](docs/share.md)).
- `benedict shelf follow NAME REPOSITORY` reads a library someone shares as a shelf of this one. It is found at once, and the librarian brings it up to date in each scheduled cycle; `shelf remove NAME` stops it and deletes the copy.
- A mail kept as it arrived (`.eml`) is read like an archive: page 1 is its headers, its body and the list of its files, and the next pages are the files it carries. With `eml` in `LIBRARY_SHELF_READ` a mail is found by what it says and by what is in its attachments.
- `benedict index --original shelf:PATH` reads and indexes one shelf original that was just written, without a walk over the wiki and the shelf. Its vector is made by a later cycle; until then its name and words find it. For an original that is no longer on the shelf it takes it out of the index. A shelf that does not open, or is empty, removes nothing.
- `LIBRARY_INTAKE_SECONDS`: the intake command also runs between the daily cycles, on the clock (`3600`: every full hour).
- The librarian finds shelf originals that no page names. With `LIBRARY_SOURCE_LIMIT` set, each is an item of the work list (`new_source`): whoever takes it is asked to add to the page about the same thing or to write one, and it closes when a page names the original or its folder. Off unless set ([docs/agent-usage.md](docs/agent-usage.md)).
- `benedict librarian --pick-round`: only the pick of a cycle, for a schedule that writes up quiet workplaces beside the librarian.
- The `shelf_text` step of a librarian cycle has `unread`: how many originals have no text, by the reason the reader gave.
- `LIBRARY_SHELF_PRIVATE_EXCEPT`: originals whose own file name matches are read although their path matches `LIBRARY_SHELF_PRIVATE`, such as a contract in a folder of certificates.
- A guide for moving a library to another computer ([docs/move.md](docs/move.md)).
- `tests/install-ps1.ps1` installs, uses and removes a library with the Windows installer, and the Windows check runs it.

### Changed

- The room answers searches side by side. It took one request at a time, so searches that came together waited for each other. The SQLite inside is 3.51.3, which this needs; it also fixes a rare loss of a write beside a checkpoint.
- Another program is waited for while it is alive, not for a time. A central search asks another library's gate, a search asks the room and a question asks the embedding server on a second connection whether it is there; a sign of life starts the count again, and five asked in vain end the wait. Fixed limits had cut work that was only slow. The settings that name seconds (`LIBRARY_GATE_TIMEOUT` and the like) limit the wait as before.
- The courier sets no time limit (it stopped a command at 300 seconds). `--timeout` is accepted and limits nothing, and `COURIER_TIMEOUT` is not read. A library slower than 15 seconds still gets the record of a run.
- A gate asked by many at once lets them wait their turn, where it refused the ninth.
- A cycle that a change in the wiki starts reads the wiki pages only. New originals are read by a requested or a scheduled cycle, as before. The look for upkeep work takes the names and titles of originals from the index instead of reading the shelf again.
- `benedict backup snapshot` gives Git its documents as lists instead of running it four times for each. A snapshot of 3,000 documents took 21 seconds and takes 1; the archive holds the same documents.
- A search is faster: the kept texts of the originals among its hits are read in one query, the question is compared with the vectors faster, and earlier answers and work notes are looked up while the search runs.
- `benedict mask` masks a text whole instead of line by line, so a table keeps the heads of its columns. `--jsonl` still goes line by line.

### Fixed

- A document just written is found by the next search. The room loaded the whole index again for every new version and answered from the old one until then, one to four minutes in a library of 96,000 documents. It now reads the documents that changed; more than 500 changes, new vectors and PostgreSQL still load it whole.
- Searches go on while a large change is indexed. The index held the database while it read the whole wiki and shelf. Documents are now read with nothing held, and what changed is written in short parts. With 3,000 changed pages among 90,000 documents, the slowest search during the index took 0.4 seconds in both of two runs, and 1.8 and 26.4 seconds before. A first index is written as before.
- A document asked for by its own file name or title comes first in a search.
- Documents that came last get their vectors first, and within a day the shorter pages first. A cycle took them in the order of their paths, so a new original could wait behind many older ones.
- A search finds what other sessions found or decided on their reading-room work however old it is. It looked at the latest 3,000 notes only.
- The librarian no longer hands over a quiet workplace whose notes only say what was searched, read or run, and it finds the quiet workplaces in one read of the records.
- The librarian beside a room keeps the same vectors as the room. It made the vector of a long original again, cycle after cycle.
- Work handed to a room that is held up is no longer lost. A client gave up after 30 seconds; it now waits as long as the room lives.
- What an agent reads no longer shows a birth date after its label or under it in a table, the unit of a building or the home address of a person. The street address of a company stays.
- npm tokens, Slack webhook addresses, bot tokens of the form NUMBER:KEY and PGP private keys are taken out of what is kept, as other secret values are.
- `LIBRARY_SHELF_PRIVATE` also holds for the files inside an archive or a mail, and the originals follow it when it changes.
- An office document (HWPX, DOCX, XLSX, PPTX) whose pictures unzip to more than the reader's 256 MB is read from its text parts. It was refused with `ZIP_BOMB`.
- The lock file an office program keeps beside an open document (`~$name`) is no longer taken as an original.
- A link whose name holds brackets, such as `[[[Notice] Plan]]`, can be repaired.
- An ordinary Korean word before a title is no longer starred as a name (`정리해 대표님` became `정*해 대표님`). Common words and what follows them are told apart by a word list; a word that could also be a surname and a given name is masked as before.
- What an agent is asked to do for pages with the same title says which line is the title.
- On PostgreSQL a search no longer reads every record, and reading the records no longer locks their table.
- A record written while another process writes the SQLite database waits until it is free; it gave up after 10 seconds.
- The room's memory no longer grows with the clients it serves on Linux.
- What an agent saves, or keeps in a reading room or a meeting room, through a gate that gives no challenge (a relay in front of a library on another computer) goes with the agent's name (`"agent"`), so the record there can say who kept it.
- Removing Benedict on Windows leaves the user's `Path` as it was before, with the `;` it may end in.
- On Windows the room reads the library's `settings.env`, as it does on Linux and macOS. Each line is taken as a value and never run. A library installed with `-Shared` reads them from `NAME.settings.env` beside its settings script.

## [0.6.0] - 2026-12-25

A library installed in one line now runs its own librarian, reads several shelves and brings outside sources in; agents on other computers come in with their own key and, where the owner lets them, save and work in the rooms; a run is shown the earlier runs like it; and secret values stay out of the records.

### Added

- The one-line installer starts the librarian beside the room (`benedict-librarian[-NAME]` systemd user service or launchd agent), with the cycle a Docker installation runs (`librarian --iterations 365 --interval 86400`), so a library installed without Docker is kept on its daily schedule too. `--librarian off` leaves it out, `--no-autostart` leaves both to you, and `--uninstall` removes it.
- A library installed without Docker reads several shelves by name: `benedict shelf add NAME DIR`, `shelf remove NAME|unnamed` and `shelf list` keep them in the registry row (`"shelves": {"NAME": "DIR"}`), and an original is read as `shelf:NAME/PATH`, the same path a Docker installation gives its mount at `/shelf/NAME`. Before, only one folder (`shelf_root`) was possible, and a link to another folder was refused, so a library with originals in several places needed Docker.
- Settings of your own for a library installed without Docker go in the library's `settings.env` (`NAME=VALUE` a line): the shell's settings file, the room and the librarian read it after the installer's, so it can point at another embedding server or add a judge, and a later install never writes it. A library installed with `--shared` reads them from a file beside the owner's own settings, which the programs inside its sandbox cannot write.
- The one-line installer gives the room and the librarian a memory limit on Linux (`MemoryMax`, `--memory SIZE`, 1G by default as a Docker installation's), so a library that grows cannot take the computer's memory.
- The librarian brings outside sources in: with `LIBRARY_INTAKE_CMD` it runs the operator's command in each scheduled cycle with the library key and the intake folder of the shelf (`LIBRARY_INTAKE_DIR`, default `intake`), and indexes what the command wrote in the same cycle. A failed command is a failed step under `steps.intake`, and the next cycle runs it again. `--shelf-add-intake NAME=DIR` mounts that folder writable for the librarian only.
- How a shelf follows a git repository: the intake command pulls a clone of the library's own in each scheduled cycle, and the same cycle indexes what came in. The [portability guide](docs/portability.md) has the setting, and a test runs it, with a clone that has commits of its own as the case that must fail.
- The librarian takes in the pictures and other media on the shelf. `LIBRARY_SHELF_PICTURES` names the extensions of pictures: each is indexed by its name, folders, size and time, and its vector is made from the picture together with that text, so a search finds a photo by what it shows. `LIBRARY_SHELF_NAMES` names those kept by name only (video, audio, mail, fonts). `LIBRARY_PICTURE_CMD` converts formats the embedding server does not open. Paths that match `LIBRARY_SHELF_PRIVATE` are neither read nor embedded as pictures.
- `librarian --work-sort` asks and reads the sorter's answers without looking at the library again. A look reads every document and took 108 seconds in a library of 92,000 originals.
- `librarian --work-answer` takes an agent's answer to open `broken_link` items. The librarian checks it, writes the pages itself, keeps the answer under the agent's name with the lines as they were, and tells back what it refused.
- The librarian sorts its work list before it hands work out. With `LIBRARY_SORT_LIMIT` set, it asks `LIBRARY_SORT_COMMAND` or the courier whether code, a judge or an agent does an item, writes what code or a judge settles into the page itself, keeps the reason and the lines as they were, and hands only the rest to an agent. `librarian --work-list` shows who does each item. Without the setting nothing changes.
- `LIBRARY_WORK_LIMIT=0` looks and sorts without handing work out, for agents that take it from `librarian --work-list`.
- The librarian hands the work that matters first. `librarian --work-value` keeps what an open item of the work list is worth, a value from 0 to 1 from whoever judges it, and the list and the hand-over follow it: the most valued first, then the newest. Until now items went by their number, which on a first look is the alphabet of the file names, so a library with thousands of items worked through them by name whatever they were about.
- `search --near N`: a central search takes N hits of each library it reads and leaves none out for its distance, so a screen can put every library's documents in one list from one search. Asking each library with a search of its own took 5 to 11 seconds for sixteen libraries and lost some of them. Without the option a search is as before: three hits of each, within `maxd`.
- The courier asks the library, before each run, for earlier runs like it (its reason and command) that works kept with `work ran`, and shows up to three on standard error with the command that opens their work, so the agent can take up what was done. A search past `COURIER_RECALL_SECONDS` (default 5; 0 turns it off) is skipped and the run goes on.
- `task answer TASK --stdin PATH` takes what the worker printed on standard input, named like `task add --stdin PATH`, so a caller on another machine whose file the library's computer cannot see still gets the fallback.
- `task hand TASK (PATH | --stdin PATH) --ask TEXT` hands a work over in one command: it puts the material (key `재료`, or `--key`) and the instruction (key `지시`) into the meeting-room task and gives back the request to send, which names only the task and the commands `task get TASK 지시`, `task get TASK 재료` and `task put TASK 회신`, so the material and the instruction never travel in the request. `--text` prints the request alone.
- `task answer TASK [--fallback PATH]` takes a handed work's answer from the task's `회신` slot. Only when the slot is empty it gives back what the worker printed (the file `--fallback` names), marked `"from": "fallback"` and with a line on standard error, so an answer that did not come through the meeting room is counted apart. With nothing in the slot and nothing printed it fails. Both speak English unless `LIBRARY_LANG` is Korean.
- Both go through a library's gate the way `task add` and `task get` do.
- `work note ID JUDGMENT SOURCE`: when SOURCE is a file this client can read, the note keeps the head and tail of that file (40 and 20 lines) beside the judgment, so the next session reads the evidence in the reading room instead of a path on a machine it may not reach. Other sources stay as given.
- `courier --show N|all` shows that many characters, or every line, for one run; the note on hidden lines says so. Agents had read long output in line ranges one call at a time.
- The gate takes `save` from a caller the owner granted saving: a pass issued with `benedict gate pass add NAME --save`. It takes `--query`, `--refs`, a question and an answer, and keeps the record in the library behind the gate. Other callers, and passes while the gate is limited, are refused.
- `benedict save --library KEY` sends the save through that library's gate when the registry row names one, instead of failing with `missing wiki_root`.
- A caller granted saving at a gate works in that library's reading room: `work open`, `note`, `show` and `list` go through the gate, and `benedict work … --library KEY` sends them there when the library is reached by its gate. A note's source stays text there, never a file of the library's computer.
- The same caller uses that library's meeting rooms: `task open`, `list`, `get` and a value put or added through the gate, which hands the value to the command on standard input; a file the caller adds is read on the caller's side.
- An agent calls a gate without a pass by proving itself with its own key: on its first call `benedict` makes an Ed25519 key under its name (`LIBRARY_AGENT`) in the account's Benedict folder, asks the gate for a one-time challenge (`{"cmd":"nonce"}`) and signs it with the command. The gate keeps the name with its public key (`gate-beings`) on the first call from its own computer, and from other computers after `benedict gate keys open`. Another key under a kept name, a signature by another key and a used challenge are refused.
- `benedict gate key` shows this agent's name and public key, made on first use, and `benedict gate keys add NAME PUBLIC` keeps an agent on another computer with that key, so a gate's owner lets known agents in without opening new names to every computer.
- `benedict gate keys save NAME` lets a being kept by its key save through the gate, as a pass issued with `--save` does, so an agent on another computer that keeps records here needs no pass; `gate keys list` names them under `save`.
- What a being the outside verifier proves may do is the verifier's answer, under `"may"`: `"save": true` lets it save, and `"tasks": PREFIX` lets it work in the meeting-room tasks whose names start with it. Without it the being searches and reads this library only.
- `LIBRARY_GATE_VERIFY_COMMANDS` names further commands that are the verifier's to answer, beside `challenge`, `memory`, `alarm` and `who`.
- `LIBRARY_GATE_KEYS=kept` lets only the agents already kept with their key in at a gate, and `off` takes no agent's own key. Behind a reverse proxy or a tunnel every call looks like one from the gate's own computer, whose new names are kept otherwise.
- `benedict gate pass open` opens closed or limited passes for everything they were issued for.

### Changed

- Items without a value are listed and handed newest first; they went oldest first before.
- `install.md` leads an installing agent to the one-line installer with the project's own folder (`--folder`), and keeps the Docker steps for when the user asks for Docker, the librarian's schedule, PostgreSQL or a separate shelf. It asked for Docker and jq first and offered only the example, an empty library or a wiki, so a new agent stopped at the Docker check or set up a library without the project's documents. README's "Ask an agent" now sits with the one-line install.
- A being a gate's verifier proves sees the hits of that library only: its search shows no other library, reading-room note, saved answer or side step.

### Fixed

- A link fixed while the librarian was looking no longer comes back to the work list. A look reads every document first and wrote the list minutes later from what it had read; what it would open or change is now read once more.
- A large index of a library on PostgreSQL no longer waits for itself. With more than 2,000 changed documents, or on a first index, the documents are read while the index is written; the writing session held the index lock, and reading the shelf text asked for the same lock over another connection, so the index, the room and every later index waited without end. The lock is now taken only when all documents are in, so searches are also answered while a large index is read.
- A session on PostgreSQL waits for a lock for two minutes at most and then fails with an error, as writing the index in SQLite does. It waited without end before.
- A save, an import and a filing index only the pages they wrote. Each had indexed the whole library again, reading every wiki page and every shelf original, so in a library of 30,000 pages with its shelf on a network drive an import of 96 pages took over ten minutes, though the pages were in place within a second. A save also no longer waits for a full index that is reading the wiki and the shelf; the full index looks again at what changed meanwhile before it writes, so it never puts back an older text. `benedict index` and the librarian's cycle still read everything.
- A secret value (a token, an API key, a password, a private key) in what a caller passes is no longer kept. A shell puts a variable's value into a command before the courier sees it, so commands with `Authorization: token …` were written as they were into the ledger, the output files and the library, and the courier's search before each run carried them into the other libraries a central search reads. The library now takes them out where it keeps a record, before both the transcript line and the database row, and the courier before the ledger, the output file, its search and the record it hands over. The command and the output the agent sees are unchanged. A commit number or a file hash stays: a value is known by what stands before it, not by its shape. A value that is only letters or begins with `/` is known only in a few places ([docs/courier.md](docs/courier.md)).
- The librarian's scheduled cycle comes on time however often requests or wiki changes start extra cycles in between. Each extra cycle had started the whole `--interval` again, so a library whose wiki changed more often than the interval never had another scheduled cycle, and with it no intake (`LIBRARY_INTAKE_CMD`), golden questions, pick, work list or backup.
- A gate of an older Benedict refuses `--vector`; a central search asks it again without the vector, so no library loses its hits.
- A central search makes the question's vector once, through its room (`embed`), and hands it to every library it reads: through a gate as `search --vector MODEL:HEX`, to the room as `query_vector`. Each library had embedded the same question at the same moment on one shared embedding server; a long question then waited past the two-second limit in most of them and they searched by words only (ten of fifteen such requests at once took longer than two seconds). A library uses a given vector only when its own model made it and its length matches; otherwise it embeds the question itself.
- The courier reads the earlier runs a search printed whatever its exit code: a search that went by words only ends with 1 and still prints them.
- An install that brings the same program leaves the program file as it is. Before, it put an identical copy in its place, and the other libraries' running rooms could no longer start their gates' commands from the file they started from.
- On macOS the room and the librarian read the library's settings.env, as they do on Linux. Before, launchd started them without it, so settings of your own (a gate, a judge, another embedding server) reached only the shell.
- A library whose folders are reached by another path (moved out of a container, a disk mounted elsewhere) keeps its index: only documents whose text changed are written again, instead of the whole library.
- Installing or upgrading one library with the one-line installer replaces the program every library of the account runs, and the other rooms kept running the old one: their gates then answered "gate cannot start the command". The installer now restarts the other running rooms and librarians that run the same program, and names them; an install that leaves the program as it was restarts nothing else.
- The librarian reads shelf originals that are not text (`LIBRARY_SHELF_READ`) in a library on PostgreSQL too, and keeps their text and its reading pace there, reached through psql as the index and vectors are. Before, the step answered `the shelf text uses the SQLite database` and read nothing, so a PDF on the shelf of a PostgreSQL library was found by its name only. `import database` moves the shelf text and the reading pace with the rest.
- The one-line installer asks Codex whether the Benedict plugin is there with `codex plugin list -m benedict`. Without `-m`, Codex also reached the remote marketplaces, and the install could wait for minutes before its summary.
- `work show ID` is kept as the session opening that work: `activity` lists it as `did: "show"` with the work's ID under `sources`. It is not one of the work's notes. Before, opening a work left no trace, so how many works a later session went on from could not be counted.
- `work note`, `read` (with or without `--work`), `search` and what they pile on a work keep the session that did them, and `activity` rows carry `session` (empty when none was named). Before, only `work open` kept it, so a note on another session's work could not be told from the owner's.
- `read --stdin PATH` with nothing on standard input is refused and says how to pipe the file in; before, it succeeded with 0 lines and the hash of nothing, and kept that read on the work.
- `courier --help` names `--show`.
- `benedict gate --listen HOST:0` names the port the system gave it (`gate ready on 127.0.0.1:43123`), so a program that starts a gate on a free port knows where it is.
- Text search output puts the other libraries with nothing near on one line (`## Other library — nothing near: A [a], B [b]`), so the libraries that found something and the next step are not pushed down by a line for each library.
- The lines inside the hits come from a page's body, not its front matter: `title:`/`tags:` lines repeated what the hit line already showed.
- The courier passes its standard input to the command: a remote write piped through it (`courier --why … -- 'ssh host "cat > f"' < local`) ended as an empty file.
- A saved answer whose judgement fails is kept as a failure in the librarian room: the next round judges answers never tried first, tries a failed one again up to three times, and names those it gave up on (`given_up`), so one failing answer no longer holds up the rest.
- `task list` says how many lines each key holds and whether its summary is a cut (`cut`), and the text form ends a cut key with how to read it whole (`task get TASK KEY`); a value without a summary is cut at its first line with `…`. Agents had re-read every key to learn whether the preview was all of it.
- A gate that answers later than the wait says how long it was waited for and which setting changes it (`did not answer within N s (LIBRARY_GATE_TIMEOUT …)`), instead of the system's `Resource temporarily unavailable`.
- An unknown `--library` key lists the keys the registry has with their names, and the text output names each other library's key beside its name (`Harbor library [harbor]`).

## [0.5.0] - 2026-12-15

What a session did and decided waits for the next one, records name the agent that left them, a library keeps its own shelf in order and can live in PostgreSQL, search by meaning comes with the installer, and a library can grow by add-on programs while its gate hands callers to an outside verifier.

### Added

- `room ping --shelf check` tells how many originals the library's shelf holds and whether it holds none (`"empty":true`, with the reason when the shelf cannot be opened). An update swaps the program and keeps the settings, so a shelf that was never attached, or no longer is, used to go unnoticed: the searches before and after an update looked the same. Without the option the ping is unchanged and does not walk the shelf.
- Add-ons: `benedict NAME …` runs a program `benedict-NAME` from beside `benedict` or the PATH, so a library carries work of its own without it living in Benedict (docs/agent-usage.md).
- Commands the operator adds at the gate (`LIBRARY_GATE_COMMANDS`, `NAME=WORD,WORD`): a pass may run those first words of an add-on, also while the gate is limited, and `benedict gate send KEY NAME …` sends one to another library's gate (docs/gate.md §6).
- The gate can prove beings through an outside verifier the operator names (`LIBRARY_GATE_VERIFY_CMD`): a request that proves a being instead of showing a pass, and a being's own steps, go to that command, and the gate runs the request as the being it names. A calling library adds such a proof through a signer it names (`LIBRARY_GATE_SIGN_CMD`). Without them the gate takes passes only (docs/gate.md §6).
- `gate pass close|reopen`: close the pass way, or reopen it for search, read and the commands the gate adds only.
- `task open NAME` opens a meeting room for one work and numbers it `M` and the number of the record that opened it (for example `M1024`). The number is the task from then on — `task add|put|get|list M1024 …` — and its `name` key holds the work, so sessions and agents name a meeting room by its number the way they name a reading room.
- A search shows what other sessions noted on their work before the librarian files anything: judgments (`work note`) and courier runs (`work ran`) whose words, with their work's question, share at least two words with the search — under `worked` in JSON and "Work notes not yet filed" in text, at most five, best match first. Notes that only say a search or a read happened, and notes on the asking session's own work, are left out. The next session goes on from what others concluded, not only from what was filed.
- What the courier runs is kept on the session's work. With `COURIER_LIBRARY` set to the library's entry command (for example `benedict`), each run and each `--write`/`--edit` is handed to `benedict work ran`, which notes on the session's work the reason, the command, the exit code, the head of what was shown and the run file that holds the whole output; `COURIER_WORK` names a work instead. The footer names the work (` · work 42`), or says why it was not kept; the run's output and exit code do not change. A call of the library itself is not handed over, since it keeps its own record.
- `benedict work ran [--work ID] [--session ID] REASON COMMAND EXIT_CODE OUTPUT_FILE SHOWN` keeps one such run: on the named work, else on the session's work, opened under the reason when the session has none. Without a work and a session nothing is kept.
- `benedict librarian --work-round [--interval SECONDS]` runs only the work list: look, close what is no longer found, and hand open items to be fixed. It takes seconds where a full cycle of a large library takes minutes, so several rounds can run between scheduled cycles.
- The librarian hands its work-list items to be fixed. Each scheduled cycle gives open items, oldest first, to `LIBRARY_WORK_COMMAND` (`{"task", "library", "wiki", "item", "how"}` on standard input), or with `LIBRARY_PICK_COURIER=1` leaves a `fix item ID` request for the courier. `LIBRARY_WORK_LIMIT` (default 1) caps each cycle. The fix is not taken on trust: the next look closes the item only when it is no longer found, and an item handed and still open is handed again after three intervals.
- The librarian keeps a work list for its own library. Each scheduled cycle finds pages whose `[[link]]` names no document by its path, file name or title, pages that share one title, and what `LIBRARY_CHECK_COMMAND` reports, and keeps each as an item in the librarian room (`librarian/work-list`): opened when found, kept again when its details change, closed when no longer found. `benedict librarian --work-list` prints the open items. A link inside a table, written `[[name\|label]]`, names `name`.
- `save` finds a reference given as a bare file name: at the wiki's top, then in `queries/`, `entities/` and `concepts/`, and keeps the path it was found at. A name found nowhere is refused.
- `save --file` files the answer as a page at once, for a library whose librarian does not pick what to file.
- A Docker `test` stage: the Rust toolchain with Git, the ACL utilities and procps, which the tests run. `docker build --target test` builds it; the default build and the released image are unchanged. Run it with `--init`: a test that ends a child process checks that it is gone, and without an init process the ended child stays as an unreaped entry.
- A library's save rules: a registry row may hold `save_block` (name → pattern, letter case ignored), and `save` refuses an answer, question or reference that matches, naming what it found.
- `task` and `mail` commands for the meeting room. `task add TASK (PATH | --stdin PATH) [--key KEY] [--summary TEXT]` puts material into a named task once; `task get TASK KEY [--lines A-B]` takes it out from any process, `task put TASK SLOT` keeps a helper's answer from standard input and `task list TASK` lists each key once with its summary. `mail put TOPIC [--from WHO]` keeps a reply under a topic, `mail get TOPIC` shows every reply oldest first and `mail list` counts replies per topic. Both are meeting-room records named `과제 TASK.KEY` and `회신함 TOPIC`, so tasks and replies kept before as records under those names read the same. Text output with `--text` or `LIBRARY_TEXT=1`.
- A session's work: with `LIBRARY_SESSION` (or `--session ID`), the first `search` or `read` of a conversation opens a reading-room work record under the words it asked, and each later search and read of the session is noted on it. A work the session opens with `work open` takes over. The reply names the work under `work` and the text output shows its line; `read --work ID` keeps one read on a named work.
- `read --lines A-B`, `--q WORDS` and `--toc` show the lines asked for with their numbers, the lines that hold a word, or the contents by heading.
- `read --stdin ABSOLUTE_PATH` reads a file outside the library from standard input, records it masked under that path and prints it as it was given.
- `LIBRARY_TEXT=1` makes text the output of `search` and `read`; `--json` asks for JSON again. The Docker entry point passes `LIBRARY_SESSION` and `LIBRARY_TEXT` to the room container, as it does `LIBRARY_AGENT`.
- Setup and `bin/install-project` ask where a new library sits: a new central library (`--central new`, recommended), or under a central library the user already runs (`--central HOST:PORT`, the address of its gate). The installer does not look around the machine for other libraries, which may belong to someone else; it asks once, and a terminal answers with Enter for a new central library. The answer is kept as `LIBRARY_CENTRAL_GATE` and shown in the summary. The example stays a central library of its own.
- Through the courier: with `LIBRARY_PICK_COURIER=1` the librarian's pick leaves a request in its room for each saved answer to judge and each quiet workplace, and reads the answer a host `courier handoff` delivers on a later cycle.
- The librarian picks the filing: each scheduled cycle sends saved answers not yet filed to `LIBRARY_JUDGE_COMMAND` and files those it chooses, and hands a reading-room workplace that has gone quiet to `LIBRARY_AGENT_COMMAND`, which picks who writes its finished answer. Every choice is kept in the librarian room, so an answer is judged once and a workplace is handed over once for each stretch of notes.
- `var put|get|list|eval`: a named value kept as a room record, and a short Rhai script that computes over the room variables and returns only the result; the script and its result are kept as room records too.
- `benedict evaluate` also counts a question as `found` when its answer is among the first k catalog rows, beside `hit` (the first k hits). An agent reads the catalog rows first and chooses a skill there; in a large library all 12 of the 64 golden questions it missed were skill commands whose skill was the first or second catalog row.
- `install.sh` and `install.ps1` set up search by meaning: the embedding server of the Docker installation and its model in 8 bits, checked against pinned SHA-256 hashes, on this computer only, when two thirds of the memory hold it. `--semantic off` (`-Semantic off`) leaves it out. The room starts the server and it ends with the room (`LIBRARY_EMBED_SERVER`, a file with the program and its arguments, one a line).
- A room with `LIBRARY_CARE=1`, which the installers set, keeps its library itself: it runs the librarian's cycle, so a document that is written, changed or deleted in the project is found within half a minute without a command. It embeds a long document by its passages only, so on a laptop a project of 71 documents was covered in 225 seconds instead of 538.
- `install.ps1` takes your project's documents too: run inside a git project it asks, and `-Folder` names a folder.
- `install.sh --embed-url URL --embed-model NAME` and `install.ps1 -EmbedUrl URL -EmbedModel NAME` use an embedding server of your own (a GPU, your model) instead of downloading one.
- The gate also answers `benedict families`: an agent's container lists the shelf families of the library it reaches through the gate (names only, as a search shows them), so its file explorer can fold each family into one line. A `families` request takes no query and only `--library`.
- The librarian groups the shelf originals that are versions or formats of one document — a draft and its final, the HWP and the PDF printed from it — and a search shows the family once, at its newest original a person edits, with the other versions it saw. Names in one folder join once the version words are taken out (final, draft, v2, a date, 최종, 초안, 수정본 …); `LIBRARY_FAMILY_ID` names a document number that joins names which differ otherwise; the same read text joins originals in any folder. `benedict families` lists the families for a file explorer. On a shelf of 1,080 originals 192 families folded 213 lines in 0.1 s; every original stays on the shelf.
- `benedict find "word|word" --in "question"` looks inside every document that questions bring, up to a hundred each, and shows the lines with their place. An agent narrows down with its next words instead of reading page by page (the second step of DR-DCI, arXiv 2606.14885).
- A conversation begins with the library: the hook adds it whole when it fits in 10,000 characters, else the list of its documents, the same to the letter until a document changes, so the provider's prompt cache keeps it (CAG, arXiv 2412.15605). `benedict bundle` prints it for other programs.
- The hook shows the sentences nearest the request with their line numbers, chosen across the twenty highest pages, and a long line where it holds the request's words. A project folder is also searched by the parts of its long documents (registry field `shelf_passages`), and a part found by meaning shows its sentences.
- Your project is the library from the first search on: `install.sh` run inside a git project asks, then takes that project's documents as the shelf, without what git ignores, and `--folder DIR` (`benedict init --folder DIR`) names another folder. The folder is only read. `--start example` keeps the example for those without documents, `--start empty` the empty library.
- `benedict work condition ID CONDITION` lists what a task leaves open, each condition with the words that carry it: words of the task, of a page this work read, or of a saved answer. Words that are not there are refused. A condition without them becomes a question (`--ask`, which shows answers already given) or is left out (`--drop`). `work show` counts the open ones.
- `benedict hook` gives an agent's program what the library already holds for a request: saved answers, the same question first, and the first three pages. After a compaction it says where earlier decisions are. It never stops a request. The repository is a plugin for Claude Code and Codex that runs it at every request. `install.sh` adds it to the ones it finds with their own plugin commands; `--no-hooks` leaves them alone and `--uninstall` takes it out. Codex runs it after you trust it in `/hooks` ([docs/hooks.md](docs/hooks.md)).
- Records keep which agent left them: set `LIBRARY_AGENT` to the agent's name before `search`, `read`, `save` and the other commands. A caller at the gate is recorded under the name of its pass, so it cannot take another's name. The entry point `bin/install-project` writes passes `LIBRARY_AGENT` into the container. Earlier records keep an empty name.
- `benedict activity [--library KEY] [--after ID] [--limit N]` lists who searched, read and saved, when and which sources, without the words of questions and answers. A reader continues with `--after` the `last` it was given.
- Semantic search on PostgreSQL: the vectors, their model and the embedding pace are kept there as in SQLite, so a PostgreSQL installation searches by words and meaning and `import vectors` works on it.
- `bin/install-project --database postgres --database-secret-file FILE PROJECT` moves an installed library from SQLite to PostgreSQL. `benedict import database SQLITE_FILE` does the copying: records with their numbers, index and vectors in one transaction; nothing is indexed or embedded again.

### Changed

- The one-line installers start the room now and at every login without a question; `--no-autostart` (`-NoAutostart`, `BENEDICT_AUTOSTART=0`) leaves it to you, and an account without its own systemd is told to start it. After an upgrade the room runs the new program.
- Each installer fetches the release it belongs to (`release=` in `install.sh`, `$Release` in `install.ps1`), not the latest one, and names a release it cannot download. A program older than its installer stops the install before anything is replaced and names the installer it needs; before, the installer of main fetched 0.4.0 and `--folder` ended in "invalid library arguments".
- Korean output names a session's work by its reading room and number (`열람실 {id}`) — the search footer, the read line and the "not yet filed" heading — and the Korean architecture diagram no longer uses a separate word for it. English output is unchanged.
- A `work`, `var`, `record`, `recall` or `room` command that names no `--library` means the registry's one central library, as `search` and `read` do. It meant `main` whatever the registry: an installation whose central library has another key reads its earlier records of `main` with `--library main`.
- In a terminal the installers show a progress bar while they download the embedding server and its model (330 MB): on a laptop it took 5½ minutes with nothing on the screen before. Windows uses `curl.exe` for it; without a console or `curl.exe` the download stays quiet as before.
- A room on one's own computer embeds for a minute (`LIBRARY_EMBED_SECONDS`) and, while documents still wait, rests ten minutes (`LIBRARY_EMBED_REST`) before the next. A copy of a real library of 449 documents took 35 minutes of half a laptop's cores to embed everything; after its first minute 12 of 16 questions found the answer in the top three, as after all of it.
- A PDF is read from its text layer first, and with OCR only when most of the requested pages have no text. The first 20 pages of a 149-page report took 36 s with OCR on every picture-like page and take 5 s; a scanned PDF is still read with OCR.
- PostgreSQL keeps one row of words for each document, not a row for each word. With 43,000 documents, 6.6 million words and 93,000 vectors the room starts in 8 seconds instead of 48, moving a library from SQLite takes 72 seconds instead of 617, and the database takes 0.6 GB instead of 2.8 GB. An earlier index is taken over in place; an earlier release started again on the same database needs its wiki indexed anew.
- The installer no longer decides where the records go by a default when PostgreSQL already runs on the computer. It names what it found (a container or port 5432) and asks, or stops without a terminal; `--database sqlite` or `--database postgres --database-secret-file FILE` answers. `install.md` tells agents to look for it first.

### Fixed

- A search lists an earlier answer still kept only as a record with its number, the first line of its answer and its source, so an agent reuses it without recalling it; an answer the librarian filed is its page among the hits and is no longer listed a second time.
- A search no longer reads a shelf original that is not text. The text the librarian keeps for it is what the index holds, so a search now shows that text without opening the original; before, every PDF, office document or archive among the hits was read whole and hashed only to find it was not text. On a network shelf a hit of an 824 MB archive made a search take 11 s; the results are the same.
- A library container stops when it is told to. benedict runs as process 1 and ignored SIGTERM, so `docker stop` and every image update waited out the stop timeout and killed it; the services built from the library image now run under an init (`init: true`). Measured on a busy host: 23.7 s to stop before, 7.5 s after.
- A wiki page shared with the host user gets its ACL written straight into `system.posix_acl_access` on Linux, so neither the library nor its tests need `setfacl`/`getfacl` (package acl) on the host; the ACL test failed on every machine without that package.
- Embedding: a page that quotes a model control token such as `<|image|>` or `<start_of_turn>` no longer makes the embedding server reject the whole batch. The text is sent with a space after the opening bracket, so the words stay and the token breaks.
- `task add` and `task put` keep material whole. A file over 20,000 characters was cut inside its JSON wrapper, so `task get` returned broken JSON and `task list` lost its summary.
- The librarian's shelf grouping keeps a snapshot under `지난버전/<when>_<what>/` with the document in the folder above it, and a search folds a bibliographic record into the family of the original its `shelf:` names.
- The librarian's shelf grouping joins versions whose names differ only by an amount of money ("(3차 수정본 224백만 원)") or a chapter part ("_Ⅲ장", "_표지~Ⅱ장") in the same folder.
- The librarian's shelf grouping keeps working after its first round: every later round failed with `File exists` and left the families of the first round in place, so new versions of a document were not grouped.
- A filed answer that names a source by a file name several documents share (a law kept in two folders, say) raises the copy the question's words score highest, instead of none. In a large library 1,607 of 31,440 sources in filed answers were such names; on a 120-question answer set the answering document came into the top three or the catalog for 110 questions instead of 106, and none dropped out.
- `benedict evaluate` counts a passage of the answer document (`notes/log.md#L10-20`) as finding it. In a project with passages it counted only the whole document, so a copy of a real library of 449 documents scored 2 of 16 in the top three instead of 12 once its passages were embedded.
- `install.sh` no longer overwrites a `benedict` or `courier` it did not put in the folder (another tool's, a wrapper of your own): the first install keeps it beside as `NAME.before-benedict`, and removing the last library puts it back. Before, the install replaced it and `--uninstall` deleted it.
- `benedict search refund window` takes the words given apart as one question, as the README writes it. Before, two words without quotes stopped with `wrong number of arguments for search`.
- A record may cite an original of a library this one reads: `--refs KEY:PATH` (`harbor:entities/ferry.md`) is read there, through its gate when it runs in another container, before the record is kept. A library it does not read is refused with the reason. Before, every `.md` reference was looked up in this library only, so an original found in another library could not be cited.
- A librarian whose embedding server could not be reached no longer stops on starting. A connection that does not open is no longer counted as a request cut for being slow, and a cut adds its time to the next wait instead of multiplying it: eleven cuts of a server behind a firewall had grown the recorded wait past what a wait can hold, and the librarian ended each time it started (3,101 restarts in two days). Cut after cut the wait now grows by the cut's time; a record of any size is waited on without stopping the librarian, whose cycle goes on by words and says why in its vectors step.
- `benedict room ping --embedding check` says whether the embedding server can be reached from where the room runs (`embedding.reachable`, and the error when not), and `bin/install-project` asks it after starting the room: a library whose network cannot reach the server is told so in the summary instead of searching by words unnoticed.
- The librarian of a PostgreSQL installation receives the database secret. Before, it wrote the index to a SQLite file the room did not read.
- `record`, `recall` and `activity` end quietly when the reader of their output stops early.

## [0.4.0] - 2026-12-03

Benedict runs without Docker and without Python: one-line installers for Windows, Linux and macOS, a native Windows
build, and a Rust-only distribution.

### Added

- `benedict` and `courier` build for Windows (x86_64-pc-windows-gnu), and releases attach a Windows zip, so a
  Windows PC runs the library without WSL or Docker (#118). The room service there listens on a loopback port and
  writes the address with a token to the `LIBRARY_ROOM_SOCKET` file in the library folder; client and room prove to
  each other that they know the token before a request, and the token never crosses the connection. Shelf reads refuse symbolic links and junctions in every path part. A step that needs `sh`,
  `python3` or `bash` names the program and says the feature is off when the program is not on PATH.
- One-line installers without Docker: `install.ps1` (Windows, no administrator rights) and `install.sh` (Linux and
  macOS) download the release archive, check it against the release's SHA256SUMS, put `benedict` and `courier` on
  the user's PATH, set `LIBRARY_CONFIG`, `LIBRARY_DB` and `LIBRARY_ROOM_SOCKET` (on Linux and macOS through
  `~/.profile`, and `~/.zprofile` for zsh, the macOS default), and create an empty or example library. Starting
  the room service at sign-in is a choice (`-Autostart`, `--autostart`, `BENEDICT_AUTOSTART=1`); `-Uninstall` and
  `--uninstall` remove what the installer added and keep the library.
- More than one library on one PC without Docker: run the installer again with `--name NAME` (`-Name NAME`). Each
  library has its own folder, registry, database, room and sign-in entry (`benedict-room-NAME`,
  `library.benedict.room.NAME`, `BenedictRoom-NAME`), and its settings go to `~/.config/benedict/NAME.env`
  (`PREFIX\NAME.env.ps1`). The account's libraries are listed in `~/.config/benedict/libraries`
  (`%LOCALAPPDATA%\benedict\libraries`); `--uninstall` removes one library's settings and the programs only with the
  last one. `benedict add` says that it adds a collection inside the same library (same database, room and boundary).
- A library several people or agents use (`--shared`, `-Shared`, `LIBRARY_SHARED=1`) runs its room and gate inside
  the operating system's sandbox without administrator rights: bubblewrap on Linux, `sandbox-exec` on macOS, a
  low-integrity token in a job object on Windows. Inside, only the library's own folder (and its room socket) can be
  written and the account's other libraries are hidden. `benedict sandbox [--write DIR]... -- PROGRAM` runs a guest's
  agent the same way. When the sandbox cannot be set up, the installer and the room stop and say why.
- Gate passes: a gate answers only a request that shows a pass (`"token"`) the owner issued with
  `benedict gate pass add NAME`; `gate pass list` and `gate pass remove NAME` show and take back passes. The library
  keeps only each pass's SHA-256. A gate registry row carries its pass in `"token"`.

### Fixed

- A library in a deep folder starts its room: a Unix socket path longer than about a hundred bytes is reached through
  a short name in the user's runtime folder (`$XDG_RUNTIME_DIR/benedict` or `/tmp/benedict-UID`, owner only), so the
  installers no longer refuse a long library folder.
- After a one-line install `save` works: the installers set `LIBRARY_DB` (before, `save` said to configure a
  database), and a zsh login (the macOS default) finds `benedict`. `bin/install-project --help` prints its usage.
- The `bin/install-project` summary gives the indexing time ("Indexed N documents in Ns") and the whole installation
  time ("Installed in Ns") separately; before, the indexing line showed the whole installation time. The Docker setup
  guide says how to remove an installation, step by step.
- On Windows, paths that Benedict resolves (registry, wiki, import sources) no longer carry the `\\?\` prefix.
- A UTF-8 byte order mark at the start of a page or shelf text (Windows PowerShell 5.1 and Notepad write one) is not
  part of the text: the first heading is the title again, and search and `read` do not show the mark. `read` still
  reports the SHA-256 of the file as stored.

### Changed

- A gate refuses every request until its owner issues a pass. After upgrading, issue one per caller
  (`benedict gate pass add NAME`, in Docker `docker exec PROJECT-room-1 benedict gate pass add NAME`) and put it in
  the caller's gate row as `"token"`.
- On Windows, `backup snapshot` and `backup restore` say they are not available yet (they need GNU tar and
  coreutils timeout) instead of failing midway.
- On Windows a deployment's command line (`LIBRARY_WEB_CMD`, `LIBRARY_SIDE_CMD`, `LIBRARY_WEB_SEARCH_CMD`) runs
  without `sh`: Benedict splits it into words itself and starts the program directly, found on PATH before System32.
  A line that starts `cmd` or `powershell` without `-File` is refused, because they would read the search words as
  commands. Unix still runs it through `sh`.

### Removed

- `benedict` no longer starts the Python compatibility adapter. A `librarian` option that only the Python room host
  understood, or a registry row with fields outside the native set (`wiki_root`, `shelf_root`, `central`, `name`,
  `status`, `reads`, `dirs`, `cards`, `gate`, `sections`, `terms`, `tools`, `maxd`), now ends with an error that
  names the option or the fields instead of running `bin/*.py`.
- `benedict` saves and filings no longer run `bin/room_sync.py` when `LIBRARY_ROOM_HOME` is set; they re-index the
  library only.
- The Python files are gone: `bin/*.py` (library, librarian, room, room_sync, mail, task, read, embed_sync, evaluate,
  gate, import_source, publish_skills, registry_export, report, save_query, wiki_backup, common), `library_local.py`,
  `skill_publish.py`, `rooms/` and `runtime/` (the Python room host, its hybrid search and embedding client). Their
  work is done by `benedict` commands: `init`, `add`, `index`, `search`, `read`, `save`, `file`, `work`, `room`,
  `librarian`, `evaluate`, `import`, `web-source`, `backup`. What only the Python room host had (code execution in
  rooms, named room variables and their `clean`/`copies`/`mail_reap`/`restart` choices, rank learning from
  `.wiki-pending`, the PostgreSQL vector table, `gate.py`, `registry_export.py`, `report.py`) is not carried over.
- A receipt (`web-source`, an installation decision) is filed by `benedict` itself also when `LIBRARY_EMBED_URL` or a
  `.wiki-pending` folder is set; it no longer goes through `bin/library.py save`. Its vectors come from the next
  librarian cycle.
- The Docker image is based on `debian:trixie-slim` instead of `python:3.11-slim` and has no Python; the `vector`
  target is the same image and stays for installations that name it. The `native/` tokenizer (loaded by the Python
  rooms), the Python compatibility test suite (`verification/compat`), `docs/python-compat.md` and the SQL files
  used only by the Python tools (`registry.sql`, `journal.sql`, `embeddings.sql`) are removed.
- `verify-library-handoff` takes the `benedict` program instead of a checkout: `verify-library-handoff BENEDICT
  REGISTRY`.

## [0.3.6] - 2026-12-03

### Added

- A search hit carries `distance`, one minus the cosine of its nearest part to the question, when its library has
  vectors; the text output shows it beside the hit.
- An optional `maxd` on the central registry row limits the near hits of the libraries it reads to that vector
  distance. A library with nothing within it says so (`nothing near (within distance …)`); a hit whose library
  measured no distance stays.

## [0.3.5] - 2026-12-03

### Changed

- Agents in other containers use the `benedict` program as the gate's client, with a registry that names only the
  gate (`docs/gate.md`). The separate Python `bin/library-client` is removed; `search --text` gives readable lines
  without a JSON tool in the container.

### Fixed

- A reader that closes standard output early (`| head`, a missing command in a pipe) no longer makes `benedict`
  stop with a panic message; the rest of the output is dropped and the command ends quietly.

## [0.3.4] - 2026-12-02

### Changed

- Earlier entries describe only what this repository contains.

## [0.3.3] - 2026-12-02

### Fixed

- A document's title in the index is its first level-one heading outside code blocks, otherwise its front matter
  title. A page without a heading took the first `# ` line anywhere as its title, so a comment in a shell example
  became the title, and the catalog ranked such pages by words that do not describe them. The next index writes again
  every page whose title now reads differently, without embedding it again.

## [0.3.2] - 2026-12-02

### Changed

- Search's lines inside the hits also show, for each of the first three hits, up to six lines of its part nearest the
  question in meaning (the same 1,000-character parts the librarian embeds). Lines chosen by shared words missed an
  answer worded unlike the question. On a 16-question answer set over a 238-document library, answers that held every
  key phrase went from 6 to 8 in one run of each; a document with only an imported whole-document vector shows no
  such lines.

## [0.3.1] - 2026-12-02

Includes every change of the public 0.3.0 release below.

### Added

- A release workflow: pushing a `vX.Y.Z` tag that matches the crate versions publishes the library image
  (`ghcr.io/benedict-library/benedict:X.Y.Z` and `:X.Y.Z-vector`, amd64 and arm64) and attaches the `benedict` and
  `courier` programs for Linux (x86_64, arm64) and macOS (arm64, x86_64) with a `SHA256SUMS` file. Windows programs
  follow once the room service runs without Unix sockets.
- `bin/install-project` in a checkout at a release tag with no local changes uses that release's image instead of
  compiling (`BENEDICT_RELEASE_IMAGE` names another registry). The summary and the `done` event say where the image
  came from; when the release image cannot be fetched the installer builds and says so.


## [0.3.0] - 2026-12-01

### Added

- Search can index passages from long shelf documents and show matching lines with source locations.
- Search surfaces corrections, source documents, and document version families.
- Work records can surface related prior attempts and tools configured for the library.
- The librarian can suggest links between related wiki pages without editing them.
- Web search steps report elapsed time, and search can suggest web sources when local evidence is thin.
- The librarian can extract and index text from documents and images on the shelf, with local OCR in the Docker image.
- Libraries can use multiple shelves, import existing embeddings, and search or read other libraries through their configured gates.
- The CLI can mask personal data and keep room transcripts. Library installations can set transcript retention and request an immediate index refresh.

### Changed

- Shelf indexing handles decomposed filenames and reports unreadable entries.
- A new work record can initialize its evidence database on first use.
- Backups leave nested Git repositories to their own history, and upgrades preserve supported local additions.

## [0.2.38] - 2026-12-01

### Added

- The librarian's scheduled cycle can list link candidates (`steps.links`): for each of the most recently changed wiki
  pages, the pages a search for its title finds that it does not name yet. `LIBRARY_LINK_CANDIDATES` is how many
  pages a cycle looks at (none by default). The librarian edits nothing.

## [0.2.37] - 2026-12-01

### Added

- The web step and the side step say how long they took (`seconds`), and the text output of `search --web` shows it.

## [0.2.36] - 2026-12-01

### Added

- A search also shows the lines inside its hits that are nearest the question in words (`lines`: path, line, text;
  five at most), so the place inside a long document is found without reading it whole. A Korean word is matched
  by its two-syllable pieces, because it carries endings.

## [0.2.35] - 2026-11-30

### Added

- A long shelf original can also be indexed passage by passage, so a question finds the place inside it:
  `LIBRARY_SHELF_PASSAGES` is a pattern of the shelf paths to split (none by default). A passage is the document
  `shelf:<path>#L<first>-<last>`; its hit names the original and the lines, `read` returns those lines, and a
  search shows at most two passages of one original.

## [0.2.34] - 2026-11-30

### Changed

- The answer named by a corrected answer's `corrected_by:` now scores at least what the corrected answer scored, so
  the correction shows where the wrong answer was. Its hit line names the answer it corrects (`corrects:` in its
  front matter). A corrected answer raises its sources from its lowered score (#72).

## [0.2.33] - 2026-11-30

### Added

- A filed answer can say what it is: `status:` in its front matter (a decision, a proposal, an experiment's result)
  shows on its search hit line and as `status` in the JSON hit (#76).
- A filed answer that a later answer corrected names that answer with `corrected_by:` in its front matter. Its hit line
  says so, and it keeps half of its score: it ranks below the answer that corrects it and stays findable (#72).

## [0.2.32] - 2026-11-30

### Added

- `benedict search` says when the inside evidence looks thin (no hits, or fewer than half of the question's words in the
  top three hits) and gives the `web-source` step on the last line as a hint; nothing leaves the library by itself (#46).

## [0.2.31] - 2026-11-30

### Fixed

- `work open` on a library whose evidence database does not exist yet creates it instead of failing with
  "open evidence database" (#102).

### Added

- `benedict search` lists under `tools` what the library already has for the question's work, from a JSON file the
  registry row names (`tools`: entries with `name`, `does`, `where` and `words`), matched by the tool's name or
  words in the question (#48).
- `benedict work list` shows the latest ten reading-room work records with their questions, so a session finds work
  it does not know the ID of (#84).
- `work open` returns `earlier_work`: earlier attempts at the same task (the same question, then questions
  sharing two words; newest first, at most three) with the judgments, sources and observations noted on each,
  so a restarted task starts from the previous corrections rather than a bare title in `recent_work` (#55).

## [0.2.30] - 2026-11-30

### Fixed

- Korean shelf filenames stored decomposed (as macOS and some network stores keep them) are indexed in
  composed form, and `read shelf:<path>` finds them by the composed name (#18). An original or folder the
  index cannot open is skipped and counted instead of stopping the whole index; when a skipped name contains
  `?`, the message says to mount the network share with `iocharset=utf8`.
### Added

- `benedict search` shows today's pages (`sections.today`) and the terms in the question (`terms`) from the registry
  alone, without a side command; section choices it does not show are named under `unused` (#66).
- With records on, a search lists the meeting room's tasks that share the question's words under `tasks`;
  `"sections": {"tasks": false}` turns it off (#65).
- A session (`--session ID` or `LIBRARY_SESSION`) is not shown the same side line twice; `seen` counts the lines left
  out and `--all` shows them (#67).
- The side command reads the question's vector the search made on its standard input, so it need not embed the
  question again (#64).
### Changed

- A filed answer (`queries/`) among the hits brings the documents its sources heading names: each scores at least
  0.7 of the answer's score, so the original an answer was made from ranks near it even when it holds none of the
  question's words. A source named by file name alone is found when only one document has that name. Simulated on
  a 33-question answer set: answers in the top three 30 to 32.
- A filed answer's hit says `"filed": true`, and a document raised by an answer says `cited_by`; the text output
  marks both, so an agent tells what an agent wrote down from an original.

## [0.2.29] - 2026-11-30

### Fixed

- The installer's summary reads the restart policy of the running room. A profile without its own policy was
  reported as "start it yourself" while the room restarts by itself (#90).

## [0.2.28] - 2026-11-30

### Fixed

- `room ping` answers ready only once every library's first index is loaded, so a passing health check means
  searches are answered (#63). The room's health check waits up to 15 minutes for that (`start_period`), and the
  librarian, which waits for a healthy room, no longer reads the wiki while the room loads its index.
- The vector step leaves a document the embedding server does not answer in time and goes on with the next; two
  such documents in a row end the step as before. The step names what it left and why
  (`left`: `cut`, `unreadable`, `not_tried` and the first ten paths) (#70).
- A shelf original with the same text as a wiki page is indexed once, as the wiki page (#71).
- A folder or page removed while the wiki is indexed is left out instead of failing the index, and other read
  errors there name the path. An error without a path stopped the first approval of a folder import.

## [0.2.27] - 2026-11-30

### Fixed

- The search room loads one index at a time. A load in progress was given up and started again each time the
  librarian wrote a new version, so on a slow disk the room answered "still loading" for as long as the librarian
  kept writing (more than fourteen minutes after one restart), and each load left behind went on reading. A running
  load now finishes and answers; the newer version loads after it.

## [0.2.26] - 2026-11-30

### Added

- The librarian looks at the wiki folders while it waits (`LIBRARY_WATCH_SECONDS`, default 30, 0 off). A page
  added, removed or renamed by another tool starts a cycle within that time instead of after the schedule.
- `librarian --request` asks the room's librarian for a cycle now, for tools that write pages and want them found
  at once.
- A cycle that a request or a wiki change starts brings the index and vectors up to date and stops there; its row
  names the `trigger`. The golden questions, the JSON index check, transcripts and backup wait for the schedule.

## [0.2.25] - 2026-11-30

### Added

- The librarian reads shelf originals that are not text (PDF, HWP, office documents, slides, archives) with the readers and indexes their text as `shelf:<path>` documents: `LIBRARY_SHELF_READ` names the extensions, `LIBRARY_SHELF_READ_SECONDS` the time per cycle, `LIBRARY_SHELF_READ_PAGES` the pages per original, `LIBRARY_SHELF_PRIVATE` the paths found by name only.

### Fixed

- The librarian's vector step waits long enough for a whole batch of another library that shares the embedding server. A small request queued behind such a batch was cut twice and the step failed for the cycle.
- A shelf original whose reader never answers no longer stops the librarian. One file inside an archive held a
  cycle for more than half an hour. Each reading now waits as long as the library's own reading records predict
  (median seconds per page times twice the slowest ratio, wider while there are few records, the same rule as the
  embedding step); a reading past that is stopped as READ_TIMEOUT, recorded at its wait as a lower bound so the next
  wait is longer, read once more with that longer wait (as the embedding step does), and only then
  left as failed while the next original goes on.

## [0.2.24] - 2026-11-30

### Added

- `import wiki --to DIR FOLDER` imports a folder of Markdown pages at their paths under DIR with one approval
  and one index rebuild.

## [0.2.23] - 2026-11-30

### Added

- `import wiki --to WIKI_PAGE.md` places an imported page at its own path inside the wiki instead of `imports/`, and
  `--replace` replaces a differing page only when it is the exact version shown in the approved preview. The replaced
  version is kept under the library state folder.

## [0.2.22] - 2026-11-30

### Fixed

- `backup snapshot` leaves a folder that is its own Git repository to that repository instead of refusing its
  Markdown as an ignored document.

## [0.2.21] - 2026-11-30

### Fixed

- `backup snapshot` works on a wiki mounted from the host and owned by another account than the container's: git refused it
  as a dubious repository.

## [0.2.20] - 2026-11-30

### Added

- `search --text` and `read --text` print the result as lines a person or an agent reads: the hits, catalog rows, side
  sections and each library read through a gate under its own heading. `LIBRARY_LANG=ko` gives Korean headings.

## [0.2.19] - 2026-11-30

### Changed

- A central search asks the libraries behind gates while it searches itself, not after. With six such libraries on a
  four-core host the whole search took 4.1 to 8.5 seconds after its own hits and 1.4 to 2.7 seconds alongside them.

## [0.2.18] - 2026-11-30

### Changed

- A central search asks the libraries it reads through gates at the same time, so it waits for the slowest one instead
  of all of them in turn. Two gates that each answered after 1.5 seconds took 3.2 seconds in turn and 1.7 together.

## [0.2.17] - 2026-11-30

### Added

- A central library reads a library that runs in another container through that library's gate: a registry row
  with `"gate": "HOST:PORT"` and no `wiki_root`, listed in `reads`, adds its top hits under `near`, and `search` and
  `read` with `--library` go to the gate (docs/gate.md, step 4).
### Changed

- The web step is Rust: `benedict web KEY QUESTION` (or `--library KEY QUESTION`) replaces `bin/web.py`, so
  `LIBRARY_WEB_CMD="benedict web"` is the whole setting. It does what `bin/web.py` did — refuses a private-looking
  question before anything leaves, asks `LIBRARY_WEB_SEARCH_CMD`, reuses today's answer to the same question, keeps up to
  eight distinct originals with the public-only fetch, writes one line per search to the day's record and files the
  answer — with the same exit codes. Originals go to the library's `<wiki_root>/.web-shelf`, the shelf `web-source`
  already uses, and the answer to its filing page.

### Removed

- `bin/web.py`. Its `web_shelf`, `web_save_cmd` and `web_block` options were read from a database registry through
  `psql`; a native registry row has no such fields, so nothing in a native install used them.

## [0.2.16] - 2026-11-29

### Changed

- `benedict web-source` fetches the original in Rust (`core/src/web_fetch.rs`) instead of running `bin/web.py
  --agent-fetch`. The rules are the same: the question and the URL are checked against the built-in outbound rules
  and the library's `save_block` and `web_block`; only public addresses are opened, and the connection is pinned to
  the addresses that were checked, so a second name lookup cannot point it inside; redirects are followed one at a
  time and each target is checked again; an HTML page gets a text-only reading copy in its declared charset.
  The same public page fetched by both gave the same SHA-256.

## [0.2.15] - 2026-11-29

### Changed

- The catalog rows of a library with `cards` are ranked like its hits when it has vectors: the word order of the
  card pages is fused with their order by meaning. Of 33 spoken questions about a skill, in a library of 881 card pages, that
  skill was among the three rows for 20 by words alone and for 26 fused.

## [0.2.14] - 2026-11-29

### Fixed

- The `cards` list of a library row. The documentation offered it, but the registry check refused a row that had
  it. It is accepted now and limits the catalog rows of a search to the pages under its path prefixes, so a library
  can show its catalog records (such as skills) beside the hits instead of any three documents.

## [0.2.13] - 2026-11-28

### Added

- A side step for search. With `LIBRARY_SIDE_CMD` set, every `benedict search` runs that command line beside the
  search, with the library key and the search terms as its last two arguments, and puts its exit code and output
  under `side`. A deployment uses it to show its own material beside the hits: today's pages, meeting-room
  variables, decision records, glossary terms. It starts before the search and is stopped after
  `LIBRARY_SIDE_TIMEOUT` seconds (default 2), so a slow or failing one never holds or fails the hits.

## [0.2.12] - 2026-11-28

### Removed

- The second embedding request of 0.2.11. When the server stalled it stalled every request, so the second one
  waited as well: of 198 searches 5 fell back to words alone with it, as many as without it. A query whose
  embedding does not arrive within two seconds falls back to words alone, as before 0.2.11.

## [0.2.11] - 2026-11-28

### Fixed

- A search query whose embedding request stalls is answered by a second request sent beside it after half a
  second, and the first answer is used. Before, such a query waited two seconds and then fell back to words
  alone. Over 400 queries in a row against one server, 5 requests took 3.4 to 3.7 s while a request sent right
  after each answered in 40 ms.

## [0.2.10] - 2026-11-27

### Fixed

- A search no longer fails when a shelf original among its hits changed after the index was built. The hit stays
  with `changed` and its text now, the result lists such hits under `stale`, and the search asks the librarian
  for a cycle, which runs at once instead of at the next interval and does not use up a planned cycle. Before, one
  changed original ended every search that reached it until the next daily cycle.

## [0.2.9] - 2026-11-27

### Added

- A search hit that is a filed answer carries `sources`: the documents the answer named with `save --refs`. The
  ranking stays as it is, and an agent sees the documents behind the answer without a second search. On a
  33-question answer set the answer was among the top three hits for 30 questions, and among the top three hits
  and their sources for 32.

## [0.2.8] - 2026-11-27

### Changed

- Hybrid search fuses the word and vector rankings with k = 3 instead of 60. With 60 a document that one ranking
  put first fell below documents both rankings put in the middle. On a 33-question answer set over 19,570
  documents the answers in the top three rose from 28 to 30 and the mean reciprocal rank from 0.833 to 0.889.

## [0.2.7] - 2026-11-26

### Changed

- `search --top N` and `evaluate --k N` take any number from 1: the earlier upper limit of 100 had no measured
  reason, and an agent that pulls candidate documents to work through them needs more. A shelf name has no length
  limit of its own either.
### Fixed

- `read shelf:… --pages` answered only "kordoc could not read this original" and dropped kordoc's reason. The
  reason now follows that sentence (or how the reader ended, when it was stopped), for example `ZIP_BOMB` when a slide deck's parts unzip to more than kordoc's
  limit.
- Large slide decks (PPTX whose pictures unzip to more than 100 MB) could not be read at all. Their slide text is now
  read without the pictures, and the pictures are read separately.
- OCR never ran in the image: the readers were installed without sharp, which kordoc needs for pictures, and without
  the OCR models. Both are in the image now and OCR runs without a network.

### Added

- The text in the pictures of a slide deck: `read --pages` on a PPTX also reads, with OCR, each picture on the
  requested slides (30 KB and up, at most 24 a call; `BENEDICT_PICTURE_MIN_BYTES`, `BENEDICT_PICTURE_MAX`) and adds it
  under "Pictures on slide N (OCR)". Pictures are shrunk to 2000 pixels a side first (BENEDICT_PICTURE_MAX_SIDE), so a
  full-size photo fits a small library container. The readers run through `readers/read.mjs` (`BENEDICT_READER`).

## [0.2.6] - 2026-11-26

### Fixed

- An upgrade stopped at indexing with "entities/skill_benedict-library.md was edited after installation" on a library
  whose page nobody had edited: the page the release before 0.2.5 wrote was missing from the list of earlier pages, so
  it was taken for an edited one. It is in the list now, and a test fails when the bundled page changes without its old
  hash moving to that list.
- `verification/handoff` now names the same version as the other crates (0.2.5 left it at 0.2.4).

## [0.2.5] - 2026-11-26

### Added

- A search shows the versions of one document once. A page that is one version of several (a final, a later final, a
  copy with a date) names its family in its front matter: `family_latest` is the path of the latest version and
  `family_size` how many versions there are; whoever groups the versions writes these. The hit is the latest version,
  with `versions` and the `other_versions` the search saw; every version can still be read. Pages without these keys
  are found as before.

## [0.2.4] - 2026-11-26

### Added

- A library can read more than one shelf, and a shelf can be added to or removed from an installed project without a new
  project folder: `bin/install-project --shelf-add NAME=DIR`, `--shelf-add-volume NAME=VOLUME[:SUBPATH]` and
  `--shelf-remove NAME`, each as often as needed, at installation or later. Each named shelf is read-only at
  `/shelf/NAME`, so an original is `shelf:NAME/PATH` in `read` and in search results, and a path stays the same when
  another shelf is added. The wiki, the database and the vectors of other documents stay; the library restarts and
  indexes what came or went. One unnamed shelf (`--shelf DIR`, `--shelf-volume NAME`) keeps working as it is; to put
  named shelves beside it, give it up with `--shelf-remove unnamed` and add it again by name. `install.md` asks the
  installing agent to list every place the originals live.

## [0.2.3] - 2026-11-26

### Added

- `import vectors --model NAME FILE|-` keeps document vectors another system already computed instead of computing
  them again. The file is JSON Lines, one page a line (`path`, `hash`: the SHA-256 of the file the vector came from,
  `vector`); a vector is kept only when its hash is the current file's, and the librarian embeds the pages that are
  left. Vectors from a model other than the library's are refused, and a vector of another length stops the import
  with nothing kept. `install.md` has a new step 3: the installing agent looks for existing vectors, an embedding
  server and a GPU before asking, keeps a user's own model when they have one, and falls back to the default without
  a question when they have none. [docs/embedding.md](docs/embedding.md) says what a server for another model must do.

## [0.2.2] - 2026-11-26

### Fixed

- With semantic search on (`LIBRARY_EMBED_URL`) or a `.wiki-pending` folder in the wiki, `save` went to the
  compatibility writer, which wrote a wiki page at once, and `file --id` refused with `this registry requires its
  policy-aware filing adapter`. Such a library could not keep records first and file them later as the method says.
  Both now work as in any other library: `save` keeps one record, and `file --id` (also `--as concept`) files it.
  Neither contacts the embedding server.

## [0.2.1] - 2026-11-26

### Added

- `search` lists earlier saved answers under `asked` when records are kept: up to three `save` records from the same
  library, the same question first (`same: true`, ignoring spacing and letter case), then answers sharing at least two
  words with the question or search words. They sit beside the ranked `hits` instead of among them. In a random test of
  100 questions against a wiki of about 22,000 pages where answers had been written as wiki pages, those pages took 6.8
  of the first ten places; the original source was in the first ten for 43 questions with them and 56 with the originals
  ranked alone and earlier answers shown beside them, while the share reaching the source through either stayed the
  same (72 and 71).

- The shelf can be network storage. `setup` and `install-project` accept `--shelf-volume NAME` (a Docker volume the user
  created, for example an SMB or NFS share through the local driver) and `--shelf-subpath DIR` for one folder inside it;
  the profile mounts it read-only as an external volume. A host share mounted on macOS or Windows may not reach Docker's
  virtual machine, while such a volume mounts the share inside it. `install.md` now has the installing agent find where
  the originals live and check that a container can read them before it picks the shelf.

### Changed

- The Docker installation handoff check runs as its own job beside the test
  matrix instead of after the Rust steps on Linux. Measured twice each: a run took 2m50s and 3m24s instead of 6m04s and
  6m56s. Caching Rust builds as well did not shorten it further (3m12s, 4m23s) and is not added.
- An embedding request from the librarian no longer has a fixed 60-second limit, which cut every batch on a slow
  machine (16 parts took over 60 s on a shared four-core virtual machine) so documents never got vectors. The wait is
  now predicted from the library's own records (`benedict_embed_pace`): twice the slowest recorded time per part,
  wider while there are few records. A cut request is recorded as a lower bound and sent once more with the longer
  wait; the vector step reports `cut`.
- A batch embedding request may also take its predicted wait to connect, instead of two seconds, and a connection
  that times out counts as cut and is sent once more. A virtual machine's network stalled a connection for over two
  seconds after a few hundred requests in a row while the server was healthy, which ended the step each time.

### Fixed

- `index` stopped with `Permission denied` when the library's account could not open one wiki page (for example a
  page saved with owner-only access in a wiki that another program also writes), so nothing was indexed. Such pages
  are now left out and named under `unreadable` in the result (`count` and the first ten paths) while the rest is
  indexed; the librarian's index step carries the same report. Found on a wiki of about 22,000 pages where 358 were
  closed to the account.
- A mobile number written with both the country code and the trunk 0 (`+82 010-1234-5678`) or followed by a space
  and another number (`010-1234-5678 9시`) was not masked, because the extra digits were read as part of it. Trailing
  space-separated groups are dropped only when the rest is a number that is masked. Found in real agent transcripts
  (30 and 27 numbers left).
- A mobile number with markdown bold right before or after it (`**010-1234-5678**`, common in model answers) was
  not masked, because the stars counted as part of the number. Stars stay part of a number only when they continue
  its digits, as in an already masked `010****5678`. Found in a real agent transcript.
- A title on its own before `님` (부장님, 사장님, 차장님) was masked as a person's name, because the title starts with a
  common surname; in one transcript this was 2,619 of 3,150 masked names. Titles are kept now.
- A number or address right after an escape written out as text (`\n`, `\t`, `\r` in code, logs or JSON inside
  a string) was not masked, because the escape letter counted as part of it.

### Added

- `benedict mask [--jsonl] [FILE]` masks personal data in a text or JSON Lines file (or standard input) with the same
  rules as search and read results, so agent transcripts and logs can be kept or analysed without it. JSON Lines are
  masked string by string: keys, their order and every other value stay as written, and every line still parses. A
  summary of the lines and the masked kinds goes to standard error. On a 67 MB transcript (11,698 lines) it took 1.1 s
  and 24 MB of memory.
- `benedict gate --listen HOST:PORT` lets agents in other containers search and read a library without
  Docker access: one JSON line per connection, `search` and `read` with `--top`, `--pages`, `--question` and
  `--library` only, masked and recorded as on the command line. The room service opens it inside the library's
  own container when `LIBRARY_GATE` names an address, so a library stays one container; a gate that cannot open
  tries again while the room keeps serving. `bin/library-client` is a standard-library client. See `docs/gate.md`.
- `docs/embedding.md` (and `docs/embedding.ko.md`) explains what semantic search adds and costs, the four choices
  (off, the embedder container, a server on the host, a server elsewhere), measured speed of the container against a
  host server on a Mac, how containers reach the host for each Docker, and `launchd` and `systemd` examples. The
  installer summary names `--embed-url`, and on macOS with the embedder container it points to that page.
- `install-project` records the image that indexed a project in `.benedict/indexed-image`. A later run with the
  same image (for example `--semantic on|off` or `--embed-url`) keeps the index instead of indexing the whole wiki
  again; a new image indexes again as before.
- `setup` and `install-project` accept `--embed-url http://HOST:PORT` (and `--embed-model NAME`) to use an
  embedding server that already runs instead of starting the `embedder` service. `install-project --image IMAGE`
  uses an image built on another machine and loaded with `docker load`, so a small server does not compile.
- Semantic search for SQLite installations. The librarian embeds changed documents through a local embedding
  server (`LIBRARY_EMBED_URL`, `LIBRARY_EMBED_MODEL`) and stores the vectors in the database; the search room fuses
  word and vector rankings with reciprocal rank fusion. Results carry `engine` and `semantic.status`; a server
  that does not answer leaves the word results and exit status 1. Golden-set evaluation records the engine that
  answered. The `semantic` compose profile adds an `embedder` service (llama.cpp server, pinned by digest) and the
  `library_models` volume. `install-project` turns it on when the library and the 2 GiB embedding server fit in two
  thirds of Docker's memory, downloads EmbeddingGemma 2 at a pinned revision and checks its SHA-256, and shows the
  choice in its summary; `--semantic on|off` sets it at installation or later.
- `read` and `search` mask personal data before a result is recorded or printed, on the native path and
  through the compatibility adapter. Korean resident and foreign registration numbers keep the birth date
  and one digit (`900101-1******`), mobile numbers keep the first and last groups (`010-****-5678`),
  sole-proprietor business numbers keep three leading and two trailing digits, card, account, passport and
  driver licence numbers and personal e-mail become labels, and a person's name next to a title or label
  keeps its first and last syllable (`홍*동`). Corporate business numbers, landlines and role mailboxes such
  as `info@` stay. Source fields (`path`, `library`, `sha256`) are not changed, so the original can still be
  opened. A result that masked anything carries `"redacted": N`.
- `read shelf:PATH --pages 3-5` converts up to five pages of a non-text original (PDF, HWP, HWPX, DOCX,
  XLSX, image) to Markdown with [kordoc](https://github.com/chrisryugj/kordoc); pages without a text layer
  are read with kordoc's built-in OCR. Without `--pages` the result describes the original and says how to
  read part of it. The image pins kordoc and its parts in `readers/package-lock.json` and copies the Node
  24 LTS binary from the pinned `node` image.
- `benedict room append` keeps room conversation as it happens. The room service writes each event to
  `/data/shelf/transcripts/YYMMDD/LIBRARY-ROOM.jsonl` first, then to that room's memory, and returns its file and
  line. A repeated request ID from today or yesterday returns the earlier line. Without the room service the event
  is refused (`room service not running`); a transcript write failure refuses the event.
- Each room has its own memory window. Together they use half of the container's memory limit (half of 512 MiB
  when the limit cannot be read), and a full room drops its oldest events first. An event larger than its share
  keeps an excerpt and its transcript line. `room ping` reports each room's use and dropped count.
- Meeting tasks, replies, dispatches, `room open` and `room responses` also leave their originals in the transcript
  and need the room service.
- `save --session ID --turns DAY/FILE:A-B` (or `DAY/FILE:A..DAY/FILE:B` across midnight) links a record to its
  transcript lines. Records gain `session`, `turns`, `at`, `kind` and `filed_at`; older rows keep empty values.
- `install-project --transcript-days N|keep` (default keep) sets how long transcripts stay; the summary shows it.
- The librarian removes transcript days past `LIBRARY_TRANSCRIPT_DAYS`, counts saved records not yet filed and
  reads `golden/LIBRARY.jsonl` by default. A missing golden file is `not_configured`; a bad line is `invalid` with
  its line number. Neither stops the cycle.

- The search room. The librarian and `benedict index` write each library's index to the database: a catalog
  record per document (title, summary and hash, without the text), word counts and lengths, and one version row
  (`benedict_catalog`, `benedict_terms`, `benedict_lengths`, `benedict_index_state`; the same tables in SQLite and
  PostgreSQL). Only changed documents are written again, in one transaction. The room service loads the index into
  memory and answers `benedict search`, with the same ranking as before; while a new version loads it answers from
  the old one. Results add up to three catalog records under `catalog`; `hits` are unchanged. The librarian's
  index step reports the catalog count, distinct words and seconds. Measured on a wiki of 42,000 files
  (31,162 documents): the first index took 71 seconds within 1 GiB (peak 0.82 GB with the page cache), an index
  with nothing changed 13 seconds, the room loaded the index in about 12 seconds and held 0.2 GB, and a search
  answered in about 0.1 second, where reading the JSON index took 8 to 9 seconds.
- The default memory limit is 1 GiB per container (was 512 MiB); `--memory` changes it.
- The first librarian run after an upgrade compares five questions on the earlier JSON index file and the
  database, over the pages both hold the same: pages added, removed or changed since the file was written (such
  as the bundled skill page an upgrade replaces) are left out of both and counted in `changed_since_json`. It
  removes the file when they agree; otherwise the file stays and `index_mismatch` lists the questions.

- Setup asks whether the library starts again when the host restarts (`--autostart on|off`). `on`, the
  recommended answer and the example start's default, gives the room and librarian containers
  `restart: unless-stopped`; `off` sets `restart: "no"` for a trial library. `compose.yaml` uses
  `${LIBRARY_RESTART:-unless-stopped}` for both services, so an installed project without the answer starts
  again with the host after `docker compose up -d`. Before, the room container had no restart policy, so it
  did not come back after a host restart.

### Changed

- `save` keeps one database record (`kind: record`) and no longer writes a wiki page. `file --id` writes the filing,
  adds one golden line per question with wiki sources (another wiki source for the same question extends that line)
  and sets `filed_at`. Running it again fills only what is missing.
- The compose librarian no longer uses the example golden file. The example start copies it to
  `golden/main.jsonl` when that file does not exist yet; other libraries grow their own from filed answers.
- Search goes through the search room. Without the room service it fails with `search room not running`, and a
  library without an index fails with `run index or librarian`; search no longer reads a JSON index file or the
  wiki files. Without `LIBRARY_DB` the SQLite database sits beside `library.json`. The Python compatibility
  commands use the Rust search only when `LIBRARY_ROOM_SOCKET` is set and otherwise search their own index.
- An upgrade replaces the bundled skill page (`entities/skill_benedict-library.md`) when it is the page an
  earlier version wrote. An edited page stops the installer with a message that says how to keep it.
- `install-project` asks only where the library starts. For your own wiki it uses SQLite without a
  shelf, starts the librarian, turns autostart on and sets the memory limit from the wiki size with
  `setup --recommend-memory` (1 GiB per container up to about 50,000 pages, 1 GiB more for each further
  50,000; at most two thirds of Docker's memory). If initial indexing still runs out of memory, the installer doubles the
  limit and tries again. A summary shows every choice and the option that changes it.
- `install-project` checks that the library (UID 10001) can write the wiki. In a terminal it asks once
  before granting that UID access with `setfacl`; otherwise it stops with the exact command.
- `install-project` prints one line per step with a running clock and keeps Docker's output in
  `.benedict/install.log`; a failure shows its reason and the log path. `--progress json` prints one JSON
  event per step instead. `install.md` is the guide for installing agents.
- `install.md` tells installing agents how to upgrade an installed library: `git pull`, then
  `bin/install-project PROJECT` again. The upgrade was described only at the end of the README.

- The project entry point (`.benedict/library`) sends each command into the running room container with
  `docker exec` instead of starting a new container for every command. A search no longer waits for a
  container to start. To upgrade an installed project, delete its `.benedict/library` and run
  `bin/install-project` again with the same workspace.
- Search is one command, `benedict search`. Without `--library` it also returns, under `near`, the top hits of
  each library the central library `reads`, or that library's error. `--web` runs the deployment's
  `LIBRARY_WEB_CMD` with the library key and search terms after the inside results and puts its output under
  `web`; without it nothing leaves the library. The Python `bin/search.py` and its room code
  `rooms/room_query.py` are removed, and room-side search (side sections, box libraries, vector hits) is not
  carried over. `bin/common.py` keeps the settings, room calls and use records the remaining Python tools share.

### Fixed

- A first index stopped by the container's memory limit no longer fails with an empty reason. Setup now reports
  `initial wiki indexing failed: indexer killed (signal 9), most likely by the memory limit; raise it with --memory
  SIZE`, and an indexer that stops without printing anything names its exit status. (#2)
- `docs/docker-setup.md` explains how the installer sizes the memory limit from the wiki and raises it after an
  out-of-memory first index, and describes the scheduled `librarian` service the installer starts, `--librarian off`
  and how to check it. It no longer gives the earlier 512 MiB starting limit. (#2, #3)
- The SQLite database uses WAL mode, so long reads no longer block writes. On 31,164 pages, counting the index's
  words takes 11 seconds and loading the index into the room takes 8. Under the earlier rollback journal, a search
  recorded during either read waited ten seconds and failed with `database is locked`. An existing database switches
  when it is opened for writing and no other connection is reading it; until then it keeps its earlier mode, so an
  upgrade does not fail while the room loads the index.
- Indexing reads every page before it opens the write transaction and then writes only the changed pages
  (up to 2,000; a larger change is written while it is read, as on a first index). Before, the transaction
  stayed open for the whole read, so with SQLite a search recorded during the librarian's cycle waited
  ten seconds and failed with `database is locked` (measured on 31,164 pages: a 13-second read).
- Upgrading a library installed from your own wiki no longer points its librarian at the bundled example golden
  questions: `compose.yaml` no longer sets `LIBRARY_GOLDEN`, so the librarian reads `golden/LIBRARY.jsonl` and
  reports `not_configured` without one.
- The image makes everything under `/app` readable. A checkout with private file modes (for example cloned with
  umask 007) produced an image whose bundled files the library account could not read.
- `bin/gate.py` creates each socket with mode 0660 instead of narrowing it after it is created, so a
  client can no longer connect while the socket is still open to everyone.
- `read shelf:<path>` no longer refuses an original that is not plain text. A PDF, office document
  or image on the shelf is now described by its size and SHA-256 with `"binary": true`, so an agent
  can open the file itself instead of being told the original is unreadable.
- A Docker library bound to your own wiki now gives you read and write access to every page it
  files there. Answers saved through the room and the originals kept by `web-source` were written
  for the container's account only, so the wiki's owner could not open, back up or commit them.
  Pages filed before this change keep their old access; grant it once as described in the Docker
  setup guide.
- Installing your own wiki or an empty library now requires every setup answer. Setup used to finish
  without the database, memory and shelf answers and then mounted the bundled example shelf into a library
  built from your own material. It now stops at the first missing answer and prints that question. The
  shelf question recommends connecting your originals folder or starting with no shelf (`--shelf none`,
  an empty read-only volume); the example shelf comes only with the example start, which keeps its
  one-line installation. `bin/install-project` passes `--database`, `--database-secret-file`, `--memory`
  and `--shelf` to setup.
- The room container now mounts the same wiki and shelf as the library container. Commands sent into it
  could search the index built at installation but could not open the wiki page or shelf original it
  returned. New profiles include the mounts. For an installed project, give the room service the library
  service's mounts in `.benedict/profile.json`
  (`jq '.services.room.volumes = .services.library.volumes'`), then run `bin/install-project` again with
  the same workspace so the room container is recreated.

## [0.2.0] - 2026-11-22

The first versioned public release. Check what is installed with `.benedict/library version`; `room ping` also
reports the running version.

### Changed

- One name: the command is `benedict` (was `doseogwan`), the Rust package is `benedict`, the default image is
  `benedict-local` and the environment variables are `BENEDICT_APP`, `BENEDICT_CLI` and `BENEDICT_BIN`. The record
  table is `benedict_room_records`; the first write after the upgrade renames the earlier table, so its records stay.
  To upgrade an installed project, run `bin/install-project` again with the same workspace so its launcher calls the
  new command.
- The README's install section is four numbered steps: get Benedict, install into a project, check the connection,
  try it with an agent. The Compose sample and the Python commands moved out of the README; the Python commands are
  in `docs/python-compat.md`, which the quickstart test now runs.

### Fixed

- Search finds a word written with its ending: `반품` matches `반품하려면` and `반품은`, and `return` matches
  `returned`. A query word of two or more Hangul syllables matches indexed words that begin with its longest part
  (two syllables or more) found in the library; another word of four or more characters matches indexed words that
  begin with it. Shorter words still match whole words. The index format is unchanged, so existing indexes keep
  working.
- The example refund policy has a Korean sentence as well, so the README's first question finds it in either
  language.
- A search with no hits says why in a `hint`: when the query is Korean and the library holds no Korean words, it
  asks for the documents' language; otherwise it suggests the documents' own or fewer words. Agents no longer read
  an empty result as "no source".
- The Python compatibility search (`bin/library.py search`) uses the built Rust CLI (`BENEDICT_BIN`, `benedict`
  on PATH, or this checkout's `core/target` build) for registries the Rust CLI handles, so both clients rank and
  explain results the same way. Registries with advanced policies keep the policy-aware Python search.
- The project launcher written by `bin/install-project` runs Compose with `--progress quiet`, so an agent reads the
  command's JSON without container progress lines.
- Filing accepts nonblank answers of any length in both the local and SQL-backed writers.

- courier: output over `COURIER_SHOW` with 60 lines or fewer came back whole. Head and tail now fit within the
  character limit (head a third, tail the rest, at least one line each) and the hidden range is always named.

- `bin/task.py get` reads a result slot as well as a material; `list` showed result slots but `get` answered
  "키 없음" for them. A material wins when both have the same key, and a missing key lists both.
- `bin/read.py` sends the text of an absolute path that is a file on this machine and on no library's shelf (a
  session's own notes, a repository file) with the read code, because the reading room's machine cannot open it;
  the text lands in the same `reading_<topic>_<date>` variable. Box libraries still read inside their own box.
- Filing-cabinet pages from `bin/library.py save` are named and dated by the local day, like the legacy writer and
  existing wikis; the UTC day put an early-morning page under yesterday.
- `bin/save_query.py` refuses a `wiki_root` that does not exist on this machine instead of creating it, so a library
  whose wiki lives on another machine never grows a stray copy here.
- `bin/web.py` understands the local CLI writer's JSON line (`{"saved": true, "path": ...}`) as well as
  `저장: <path>`, so `bin/library.py save` can be a library's `web_save_cmd`; a refused default save is reported, not raised.
- `bin/search.py` uses a box library's own registry `box_cmd` when it has one, so more than one box library works;
  the single `LIBRARY_BOX_CMD` remains the default.
- `bin/embed_sync.py --prune` removes the library's vector rows (and pieces) whose document is gone from disk; before,
  a deleted page kept its vector and vector search could still point at it. Explicit, because a row's library is
  known only by its path prefix.

### Added

- `doseogwan version` (also `--version`) prints `{"version": "..."}`, and `room ping` reports the running version.
  Every crate, this changelog's newest release and the CLI name one version; a test keeps them equal.
- `LIBRARY_CENTRAL_HITS`: print only the first N of the central library's hits. Heading and record lines stay, one
  line names how many more there are, and `--all` prints them. Unset prints every hit, as before.
- `courier --write <path> [--replace]` / `courier --edit <path>`: file work through the courier — content or
  old/new blocks on stdin, all-or-nothing edits, one line back, the reason in the ledger.
- `courier/`: one door for work outside the library. `courier --why <reason> [--timeout s] -- <command>` runs the
  command, keeps the full output in a private file, shows short output whole and long output as head and tail with a
  line naming the hidden range and file, keeps the exit code (124 on the time limit, whole process group stopped) and
  writes one ledger line per run or refusal. Optional `COURIER_DENY` (accident guard, not a security boundary) and
  `COURIER_SANDBOX` (command prefix for isolation).
- `bin/librarian.py` registry choice `copies`: after each sync, a file's JSON or a command's printed JSON goes into
  the search room as one variable (refused over the snapshot's per-variable cap); a failing copy keeps the old value
  and fails the cycle, and one journal line names each result. `--clean` now keeps every `ROOM_` setting.
- `bin/librarian.py` registry choices `mail_reap` (export then remove mailbox topics past their keeping time),
  `restart` (stop and start rooms after the clean-up or the cycle so freed memory goes back to the system, keeping
  every variable in the snapshot or a JSON dump, then a full sync) and `journal_db` (journal lines inserted into a
  table, `journal.sql`, before the room copy; a failing insert fails the step). `--reap` and `--restart` run one alone.
- `bin/report.py`: keeps a finished report in a library's filing cabinet, then pipes it to `LIBRARY_REPORT_CMD`
  (title in `LIBRARY_REPORT_TITLE`). The library names no chat service — each user connects their own; not set means
  nothing leaves the machine, and a failing command is reported as a failure.
- GitHub Actions workflow runs the unit tests and the README quick start on Linux, macOS and Windows.

- Web search: `bin/search.py --web` adds the web after the inside results. `bin/web.py` asks a configured means
  (`LIBRARY_WEB_SEARCH_CMD`) with the question alone, receives each source URL itself, keeps the bodies on the library's
  shelf (registry `web_shelf`) with address, time and hash, says which were not received, and files the summary and links
  through the library's writer. Questions that look like a secret, an inside address or a pasted document stay inside;
  addresses that resolve inside are not opened, redirects included. Without `--web` nothing goes out.
- `bin/task.py`: task materials in a meeting room under short keys with three-line summaries; `list` shows no
  bodies, `get` reads one key (optionally a line range), `put` fills a result slot. Older `{path: text}` materials
  are listed with the same summary.
- `task.py add` requires `--summary`: the reader writes the lines others choose by; a cut head stays only for older
  materials.
- `task.py get --q WORDS` shows only lines holding any word, one line around; summaries take the title from a
  heading after the lead and end a header at its closing `---` even when a value wraps.
- Standalone `bin/library.py` with explicit versioned JSON registry, empty/synthetic initialization, confined
  Markdown read/save and dependency-free BM25 search. No company config, room host or database is needed.
- Synthetic subprocess regressions cover the complete standalone flow, source changes and information boundaries.
- Initial Docker/Compose example (superseded by the current container layout) with an isolated named volume and non-root user;
  bilingual quick start and an explicit required/optional subsystem and legacy adapter dependency contract.
- Local question filenames add a question hash after the slug to avoid overwriting different questions that share
  a slug. Legacy PostgreSQL-backed filenames are unchanged.
- Rooms: `bin/room.py` runs the bundled persistent room host (`runtime/kernel_room.py`, explicit `LIBRARY_ROOM_HOME`);
  `bin/room_sync.py` fills a library's search, reading, meeting and librarian rooms. A `ROOM.route` file forwards that
  room's commands to the command prefix it holds, so a room can run inside its library's container while callers keep
  the same commands.
- Optional Rust tokenizer (`native/`, standard library only, C ABI through ctypes): the same words as the Python
  tokenizer, about 3x faster. The vector image builds it (`LIBRARY_NATIVE=on`); elsewhere `LIBRARY_NATIVE=auto` uses it
  when `runtime/liblibrary_native.so` (or `LIBRARY_NATIVE_LIB`) exists and `off` keeps Python only.
- Librarian, evaluation, skill intake and backup: `bin/librarian.py` (bounded sync/index/journal cycles),
  `bin/evaluate.py` (golden-question ranks and timing), `bin/publish_skills.py` (committed Git skills into
  provenance-bearing cards) and `bin/wiki_backup.py` (verified local Git bundle snapshot and restore).
- Embedding adapter `runtime/wiki_embed_client.py`: local server over HTTP or a Unix socket, optional Gemini
  fallback, chunk helpers; off unless configured. The room search takes the database address from `LIBRARY_PG_DSN`.
  `docker build --target vector` adds `psycopg2-binary` 2.9.10; the default image stays standard-library only.
- Gate `bin/gate.py`: publishes chosen TCP services as Unix sockets so a library container without a network reaches
  only those services (database, embedding server).
- Catalog-record layer as a choice: registry `cards` (path prefixes) is copied to the rooms as `ROOM_CARD_PREFIXES`;
  without a query vector, the layer falls back to word scores and says so.
- Registry rows may name `dirs`, the folders inside `wiki_root` that hold the library's documents.
- Method and scope documents: `docs/method.md` (Korean `docs/method.ko.md`), `docs/scope-audit.md`,
  `docs/agent-usage.md`, `docs/portability.md` and `docs/verification.md`.

- Read: `bin/read.py --var TOPIC [--library KEY] [--q words] [--lines A-B] PATH…` copies originals into the reading room
  variable `reading_<topic>_<yymmdd>` (the room the library's search room points to with `ROOM_READS`, or the library's own
  room) and shows only the lines holding the question words, a line range, or the headings. Paths under another
  library's wiki folder go to that library. Box libraries read inside their box.
- Search: `bin/search.py [--library KEY] "question"` searches every library the asker may read (the central library's
  search room with its side sections, other libraries' near hits, glossary terms, memory) or one library. Rooms run
  `rooms/room_query.py`; box libraries run their own command; a stale or unreachable room falls back to a grep of the
  registry's `wiki_root` and says so. Machine-specific values are settings (`~/.config/library/search.env`).

### Changed

- The default Linux image now runs the Rust library CLI and room service. See [installation](docs/docker-setup.md).

- Container layout follows one library = one container with the library's own storage: shelf originals are mounted
  read-only, the wiki (encyclopedia, skills, filing cabinet), indexes and room snapshots are written to the data
  volume, and the search room has network access for web search. Compose no longer sets `network_mode: none`, a
  read-only root, dropped capabilities or memory/process limits; `examples/shelf` is the synthetic read-only shelf.
- `init --key K --name N` opens a new library under its own key and name; before, every new library was the
  example `main` "Example library" and had to be renamed by hand.

## [0.1.0] - 2026-10-29

### Added

- Registry: `registry.sql` creates `library.registry`, one row per library (wiki root, rooms, searcher, golden set,
  librarian, save rules); `examples/registry.example.sql` adds two made-up libraries.
- Filing cabinet: `bin/save_query.py <library> "question" "answer" ["refs"]` saves one answered question as
  `queries/<yymmdd>_<slug>.md` and one line in `log.md` under the library's `wiki_root`. Answers under 120 bytes are
  skipped; a question, answer or reference matching one of the library's `save_block` rules is refused (exit 2).
  Without the registry row nothing is saved.
- Project files: license (MIT), contributing, security, third-party notes, badges and an overview diagram (English and
  Korean).
