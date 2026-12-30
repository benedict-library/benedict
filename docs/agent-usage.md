# Agent use: search, originals, filing and mailbox

Start with the [library method](method.md). In an activated installation, run `benedict method` (Korean: `--lang ko`) to read it before selecting a registry.

Use a dedicated library/container and synthetic examples first. The paths below refer only to a checkout and a new
local data directory. Never substitute a production root while testing.

## Working from Docker

Start with the [setup interview](docker-setup.md). In the activated project use `benedict search` to find documents, `benedict read shelf:river-field-note.md` to open the sample original, and `benedict file --id RECORD` to file an answered observation with its evidence. A librarian agent compares sources and records the synthesis with `benedict record --room librarian --question TITLE --answer SYNTHESIS --source REFERENCES`. Publish its encyclopedia page with `benedict file --id RECORD --as concept`. Use the same library for both commands. The maintenance command refreshes the index and reports retrieval checks. Without `--library`, `benedict search` also lists under `near` the top hits of each library the central library `reads`: up to three of each, within the central row's `maxd` ([portability](portability.md)). `--near N` asks for up to N of each and leaves none out for its distance, for a screen that puts all the libraries in one list. Results list under `catalog` up to three catalog records whose title or summary matches the words, apart from the ranked `hits`: open them first when the question asks what something is. When records are kept, `asked` lists up to three answers saved earlier with `save` in the same library, apart from the ranked `hits` so they never take a place from the documents: first an answer to the same question (`same: true`; spacing and letter case do not count), then answers whose question or search words share at least two words with this one. Each shows the question, the first 300 characters of the answer, its sources and whether the librarian has filed it. Search answers from the search room; a library without an index fails with `run index or librarian`. `--web` adds the deployment's web step after the inside results ([portability](portability.md)). [External work and the courier](courier.md)

## Which agent did what

Give each agent its name in `LIBRARY_AGENT` (one line, up to 64 characters). Every record it leaves then carries that
name, and `recall` shows it. A caller at the [gate](gate.md) is recorded under the name of its pass instead.

```bash
export LIBRARY_AGENT=mira
benedict search refund
benedict activity --after 0
# {"rows":[{"id":1,"at":"…","agent":"mira","library":"main","session":"","did":"search","sources":["entities/refund.md"]}],"last":1}
```

`activity` is for a program that shows how a library is used. It lists rows oldest first, 500 at a time (`--limit`, at most
5000); pass the `last` it returned as the next `--after`. Questions, search words and answers are not in it. The sources
are page names, and a page name can itself tell something, so keep the list with the library's owner. `session` is the
conversation that did it (`LIBRARY_SESSION` or `--session`); `did: "show"` is a session opening a work with `work show`,
its ID under `sources`, so a program can count the works a later session went on from.

## Working without Docker

The same commands run from the one-line installers or a build of `core/` ([README](../README.md)). The installers set
`LIBRARY_CONFIG`, `LIBRARY_DB` and `LIBRARY_ROOM_SOCKET` for you (open a new shell, or load `~/.config/benedict/env` on
Linux and macOS); with a build of `core/`, set them yourself. Then start the room service, search, read and file:

```bash
export LIBRARY_CONFIG=/tmp/example-library/library.json LIBRARY_DB=/tmp/example-library/library.sqlite3 \
  LIBRARY_ROOM_SOCKET=/tmp/example-library/rooms.sock
benedict init --demo
benedict room serve &
benedict search refund
benedict read entities/refund.md
benedict save --refs entities/refund.md \
  "When may a fictional product be returned?" \
  "The synthetic refund policy allows an unused fictional product to be returned within 14 days. This answer refers only to the example document and makes no real merchant claim."
benedict file --id RECORD_ID
```

Inspect the returned path/text and cite originals. `save` keeps a record and prints its `record_id`; `file --id`
writes the wiki page and refreshes the index, and the page names the record that `benedict recall --id ID` shows. Stop
the room service with Ctrl+C in its window (or end the `benedict room serve` process); the records stay in the database. After edits made by another editor, run `benedict index` or the
librarian.

When local sources do not answer a public question, use the web search capability already available to your agent. Search with public terms only; keep private project details local. Choose the original source and archive it with `benedict web-source --library KEY "public question" "source URL"`. Read the returned `read_path`, verify the evidence, then file the answer with its source. No provider registration or shared search quota is needed from the library. If the agent lacks web search, report that limitation.

`web-source --question "exact user wording" "public search terms" "source URL"` keeps the user's wording in the local search-room record when database recording is enabled. The fetch adapter receives the public terms and source URL. The receipt includes the archived original's hash and can be found from a new session.


## Shared work in rooms

With the room service running and records on, working notes and shared tasks stay in the room database instead of
one conversation:

```bash
benedict work open "When may a fictional product be returned?" "Check the refund policy first"
benedict work note WORK_ID "The policy says 14 days" entities/refund.md
benedict room task --question "Does the synthetic answer match entities/refund.md?" --source entities/refund.md
```

Material several agents read goes into a named task once; a request then names only the task and key:

```bash
benedict task add refund_261211 /path/policy.md --key policy --summary "refund policy"
benedict task get refund_261211 policy --lines 1-40
echo "14 days" | benedict task put refund_261211 answer_a
echo "done, see answer_a" | benedict mail put refund_261211 --from helper-1
benedict mail get refund_261211
```

A library can carry work of its own without it living in Benedict. `benedict NAME …` runs an add-on program
`benedict-NAME` found beside `benedict` or on the PATH, with the same environment, and `benedict gate send KEY NAME …`
sends it to a library that runs elsewhere, through that library's gate (docs/gate.md §6).


An agent fills what a task leaves open: a number, a default, an approval step. Its tests come from the same thought, so
they pass. List such conditions before building, each with the words that carry it:

```bash
benedict work condition WORK_ID "Returns are possible for 14 days" --quote "within 14 days" --source entities/refund.md
benedict work condition WORK_ID "Opened boxes are not returned" --ask "May an opened box be returned?"
benedict work show WORK_ID
```

- `--quote` alone: the words must be in the task as it was opened, so open the work with the user's own words.
- `--source PATH`: the words must be in the page as this work read it. `--source RECORD_ID`: in a saved answer.
- `--ask`: there are no such words. The reply lists `asked_before`, answers already given to a question like it. Keep the
  user's answer with `benedict save`, then quote it with its record ID, or take the condition out with `--drop REASON`.
- `work show` lists the conditions as `based`, `unbased`, `to_ask` and `dropped`; `open` counts the middle two.

One rule per condition. Words that only name the subject do not say the rule: "a discount" does not say when it applies
or how it is rounded. Build the parts that do not depend on an open condition, and wait with the rest.

## A session's work

Give a conversation one name in `LIBRARY_SESSION` (or `--session ID` on `search`, `read` and `work open`). Its first
search or read opens a work record under the words it asked, and each later search and read of the session is noted on
it. The next session then finds what this one looked for and read, without the agent keeping a list. A work the
session opens itself with `work open` takes over from then on. Each reply names the work under `work`
(`{"id":7,"opened":true}`) and the text output shows its line. The work stays in the central library, whichever
library a page is read from. `read --work ID` keeps one read on a work whatever the session.

A search also shows, apart from the ranked hits, what other sessions noted on their work and the librarian has not
filed yet: judgments (`work note`) and courier runs (`work ran`) that share two words with the search (`worked`, text
"Work notes not yet filed"). So the next session goes on from what others concluded before anything is filed.

```bash
export LIBRARY_SESSION=mira-4821 LIBRARY_TEXT=1
benedict search refund          # ends with: ## Work — 7 (this session's work: …)
benedict read --q "14 days" entities/refund.md
benedict read --stdin /home/mira/shop/cart.rs < /home/mira/shop/cart.rs
benedict work note 7 "The cart does not check the 14 days" /home/mira/shop/cart.rs
```

- `read --lines A-B` shows those lines with their numbers, `--q WORDS` the lines that hold one of the words with the
  line before and after each, and `--toc` the contents: where each heading starts and how much stands under it.
- `read --stdin ABSOLUTE_PATH` reads a file outside the library from standard input, such as code on the agent's
  machine. It is recorded masked under that path, like a page that was read, and printed as it was given. A page of
  the library is not accepted this way.
- `LIBRARY_TEXT=1` makes text the output of `search` and `read`; `--json` asks for JSON again.
- A `work`, `var`, `record`, `recall` or `room` command that names no `--library` means the registry's one central
  library, as `search` and `read` do, and `main` when the registry has none.

The library compares letters. Whether the quoted words support the condition is for its reader to judge, and a condition
nobody lists is not seen.

Give collaborators in the same library only the task ID; `benedict room --help` lists opening a task and replying to
it. Meeting replies are task state, not proof that a human approved a change. Keep question, input, status and reply
in the shared room instead of relying on private conversation memory.

## Librarian, evaluation, publishing and backup

Run one explicit librarian cycle, or a finite interval loop. Provide a golden file so the absence of quality
evidence is not treated as success:

```bash
benedict librarian --library main --golden examples/golden.jsonl --iterations 1
```

`--iterations 2 --interval 60` is a bounded two-cycle example, not a production scheduler. The librarian refreshes
the index (and the vectors when `LIBRARY_EMBED_URL` is set), evaluates, and journals actual outcomes. A missing golden
file is a warning; cycle failures are failures. `--backup-dir` explicitly enables a local backup step and requires Git.

### Pictures and other originals on the shelf

The index holds the `.md` and `.txt` originals of the shelf. Four settings of the librarian add the others, each a list
of extensions without the dot; none is set by default.

| Setting | What the librarian does with these originals |
|---|---|
| `LIBRARY_SHELF_READ` | reads their text with the readers (`pdf,hwp,hwpx,docx,xlsx,pptx,zip,eml`), newest first, for up to `LIBRARY_SHELF_READ_SECONDS` (default 900) a cycle |
| `LIBRARY_SHELF_PICTURES` | keeps their name, folders, size and time, and makes their vector from the picture and that text together (`jpg,jpeg,png,webp,gif,bmp`) |
| `LIBRARY_SHELF_NAMES` | keeps their name, folders, size and time (`mp4,mov,m4a,mp3,msg`) |
| `LIBRARY_SHELF_PRIVATE` | a pattern: an original whose path matches is kept by name only, whatever its extension, and is neither read nor embedded as a picture; a file inside an archive or a mail whose name matches is not read either |
| `LIBRARY_SHELF_PRIVATE_EXCEPT` | a pattern: an original whose own file name matches is read although its path matches `LIBRARY_SHELF_PRIVATE`. What `read` and a search show of it is masked as everything else is |
| `LIBRARY_SHELF_CLOSED` | a pattern: an original whose path matches (an identity paper) is kept by name only like `LIBRARY_SHELF_PRIVATE`, no exception applies, and `read --pages` gives its name, size and hash and no text. A person opens it from the shelf. The `.md` and `.txt` originals are read as before |

A picture is found by what it shows when the embedding server's model reads pictures: see
[pictures](embedding.md#pictures). Otherwise it is found by its name and folders.

### Versions and formats of one document

Each cycle the librarian groups the shelf originals that are versions or formats of one document: a draft and its
final, the HWP and the PDF printed from it. In one folder, two names are one document when they are the same once the
version words are taken out (final, draft, v2, a date, a copy's "(1)", 최종, 초안, 수정본 and the like); only document
formats join by name, so a program and its log stay apart. `LIBRARY_FAMILY_ID` names a document number pattern (for
example `[A-Z]{2}\d{4}-\d{3}`): two names in one folder that carry the same number are one document whatever else they
say. Originals whose read text is the same join in any folder. The representative is the newest original a person
edits; a PDF, a picture or a web page is a copy and comes after it.

A search shows a family once, at its representative, with `versions` and the `other_versions` it saw. Every
original stays on the shelf and can still be read. `benedict families --library KEY` lists the families,
representative first, for a file explorer that folds each family into one line.

The native Rust librarian reads `golden/LIBRARY.jsonl` next to `library.json` when `--golden` and `LIBRARY_GOLDEN`
are not given. `benedict file --id` adds one line there for each filed question with wiki sources. A missing file
is reported as `not_configured` with a `hint` naming the file to put and its line form, and an unreadable line as
`invalid` with its line number; neither stops the cycle. Without `--library` the native librarian keeps every
active library of the registry whose pages are here (not a gate row), the central one first, one journal row each;
`--golden` and `LIBRARY_GOLDEN` then score the central library only. In a library with `cards`, each golden
row also gets `catalog_rank` (the place of the answer among the up to three catalog rows), the summary
`catalog_hit`, and the cycle lists the questions whose answer is not among those rows under `catalog_misses`.
A catalog row ranks every word of the title and whole description and shows the first 300 characters.
Each cycle also counts saved records not yet filed (`records.unfiled`) and removes shelf transcript days older than
`LIBRARY_TRANSCRIPT_DAYS` (unset or `keep` removes nothing).

Without Docker the room is the librarian: with `LIBRARY_CARE=1`, which the installers set, `benedict room serve` runs the
same cycles beside its requests, and also follows a project folder (`benedict init --folder`): a document that is
written, changed or deleted there is found without a command.

While it waits, the librarian looks at the wiki folders every `LIBRARY_WATCH_SECONDS` (default 30, `0` turns it
off). A page that another tool adds, removes or renames starts a cycle then, so a page written outside Benedict is
found within about half a minute. A tool that writes a page and needs it found at once runs `benedict librarian
--request` in the room; the librarian starts within a second. Such a cycle updates the index and vectors only and
its row has `"trigger":"watch"` or `"trigger":"request"`; the full cycle runs on the schedule. A cycle the wiki starts
reads the wiki pages only; new shelf originals are read by a requested or a scheduled cycle.

The scheduled cycle also picks what goes into the filing. Agents keep finished answers with `benedict save`; only the
librarian files them. With `LIBRARY_JUDGE_COMMAND` set, each saved answer not yet filed or judged goes to that command
as JSON on standard input (`question`, `options` `file`/`keep`, `basis`, `reference`); the last line it prints is
JSON with `choice` `file` or `keep`. A `file` is filed as `benedict file --id` would, and every choice is kept in
the librarian room (`librarian/pick`), so an answer is judged once. Without the command the answers wait and the
cycle row counts them. With `LIBRARY_AGENT_COMMAND` set, a reading-room workplace that found or decided something and
has no note during the last interval goes to that command (`work_id`, `question`, `notes`, `how`), which chooses who writes its finished answer with
`benedict save`; it is handed over again only after new notes (`librarian/agent`). `LIBRARY_PICK_LIMIT` (default 20)
and `LIBRARY_AGENT_LIMIT` (default 1) cap each cycle, `LIBRARY_PICK_BASIS` replaces what the judge weighs, and a
command gets `LIBRARY_PICK_SECONDS` (default: the interval) to answer.
`benedict librarian --pick-round` runs only this step. Set `LIBRARY_AGENT_COMMAND` for that command alone when writing
takes long: the librarian that keeps the index then does not wait for it.
With `LIBRARY_PICK_COURIER=1` and no command set, the librarian asks through the courier instead: it leaves one
request in its room per question (`judge record ID` or `write work ID`, the input JSON in its answer), a host runs
`courier handoff` for it, and a later cycle reads the delivered answer; a failed answer leaves a new request.
The scheduled cycle also keeps the library's work list in its librarian room (`librarian/work-list`). Code finds a
page whose `[[link]]` names no document by its path, file name or title (`broken_link`) and pages that share one title
(`same_title`); with `LIBRARY_CHECK_COMMAND` set, that command reads `{"library", "wiki"}` on standard input and
prints as its last line `{"items": [{"kind", "target", "detail"}]}`, every item it finds now. A new find opens an
item, a find with other details is kept again, and an item no longer found is closed; an item the command reported
closes only on an answer of the command. `benedict librarian --work-list` prints the open items in the order they are handed:
the most valued first, then those without a value, and the newest first among equals. `benedict librarian --work-value`
reads `{"items": [{"id", "value", "by", "why"}]}` on standard input and keeps, for each open item, a value from 0 to 1
and who gave it (`librarian/work-value`); a later value takes the place of an earlier one.
With `LIBRARY_SORT_LIMIT` above 0 the librarian first asks who does each item, up to that many a cycle: `code` (a rule
settles it), `judge` (choosing among given answers settles it) or `agent` (someone has to read and write). The question
goes to `LIBRARY_SORT_COMMAND` as `{"task", "library", "wiki", "item", "hands", "how"}` on standard input, or with
`LIBRARY_PICK_COURIER=1` as one `sort item ID` request; the answer is `{"hand", "why", "replace"}`. For a `broken_link`
the librarian writes each `replace` row (`word`, and `page` or null) into the page itself and keeps the answer with the
lines before and after (`librarian/work-hand`). A name left out, or an answer it cannot use, stays for an agent, and
only what is left for an agent is handed out. `--work-list` shows `hand` once it is known; an item is asked about once.
Open items then go to be fixed: to `LIBRARY_WORK_COMMAND` as `{"task", "library", "wiki", "item", "how"}` on
standard input, or with `LIBRARY_PICK_COURIER=1` as one `fix item ID` request for the courier. `LIBRARY_WORK_LIMIT`
(default 1) caps each cycle; `0` hands out nothing, for an installation whose agents take work from `--work-list`. The next look checks the fix; an item still open is handed again after three intervals.
An agent that took a `broken_link` from the list settles it with `benedict librarian --work-answer`, which reads
`{"items": [{"id", "why", "replace"}]}` on standard input: the librarian writes the page, keeps the answer under the
agent's name with the lines before and after, and tells back what it refused and why.
With `LIBRARY_SOURCE_LIMIT` above 0 code also finds each readable shelf original that no page of knowledge names
(`new_source`), and keeps up to that many open at once. A page names an original in the `sources` of its front matter, in
a `[[link]]`, in a written link `[text](path)` or in a code span, with or without the lines it speaks of: by its path, or
by an ending of it, down to the file name, that no other original has. A folder written as a path names the originals in it; a whole
shelf does not. A filed answer in `queries/` does not count. The
item closes when a page names the original. A sorter's `code` or `judge` settles it when nothing in it has to be written,
and an agent says the same with `--work-answer` and `{"id", "why"}`; a settled original comes back only when its text
changes. Set the limit for libraries whose originals are meant to become pages, and leave it unset where another program
writes them.
`benedict librarian --work-sort` only sorts the list as it stands, without the look that reads every document.
`benedict librarian --work-round` runs only this step, without the index, vectors and evaluation of a full cycle.

```bash
benedict evaluate --library main --golden examples/golden.jsonl
benedict import --library main skill /path/to/committed-synthetic-skills/skills/packing
```

The import command inventories approved files and prints a confirmation; run it again with `--approve CONFIRMATION`
to copy them, preserve the Git original and write the catalog card. Rust checks the committed skill, scans for
secret-like content, checks prior provenance and refreshes the index. A file that changed after the inventory is
refused. Copy the fictional sample from `examples/skills/` into a separate test source repository and commit it there.

For a synthetic wiki in a Git-capable runtime, snapshot and restore to a new directory:

```bash
benedict backup snapshot --library main --out /tmp/example-library/wiki-snapshot.tar
benedict backup restore --archive /tmp/example-library/wiki-snapshot.tar --target /tmp/example-library/restored-wiki
```

The archive holds a Git bundle of the wiki and a manifest of its files; restore checks both before it writes, and the
destination must not exist. The archive includes Git history: do not distribute it without history/privacy review. A
wiki bundle does not back up room snapshots or databases. `backup` is not available on Windows yet.

Read actual failure results: missing evidence, refused saves, failed evaluation and uncertain publication must not
be presented as success. [Method](method.md), [scope audit](scope-audit.md) and [verification](verification.md) define
what this package does and what rollout work remains.
