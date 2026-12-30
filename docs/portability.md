# Runtime and configuration boundaries

## Docker runtime

Docker starts the Rust `benedict` command. Activation creates the registry, wiki and database. `record` writes an entry for the named room, `room memory` reads its working records, and `recall` retrieves a durable entry by ID. Agents supply the question when they record a task. A search command alone does not archive a conversation. `file` turns a selected record into a Markdown page. See the [installation settings](docker-setup.md) and [handoff checks](verification.md).

A library can opt into a shelf with its own `shelf_root`. Search indexes its Markdown and text originals; with `"shelf_git": true`, set by `benedict init --folder PROJECT` for a folder in a git work tree, only those git tracks or does not ignore. With `"shelf_passages": true`, also set by `--folder`, each part of a long original (about 400 characters) is found on its own beside the whole, at its lines; the index is then about three times as large. Use `read shelf:relative/path` to open the original and obtain its SHA-256 digest. Reindex after changing an original. Keep separate registries and volumes for libraries whose contents or names must remain private.

The librarian (and `benedict index`) writes each library's index to the database: a catalog record per document
(path, title, summary from its front matter title and description or its first line, and SHA-256 hash, without the
text), word counts and lengths, with one version row per library. Only documents whose text changed are written
again, a large change in parts so that searches go on between them; the version changes once, at the end. The search room loads the index into memory when the room service starts and answers
`benedict search` from it; there is no index file. When the librarian writes a new version, the room answers from
the old one until the new one is loaded. Results list up to three catalog records under `catalog` apart from the
ranked `hits`. Hits open their originals for the excerpt; a shelf original that changed since the index stays in
the results with `changed` and its text now, the result lists such hits under `stale`, and the search asks the
librarian for a cycle, which starts within a second instead of at the next interval. Without the room service, or before a library's first index, search fails and says so; it never reads
the files instead. The first librarian run after an upgrade compares five questions on the earlier JSON index file
and on the database, removes the file when they agree and otherwise keeps it and lists the questions under
`index_mismatch`.

Semantic search (SQLite installations): with `LIBRARY_EMBED_URL` set (an `http://` server answering
`POST /v1/embeddings`, such as the `embedder` service of the `semantic` compose profile) and `LIBRARY_EMBED_MODEL`
naming its model, the librarian embeds each changed document after indexing, in 1,000-character parts, at most
2,000 parts a cycle, and stores the vectors in the database (`benedict_vectors`, `benedict_vector_identity`). A new
model name embeds every document again. A request has no fixed time limit: it may take twice the slowest recorded time
per part times its parts (eight times wider while a library has fewer than five records; the first prediction is
0.5 s per part). Each request's time per part is recorded in `benedict_embed_pace` (the last 50); a request cut by
its wait is recorded at that wait, as a lower bound, and sent once more with the longer wait, and the step reports
`cut`; connecting may take the same wait, and a connection that times out counts as cut. A slow machine is therefore waited on as long as it needs, and a server that never answers is left to the next
cycle. The search room loads the vectors with the index and fuses the word ranking
with the vector ranking (best part per document, reciprocal rank fusion with k = 3 over the top 50 of each). Results
carry `engine` (`lexical-bm25` or `hybrid-rrf`) and `semantic.status`: `not_configured` without a server,
`partial` while documents still wait for vectors, and `failed` with the reason when the server does not answer; then
the word results are still printed and the exit status is 1. A failed embedding step makes the librarian cycle a
warning; it does not stop the cycle. SQLite and PostgreSQL installations keep
the same vectors and search the same way.

## Registry and local files

`benedict` reads an explicit JSON registry (`--config`, else `LIBRARY_CONFIG`, else `./library.json`) and the selected
Markdown root. It does not load hidden room settings or invoke SSH. `index` and the librarian build the index; external
edits require `index` or the next librarian cycle. A registry row holds only the fields below (`wiki_root`,
`shelf_root`, `shelf_git`, `shelf_passages`, `central`, `name`, `status`, `reads`, `dirs`, `cards`, `gate`, `token` (a gate row's pass), `sections`, `terms`, `tools`,
`maxd`); a row with any other field is refused with an error that names it.

```json
{"version":1,"libraries":{"main":{"name":"Example library","wiki_root":"wiki","central":true}}}
```

Relative roots resolve from the config parent; explicit absolute roots are supported. An optional `dirs` list
(for example `["entities", "concepts", "queries"]`) limits a library's documents to those folders inside its root. An optional `cards` list of path prefixes (for
example `["entities/skill_"]`) limits the catalog rows of a search (`catalog`, up to three) to the pages under those
prefixes, so a library shows its catalog records (such as skills) beside the hits: most query words in the title
first, then word score over the summaries; when the library has vectors that word order is fused with the pages'
order by meaning, as the hits are. Without it the rows come from every document, by words alone. Default selection requires
exactly one central entry. An optional `reads` list names the other libraries a library may search: without
`--library`, the central library's top word hits from each are added under `near`.
An optional number `maxd` on the central row is the vector distance limit for those near hits: each hit carries
`distance` (one minus the cosine of its nearest part to the question) when its library has vectors, a near hit
farther than `maxd` is left out, and a hit with no measured distance stays, since it cannot be judged. `search --near N`
takes N hits of each library instead and does not apply the limit. It goes one way — the central library is read by no one, and two libraries never
read each other. A row served only by a room elsewhere may omit `wiki_root`; local commands then refuse it. Closed entries are refused. Each call selects
one root. The registry is trusted configuration, not an authorization grant or a public API.

Read paths are relative Markdown paths. Traversal and external symlinks are rejected. Saves remain in the root,
require a nonblank answer and return errors on refusal. Atomic page replacement plus log append
is not a multi-file transaction: an error can leave a written page. Local filenames use a question-hash suffix;
changes to the same question on the same local day retain the previous answer and references in the same page. Earlier pages with only a date keep that date and mark the time as unknown.

## Search sections

Two registry choices put more beside the hits of `benedict search` (sections.rs), each under its own key and only
when it has lines; a failing one leaves the hits and says why under `<key>_error`:
`sections.today` (`{"dirs": [...], "n": 8}`, folders inside `wiki_root`, default the row's `dirs` or the whole root)
lists under `today` the pages named with today's date (`YYMMDD…` or `NN_YYMMDD…`), newest first, that hold a word of
the question; `terms` names a JSON file beside the registry, a list of entries with `표준어` (or `term`) and optional
`별칭`/`aliases`, `실체`/`meaning`, `절`/`section`, and lists under `terms` the five longest entries whose word or alias
is in the question. `tools` names another JSON file beside the registry, a list of what the library already has
for a kind of work, each with `name` (or `이름`) and optional `does`/`하는 일`, `where`/`자리` and `words`/`낱말` (other
words for the work it does), and lists under `tools` ("이미 가진 장치" in Korean text) up to five whose name or a word
is in the question, most words first, as "name — does (where)", so an agent that asks in its own words still sees the
tool before making a new way. With records on, `tasks` lists the meeting room's tasks (`room task`) that share two words with the
question, newest first, at most five; `"sections": {"tasks": false}` turns it off and `{"tasks": {"n": N}}` changes the
number. Other section choices (`meeting_vars`, `decisions`) are for a deployment's own side command; a search names them
under `unused`.
A session (`--session ID` or `LIBRARY_SESSION`) is not shown a side line twice: today's pages, tasks, terms and the
side command's lines (not its headings, blank lines or notes in parentheses) it was already shown are left out and
counted under `seen`; `--all` shows them. The session's lines are kept in the system temporary folder.

## Windows without Docker

`benedict room serve` runs natively on Windows (`install.ps1`). Windows has no Unix socket in the standard library, so the
service listens on `127.0.0.1` at a free port and writes `benedict-room 127.0.0.1:PORT TOKEN` to the `LIBRARY_ROOM_SOCKET`
file in the library folder; client and room prove to each other that they know the token before each request (the
token itself is not sent), so only an account that can read that folder reaches the room, and a client does not talk
to another program that took the port after the room stopped. Keep the library folder in the user's profile (the installer uses `%LOCALAPPDATA%\benedict\library`),
whose access list admits the user alone. Shelf reads refuse symbolic links and junctions in every path part. A
deployment's command line (`LIBRARY_WEB_CMD`, `LIBRARY_SIDE_CMD`, `LIBRARY_WEB_SEARCH_CMD`) runs without `sh` there:
Benedict splits it into words (quotes keep spaces, a backslash is an ordinary character) and starts the program
directly (a bare program name is found on PATH before System32), so pipes and other shell syntax need a script of
their own; a line that starts `cmd` or `powershell` without `-File` is refused. `backup` is not available on Windows
yet.


## Deployment settings

Do not copy deployment values into this repository.

No wait has a fixed default. Another program (a gate, the room, the embedding server) is waited for while it is alive:
as long as it answers when asked on a second connection whether it is there. A command runs until it ends. Only the side
step and a web original, which show no sign of life, are stopped, at thirty times the slowest of the last fifty times
theirs took; those times are in `waits.jsonl` beside `library.json`. A setting below that names seconds puts a time in
place of this.

- Web search: `benedict search --web` runs `LIBRARY_WEB_CMD` after the inside results and puts its exit code and output
  under `web`. The setting is a shell command line; the library key and the search terms are its last two arguments,
  and nothing else is sent. `LIBRARY_WEB_TIMEOUT` (seconds) bounds it. It normally runs
  `benedict web` on the machine holding the shelf (`LIBRARY_WEB_CMD="benedict web"`). There, `LIBRARY_WEB_SEARCH_CMD`
  (environment, else `LIBRARY_SEARCH_ENV` or `~/.config/library/search.env`; `LIBRARY_WEB_SEARCH_TIMEOUT` seconds
  bounds it) is the means: it gets the question as its last argument and prints
  `{"summary": text, "sources": [{"url": ..., "note": ...}]}`. Which means runs is a deployment choice; a means that costs
  money is the deployment's decision. Originals go to the library's own `<wiki_root>/.web-shelf` (the shelf `web-source`
  uses), so they stay inside its information boundary, and the answer becomes the library's filing page. Exit codes:
  0 filed, 2 refused (nothing left the library), 3 the means failed, 4 not filed. The refusal rules catch shapes, not
  meaning: a question that describes private matters in plain words passes them, so the asker still decides what is public.
  Production HTTP(S) connects directly to a validated numeric public address at each hop; TLS verifies the original host name. Environment proxy settings do not apply to this fetcher.
  HTML gets a text copy beside the original; other binary types such as PDF are kept without text. Without `LIBRARY_WEB_CMD`, `--web` sends nothing, exits 1 and names `web-source` for a source the agent found itself.
- Intake: with `LIBRARY_INTAKE_CMD` set, the librarian runs that command line in each scheduled cycle, before it reads
  and indexes the shelf, with the library key and the intake folder as its last two arguments. The command writes the
  files it brings in (mail, chat, news lists) into that folder, and the same cycle indexes them as `shelf:intake/...`.
  The intake folder is `LIBRARY_INTAKE_DIR` (default `intake`), a folder inside the library's shelf; in a Docker
  installation add it with `bin/install-project --shelf-add-intake intake=DIR PROJECT`, which mounts it writable for
  the librarian and read-only elsewhere. `LIBRARY_INTAKE_TIMEOUT` (seconds) bounds it. Its exit code,
  output and error are kept under `steps.intake` of the cycle; a command that fails makes the cycle a warning, the rest
  of the cycle goes on, and the next cycle runs it again. Benedict sends nothing else and keeps no source of its own.
  `LIBRARY_INTAKE_SECONDS` runs the command between the cycles too, on the multiples of that many seconds of the clock
  (`3600`: every full hour), for mail or news someone reads at a set time. That run only writes the files: `read` shows
  them at once, and the next cycle indexes them. Each run is kept as a `librarian/intake` record.
  To follow a git repository, make a clone of its own for the library, add it as a named shelf and pull it there:
  `LIBRARY_INTAKE_DIR=handbook` and `LIBRARY_INTAKE_CMD="sh -c 'git -C \"$2\" pull --quiet --ff-only' intake"`. Name a clone
  nobody works in, not a project folder. A clone that has commits of its own is left as it is and the step fails. The
  librarian's account needs read access to the repository; a read-only key is enough.
- Side step: with `LIBRARY_SIDE_CMD` set, every `benedict search` runs that shell command line beside the search and puts
  its exit code and output under `side`. Like the web step it gets the library key and the search terms as its last
  two arguments, and nothing else is sent. It is for what a deployment shows beside the hits, such as today's pages,
  meeting-room variables, decision records or glossary terms. It starts before the search and is collected after it;
  `LIBRARY_SIDE_TIMEOUT` (seconds, else measured) bounds it. A side step that fails or is
  stopped leaves the hits and the exit code of the search as they are and says why under `side.error`. Its output is
  masked like the rest of the result. Without the setting the result has no `side`. Its standard input brings the
  question's vector the search made, one JSON array on one line, as soon as the search has it, so the command need not
  embed the question again; it closes empty when the search made none (no embedding server, a library without vectors,
  or a library behind a gate).

## Additional required responsibilities

`benedict librarian` refreshes the index (and the vectors when semantic search is configured) and journals outcomes.
It accepts an explicit golden file and an optional local backup directory. A missing golden file is reported, not
counted as success. Finite `--iterations` bounds repeated work; production scheduling is not automatically enabled.
`benedict evaluate` measures retrieval rank and optional offline answer-key coverage. `benedict import skill` reads
only committed local Git skills and keeps their commit and path as provenance in the chosen library; a file that
changed after its inventory was approved is refused.

`benedict backup snapshot` puts an explicit wiki into a verified local Git bundle and manifest archive, and
`backup restore` restores it to a new target with document-hash checks. It does not set a deployment remote, push,
schedule NAS copies, dump DBs, preserve room state or implement retention. These rollout gaps remain explicit in the
[nine-part scope audit](scope-audit.md).

Snapshot archives contain the selected Git history, not only current Markdown. Treat the entire history as private
until reviewed; an archive is not a sanitization/export operation. The output archive is owner-only. Git must be
installed in the selected execution environment; the default Docker image includes it. No package is
silently installed to make an unavailable backup command look successful.

## Container boundary

One information boundary uses its own Compose project, volume, room service and registry. Compose mounts the shelf originals read-only, keeps the wiki (encyclopedia, skills,
filing cabinet), indexes and room snapshots on its writable named volume, gives the search room network access for
web search, publishes no ports and runs as a non-root account. Change a shelf original at its own source with
history (a Git commit or a new version file); the library reads it again. Parallel verification uses a distinct
project name and fresh volume. Image/dependency acquisition is an operator action requiring approval; no runtime
command installs dependencies or changes daemon configuration. Pin a validated base digest for reproducibility.

The shipped synthetic suite and isolated container checks demonstrate only the paths actually listed in
[verification](verification.md). Production caller migration, three-host/agent tests, old-wrapper retirement,
permission graphs, remote backups and disclosure/history review are separate and incomplete. Do not declare the
full operational plan complete on the strength of the minimal CLI or fake-room tests alone.
