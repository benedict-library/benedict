# Agent use: search, originals, filing and mailbox

Start with the [library method](method.md). In an activated installation, run `benedict method` (Korean: `--lang ko`) to read it before selecting a registry.

Use a dedicated library/container and synthetic examples first. The paths below refer only to a checkout and a new
local data directory. Never substitute a production root while testing.

## Working from Docker

Start with the [setup interview](docker-setup.md). In the activated project use `benedict search` to find documents, `benedict read shelf:river-field-note.md` to open the sample original, and `benedict file --id RECORD` to file an answered observation with its evidence. A librarian agent compares sources and records the synthesis with `benedict record --room librarian --question TITLE --answer SYNTHESIS --source REFERENCES`. Publish its encyclopedia page with `benedict file --id RECORD --as concept`. Use the same library for both commands. The maintenance command refreshes the index and reports retrieval checks. Without `--library`, `benedict search` also lists under `near` the top hits of each library the central library `reads`. Results list under `catalog` up to three catalog records whose title or summary matches the words, apart from the ranked `hits`: open them first when the question asks what something is. When records are kept, `asked` lists up to three answers saved earlier with `save` in the same library, apart from the ranked `hits` so they never take a place from the documents: first an answer to the same question (`same: true`; spacing and letter case do not count), then answers whose question or search words share at least two words with this one. Each shows the question, the first 300 characters of the answer, its sources and whether the librarian has filed it. Search answers from the search room; a library without an index fails with `run index or librarian`. `--web` adds the deployment's web step after the inside results ([portability](portability.md)). [External work and the courier](courier.md)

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

While it waits, the librarian looks at the wiki folders every `LIBRARY_WATCH_SECONDS` (default 30, `0` turns it
off). A page that another tool adds, removes or renames starts a cycle then, so a page written outside Benedict is
found within about half a minute. A tool that writes a page and needs it found at once runs `benedict librarian
--request` in the room; the librarian starts within a second. Such a cycle updates the index and vectors only and
its row has `"trigger":"watch"` or `"trigger":"request"`; the full cycle runs on the schedule.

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
