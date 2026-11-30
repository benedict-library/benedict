# Runtime and configuration boundaries

## Docker runtime

Docker starts the Rust `benedict` command. Activation creates the registry, wiki and database. `record` writes an entry for the named room, `room memory` reads its working records, and `recall` retrieves a durable entry by ID. Agents supply the question when they record a task. A search command alone does not archive a conversation. `file` turns a selected record into a Markdown page. See the [installation settings](docker-setup.md) and [handoff checks](verification.md).

A library can opt into a shelf with its own `shelf_root`. Search indexes its Markdown and text originals. Use `read shelf:relative/path` to open the original and obtain its SHA-256 digest. Reindex after changing an original. Keep separate registries and volumes for libraries whose contents or names must remain private.

The librarian (and `benedict index`) writes each library's index to the database: a catalog record per document
(path, title, summary from its front matter title and description or its first line, and SHA-256 hash, without the
text), word counts and lengths, with one version row per library. Only documents whose text changed are written
again, in one transaction. The search room loads the index into memory when the room service starts and answers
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
warning; it does not stop the cycle. PostgreSQL installations keep the Python vector mode below.

## Python compatibility and local file/index mode

`bin/library.py` reads an explicit JSON registry (default `./library.json`) and selected Markdown root. It does not
load hidden room settings, contact SQL or invoke SSH. Python 3.10+ standard library is sufficient. Init/save build
the persistent lexical index; external edits require `index` or the librarian. Searches use the prepared index,
not an implicit full corpus read. The local BM25 search scores whole words. The compatibility room search also scores Korean two-character sequences and weights titles and tags, so the two modes can rank the same pages differently.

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
`--library`, the central library's top word hits from each are added under `near`, and `room_sync.py` copies only
those rows into the search room's registry copy (`room` default `<key>-search`, `search` `room` or `box`, `maxd` the
vector distance limit for near hits). It goes one way — the central library is read by no one, and two libraries never
read each other. A row served only by a room elsewhere may omit `wiki_root`; local commands then refuse it. Closed entries are refused; `save_block` maps rule names to regexes. Each call selects
one root. The registry is trusted configuration, not an authorization grant or a public API.

Read paths are relative Markdown paths. Traversal and external symlinks are rejected. Saves remain in the root,
require a nonblank answer, apply the configured save rules, and return errors on refusal. Atomic page replacement plus log append
is not a multi-file transaction: an error can leave a written page. Local filenames use a question-hash suffix;
changes to the same question on the same local day retain the previous answer and references in the same page. Earlier pages with only a date keep that date and mark the time as unknown. The legacy SQL writer keeps its slug-only contract.

## Bundled room mode

`bin/room.py` runs the persistent room program in `runtime/kernel_room.py`. Set `LIBRARY_ROOM_HOME` to an explicit,
dedicated absolute data directory. `bin/room_sync.py` creates selected-library search, reading, meeting and librarian
rooms. Search holds indexes; reading holds original texts; meeting holds the mailbox `mail` (`bin/mail.py put|get|list`); librarian holds its journal.
Stopping/restoring a room uses its snapshot. Room names are `<library>-<kind>` unless the registry row's `rooms` maps
`search`/`reading`/`meeting`/`librarian` to other names. A state file under `.library-state` remembers what was sent:
later runs send only changed and deleted documents, `--full` sends everything, and `--path FILE` is the save hook. A
room that no longer holds what the state says (restart, tokenizer change) is refilled in full by the next run. Saves
with `LIBRARY_ROOM_HOME` set update the rooms at once this way.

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
number. Other section choices (`meeting_vars`, `decisions`) are for a deployment's own room client or side command:
the room sync still checks and copies them and `terms` (as `library_terms`), and a search names them under `unused`.
A session (`--session ID` or `LIBRARY_SESSION`) is not shown a side line twice: today's pages, tasks, terms and the
side command's lines (not its headings, blank lines or notes in parentheses) it was already shown are left out and
counted under `seen`; `--all` shows them. The session's lines are kept in the system temporary folder.

`bin/librarian.py --clean` tidies room variables by the registry's `clean` choice (`true` for the bundled rules, or
per-room rules: `keep`, `prefixes`, `expire_days`, `expire_prefixes`, `shells`, `unknown: report`): expired working
names and names outside the rules are dumped as JSON first, then removed, and a journal line is written. `ROOM_` names
(the room's settings, such as the sync's `ROOM_DOC_ROOT`) stay whatever the rules say.
`copies` (`{name: {"file": path} | {"command": "..."}}`, optional `timeout`) puts other copies into the search room after
each sync — a file's JSON, or the JSON a command prints (run in the registry's folder) — each as one variable the
snapshot can keep (over the per-variable cap is refused). A failing copy keeps the old value and fails the cycle; the
journal line `사본 올리기` names each result. Where the values come from (a file, a database query) stays in your registry.
Three more choices follow it, each `not configured` until set. `mail_reap` (`true` or `ttl_days`, `export_dir`) writes
mailbox topics whose last reply is older than `ttl_days` (7) one JSON file per topic, checks the size and removes them
from `mail`. `restart` (`true` or `rooms` (reading), `after`: `clean` or `cycle`) stops and starts the rooms so Python
returns freed memory to the system: variables over the snapshot's per-variable cap are dumped as JSON first, a variable
neither can keep stops the restart before it begins, and a full sync refills documents and index (searches are
lexical-only and partial until it ends). `journal_db` (`true` or `dsn_env` (`LIBRARY_JOURNAL_DSN`), `table`
(`library.journal`, see `journal.sql`)) inserts every journal line with `psql` (`LIBRARY_PSQL`) before the room copy;
a failing insert fails the step. `--reap` and `--restart` run one alone.
`bin/registry_export.py` writes the JSON registry from `library.registry` (the `options` column carries the other
choices), so a database table can stay the one source.

Rank learning: when `<wiki_root>/.wiki-pending/` exists, rooms log each search's top word and vector hits there, and a
save with `refs` labels the matching search (Beta posterior per source in `rrf_weights.json`, the fusion weights rooms
read; `room_sync.py` also copies it into the search room as `rrf_weights`). Without the folder it says
`not configured`.

An optional `index_block` map (name -> regex) keeps a matching document's body out of rooms, local indexes and
vectors: only its front matter (or first line) and a note are indexed; `read` still opens the original file.
For a large library, `records` (true, or `{"chars": N}`, default 400) makes the reading and search rooms hold each
document's bibliographic record — its front matter and the first N characters of its body — instead of the whole
body, so room memory stays small; vectors still embed the indexed text, and `read` opens the original file.
A `ROOM.route` file in `LIBRARY_ROOM_HOME` forwards every command for that room to the command prefix it holds, for
example `docker exec -i <container> python3 /app/bin/room.py`; callers keep the same room name and commands. This is trusted Python execution with trusted pickle state, not an
untrusted-code sandbox. Isolate each library by container/OS identity; mount original shelves read-only.

The included lexical room fuse makes a room host available without company modules. Hybrid search needs an
embedding server (`LIBRARY_EMBED_*`, see `runtime/wiki_embed_client.py`) and PostgreSQL with pgvector
(`LIBRARY_PG_DSN`, table `embeddings.sql`). `bin/embed_sync.py` embeds new and changed documents (same hash and model
are skipped; `--path` for one saved page, `--chunks` for 1,000-character pieces); with both settings, saves embed the
saved page at once. Setting no embeddings is explicit lexical mode,
not permission to hide a failed vector configuration.

## Existing deployment adapter

On Windows, keep the legacy room-state directory under a private user profile protected by its Windows access-control list; the POSIX token-file mode alone does not grant account isolation there. The native Unix room service is shipped inside Linux containers.

The legacy reading client accepts explicit `--attach` to bring a local document into a room. Every recipient with access to that room may read the attached contents, including after snapshot restoration.

Search is `benedict search`; `bin/read.py` and `bin/save_query.py` remain separate entry points. The room clients read
`LIBRARY_*` from the environment or a selected `LIBRARY_SEARCH_ENV` file; save uses `DATABASE_URL` and `psql`.
Do not copy deployment values into this repository.

- Room transport: `LIBRARY_ROOM_CMD`, optional `LIBRARY_ROOM_EXEC`; registry room: `LIBRARY_REGISTRY_ROOM`.
- Optional vector mode: `runtime/wiki_embed_client.py` (settings `LIBRARY_EMBED_URL` — `http://…` or `unix:///…`,
  `LIBRARY_EMBED_MODEL`, `LIBRARY_EMBED_DIM`, `LIBRARY_EMBED_PROMPTS`, `LIBRARY_EMBED_FALLBACK`), `psycopg2` in the
  image built with `--target vector`, a compatible vector table, and the database address in the room's
  `LIBRARY_PG_DSN` (or room `ROOM_PG_DSN`). Unset means lexical mode, shown in results.
- A container with no network can still reach exactly two services through Unix sockets that a separate gateway
  (`bin/gate.py --route <socket>=<host>:<port>`, standard library) publishes in a shared folder: the database socket `.s.PGSQL.5432` (DSN `…@/db?host=<folder>`) and the
  embedding server (`LIBRARY_EMBED_URL=unix://<folder>/embed.sock`).
- The optional trace settings (`LIBRARY_TRACE_*`, read by `bin/common.py`) keep their deployment behavior; the Rust CLI
  does not load them.
- Web search: `benedict search --web` runs `LIBRARY_WEB_CMD` after the inside results and puts its exit code and output
  under `web`. The setting is a shell command line; the library key and the search terms are its last two arguments,
  and nothing else is sent. `LIBRARY_WEB_TIMEOUT` (seconds, default 540) bounds it. It normally runs
  `benedict web` on the machine holding the shelf (`LIBRARY_WEB_CMD="benedict web"`). There, `LIBRARY_WEB_SEARCH_CMD`
  (environment, else `LIBRARY_SEARCH_ENV` or `~/.config/library/search.env`; `LIBRARY_WEB_SEARCH_TIMEOUT` seconds, default
  360) is the means: it gets the question as its last argument and prints
  `{"summary": text, "sources": [{"url": ..., "note": ...}]}`. Which means runs is a deployment choice; a means that costs
  money is the deployment's decision. Originals go to the library's own `<wiki_root>/.web-shelf` (the shelf `web-source`
  uses), so they stay inside its information boundary, and the answer becomes the library's filing page. Exit codes:
  0 filed, 2 refused (nothing left the library), 3 the means failed, 4 not filed. The refusal rules catch shapes, not
  meaning: a question that describes private matters in plain words passes them, so the asker still decides what is public.
  Production HTTP(S) connects directly to a validated numeric public address at each hop; TLS verifies the original host name. Environment proxy settings do not apply to this fetcher.
  HTML gets a text copy beside the original; other binary types such as PDF are kept without text. Without `LIBRARY_WEB_CMD`, `--web` sends nothing, exits 1 and names `web-source` for a source the agent found itself.
- Side step: with `LIBRARY_SIDE_CMD` set, every `benedict search` runs that shell command line beside the search and puts
  its exit code and output under `side`. Like the web step it gets the library key and the search terms as its last
  two arguments, and nothing else is sent. It is for what a deployment shows beside the hits, such as today's pages,
  meeting-room variables, decision records or glossary terms. It starts before the search and is collected after it;
  `LIBRARY_SIDE_TIMEOUT` (seconds, default 2, the wait for a query embedding) bounds it. A side step that fails or is
  stopped leaves the hits and the exit code of the search as they are and says why under `side.error`. Its output is
  masked like the rest of the result. Without the setting the result has no `side`. Its standard input brings the
  question's vector the search made, one JSON array on one line, as soon as the search has it, so the command need not
  embed the question again; it closes empty when the search made none (no embedding server, a library without vectors,
  or a library behind a gate).

## Additional required responsibilities

`bin/librarian.py` performs explicit index/room synchronization and journals outcomes. It accepts an explicit golden
file and optional local backup directory. Missing golden evidence is warning/exit 1, not success; a failed cycle
returns 2. Finite `--iterations` bounds repeated work; production scheduling is not automatically enabled.
`bin/evaluate.py` measures
retrieval rank and optional offline answer-key coverage. `bin/publish_skills.py` reads only committed local Git
skills, preserving YAML/body and immutable commit/source/tree provenance in the chosen library. Its optional
`--source-url` is a credential-free HTTPS Gitea-compatible repository URL used only to render links, never fetched.
It refuses dirty skill sources, unmanaged destinations and divergent releases; older ancestor releases are skipped.
Candidate validation precedes writes; concurrent/distributed publication is not transactionally locked.

`bin/wiki_backup.py` snapshots an explicit wiki into a verified local Git bundle and manifest archive, then can
restore to a new target with document-hash checks. It does not set a deployment remote, push, schedule NAS copies,
dump DBs, preserve room state or implement retention. These rollout gaps remain explicit in the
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
