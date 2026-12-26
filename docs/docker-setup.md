# Install with Docker (an option)

Most people do not need this page: the [one-line install](../README.md#install-in-one-line) has the same rooms, librarian and search, without Docker.

This option is for those who need PostgreSQL or want to run the library in containers. It requires Docker and jq (on Windows, use Ubuntu on [WSL 2](https://docs.docker.com/desktop/features/wsl/)). If the installer cannot pull the release image, it builds the image from source.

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
- **After an update** `room ping --shelf check` shows how many originals the shelf holds; `"empty":true` means it found no originals to read, so check the shelf setting.
- **Try it:** open an agent session in that folder and ask, "Find the return window with its source, and leave it so the next session can continue."
- **Choices** are shown in the summary (`--memory`, `--database`, `--shelf`, `--autostart`, `--librarian`, `--semantic`). [Embedding choices](embedding.md)
- **Upgrade:** `git fetch --tags && git checkout "$(git describe --tags --abbrev=0 origin/main)"`, then `bin/install-project ~/projects/notes`.

## Install a library with an agent

An agent can build the Docker image, create an installation profile and activate it.
The host needs Docker, Compose and jq. From a source checkout, resolve the start choice before building the image with `docker compose build library`. A checkout at a release tag (for example `v0.3.0`) uses that release's image from `ghcr.io/benedict-library/benedict` instead of compiling; `BENEDICT_RELEASE_IMAGE` names another registry, and `--image` uses an image already on the machine. Each release also attaches the `benedict` and `courier` programs for Linux and macOS with a `SHA256SUMS` file. Installer and runtime commands execute inside that image.

Before activation, show the workspace, storage and access modes, memory limit, and project instruction files to the user. Obtain approval for these changes.

## Install directly from a terminal

Run `bin/install-project /absolute/workspace` to choose a wiki directory, the example, or an empty library (SQLite, bundled read-only shelf, 1 GiB per container). For unattended installation, pass the user’s selection as --wiki DIR or --start example|empty before the workspace. A confirmed profile already supplies this choice. The installer builds and activates the library, then adds `.benedict/library` and a project-local instruction block to AGENTS.md, CLAUDE.md and GEMINI.md. Existing instructions are preserved. Start agents in that workspace. The host launcher needs Docker access and the installation checkout. An agent already running inside the corresponding library container uses its native client. The workspace should contain only instructions suitable for these agents; resolve any conflicting project instructions before work begins.

## Installation interview

Begin with **“에이전트와 페르소나를 위한 나의 도서관을 만듭니다.”** and **“어떤 자료로 시작할까요?”**. Use the host agent’s clickable question tool, one question at a time. Read its wording and options from the Rust CLI:

```bash
benedict setup question start --wiki-found
benedict setup question database
benedict setup question memory
benedict setup question shelf
```

Use `--wiki-found` only when a candidate wiki has actually been found in the approved scope. This recommends **내 위키 연결하기** first; otherwise the first choice is **예제 자료로 시작하기**. An undiscovered wiki can still be selected by providing its path. The recommendation is a suggestion, never consent.

Show the recommendation first with its reason. Count **기타 (직접 입력)** as one of at most three choices. When the host adds a built-in free-text choice, use it for `other` and omit the duplicate. If buttons are unavailable, show the same numbered choices and accept a number or the user’s words. Keep the displayed wording and ordering from the question output so the stored prompt matches the user’s choice. Resolve free text before applying it. Never silently map an unrecognized answer to the recommendation.

For the shelf, find where the originals live before asking (see install.md, step 2). The folder choice covers a host folder (`--shelf DIR`) and network storage reached through a Docker volume the user created (`--shelf-volume NAME`, optionally `--shelf-subpath DIR` for one folder inside it). The profile mounts that volume read-only as an external volume, so removing the installation never removes it. When the originals live in more than one place, install with `--shelf none` and add each place by name (`bin/install-project --shelf-add NAME=DIR`, `--shelf-add-volume NAME=VOLUME[:SUBPATH]`); a named shelf is mounted read-only at `/shelf/NAME` and can be added or removed later with the same options and `--shelf-remove NAME`.

Use one installation profile as the authority for the selected project, database type, storage mounts and memory limit. Suggest a project name from the selected workspace and show it for confirmation together with the resolved paths. The memory limit applies to each container; see [Memory](#memory). Where PostgreSQL needs credentials, request only a reference to an existing protected secret file; keep the connection string out of chat, the interview record, and wiki pages.

### Record each answer as it happens

Use a private settings directory for this installation and one stable project name. Run the interview commands in the same image version used to activate the project. Mount only the settings directory while asking questions. In the shell example below, `bootstrap` runs on the host; the user answers through their agent.

```bash
library_settings="${XDG_CONFIG_HOME:-$HOME/.config}/benedict/research"
install -d -m 700 "$library_settings"
project=research
image="${LIBRARY_IMAGE:-benedict-local}"
bootstrap() {
  docker run --rm -i --user "$(id -u):$(id -g)" \
    --volume "$library_settings:/settings" "$image" setup "$@"
}
bootstrap question start
```

Immediately after the actual response, pass a JSON object to `bootstrap journal append --project "$project" --buffer /settings/interview.json` on standard input. For example, **only if** the agent found no candidate and the user chose the sample, the object is `{"step":"start","wiki_found":false,"choice":"example"}`. Repeat for database, memory and shelf using the IDs in the displayed question. A typed answer uses `"choice":"other"` with the actual nonsecret `answer` and `"nonsecret":true` after checking it. Keep credentials out of this input. Use structured JSON serialization to preserve user text.

The buffer holds the prompt, choices, recommendation and actual selection while the library is being created. Apply the confirmed choices to the profile. After activation, replay the buffer with the command below; verify its receipts before deleting the temporary buffer. Retrying the same buffer returns the original decision IDs. The profile owns the current values; the librarian's database records and wiki pages explain their history.

Show the resolved host paths and access modes before connecting an existing wiki or shelf.
For a bound wiki, run bootstrap as the host user who will open the wiki. The generated profile records that numeric user ID. New filing pages grant that user read/write access through a POSIX access control list. The wiki filesystem must support access control lists when the accounts differ. The container runs as UID/GID 10001. It needs read/write access to the wiki and read access to the shelf.
For an upgrade, regenerate the profile as the host installer. Verify existing filing receipts too. If legacy pages deny access, after approval grant only that user read/write access to the identified pages, as their owner, then repeat the check. The wiki and shelf must be separate directories. Report any missing permission and ask before changing it.

## Install

Run from the repository root using the same bootstrap function and project name. Set `workspace` to the adopter’s confirmed project directory. Create the profile from the answers already collected. For a custom path or an explicitly chosen memory cap, supply the resolved value together with the answers file.

```bash
bootstrap --project "$project" --answers /settings/interview.json --output /settings/compose.json
export LIBRARY_IMAGE="$image"
library_compose=(docker compose -f compose.yaml -f "$library_settings/compose.json")
bin/install-project "$workspace" "$library_settings/compose.json"
"${library_compose[@]}" run --rm -T library setup journal replay < "$library_settings/interview.json" > "$library_settings/receipts.json" || exit 1
# For a bound wiki, verify each saved decision from the actual host account.
bin/verify-wiki-access "$library_settings/compose.json" "$library_settings/receipts.json" || exit 1
```

**예제 자료로 시작하기** seeds the bundled example and its example shelf; it may skip the remaining questions (SQLite, 1GiB, starts again with the host). Any other start must answer the database, memory, shelf, central and autostart questions: setup stops at the first missing answer and prints that question for the agent to ask. For **내 위키 연결하기**, show the resolved host path and supply `--wiki "/absolute/path/to/wiki"`. **내 원본 폴더 연결하기** requires `--shelf "/absolute/path/to/shelf"` and is mounted read-only. **서가 없이 시작하기** (`--shelf none`) mounts an empty read-only volume; your own library never receives the example shelf. **새 중앙 도서관으로 두기** (`--central new`) makes this library a central library that later libraries can sit under; **이미 쓰는 중앙 도서관 아래에 두기** (`--central HOST:PORT`) records the address of that library's gate, and that library's operator adds this one as [the gate guide](gate.md) shows. The installer never searches the machine for other libraries. **시동 때 다시 켜기** (`--autostart on`) gives the room and librarian containers `restart: unless-stopped`, so they come back after a host restart; **직접 켤 때만** (`--autostart off`) sets `restart: "no"` for a trial library. Without an installed profile, `LIBRARY_RESTART` sets the same policy in `compose.yaml`. `bin/install-project` accepts the same `--database`, `--database-secret-file`, `--memory`, `--shelf`, `--central` and `--autostart` answers. `--semantic on` (setup and installer) adds the `embedder` service of the `semantic` compose profile and points the library, room and librarian at it; it needs SQLite. Without `--semantic`, the installer turns it on when the library's memory limit plus 2 GiB fits in two thirds of Docker's memory. `--embed-url http://HOST:PORT` (with `--embed-model NAME`, default `embeddinggemma-2`) uses an embedding server that already runs instead of the `embedder` service; the address must be reachable from the library's containers. `bin/install-project --image IMAGE` uses an image loaded with `docker load` and does not build.
Resolve both paths on the Docker host before generating the profile. Docker rejects missing directories.
The generated profile contains the mount settings and the project name. Running setup again with the
same options reuses the profile. To change a setting such as the memory limit, generate a second profile
file, review the change and select that file in subsequent Compose commands. Keep the same project name
to reuse the existing data volume.

For an existing PostgreSQL database, pass `--database postgres --database-secret-file /absolute/path/to/protected-file`. The operator's secret file contains the connection URI; the generated settings contain the file reference. Verify the runtime account can read that file. The library, the room and the librarian receive the secret through Docker Compose. Without `--database` the installer looks for a PostgreSQL that already runs and stops to ask when it finds one. A library installed on SQLite moves with `bin/install-project --database postgres --database-secret-file FILE PROJECT`: the rooms stop, `benedict import database /data/library.sqlite3` copies the records with their numbers, the index and the vectors in one transaction, and the rooms start on PostgreSQL. If the copy fails nothing is moved and the library runs on as before. The SQLite file and the earlier profile (`profile.json.sqlite`) stay; to go back, put that profile in place and run the installer again (records made since the move stay in PostgreSQL). For existing environment-based deployments, the previous `LIBRARY_DB_URL` integration still works.

Activation verifies wiki access, shelf readability and database initialization before publishing
`/data/library.json`. An existing registry is preserved. Activation builds the first index so a fresh agent can immediately search the wiki. The default wiki, registry, SQLite database and
generated indexes persist on the project's data volume. A connected wiki remains on its own host mount. The running room service retains active observations in memory and uses the selected database; the library commands connect over the project volume’s Unix socket.

## Memory

The memory limit applies to each container. Without `--memory`, `bin/install-project` counts the wiki's Markdown pages and bytes and chooses the limit: 1 GiB up to 50,000 pages and 700 MB, then 1 GiB more for each further 50,000 pages, at most two thirds of Docker's memory. Indexing reads one page at a time: a wiki of 42,000 files (540 MB, 31,162 indexed documents) peaked at 0.82 GB including the page cache. `setup --recommend-memory --pages N --bytes N --docker-memory N` prints the same choice.

If the first index still runs out of memory with a limit the installer chose, the installer doubles the limit, up to the same two thirds, and indexes again; its summary says the limit was raised. A limit given with `--memory` is kept: the installation stops with `initial wiki indexing failed: indexer killed (signal 9), most likely by the memory limit; raise it with --memory SIZE`. Run the installer again with a larger `--memory`.

## Verify a fresh container
Activation installs the bundled Benedict library skill in the wiki. Run `benedict search benedict-library` or `benedict read entities/skill_benedict-library.md` through the assigned library entry point. Each information boundary needs its own registry, volume, and room service. Only attach sources the recipient may read.

```bash
"${library_compose[@]}" run --rm library save "Which dispatch day did we agree on?" \
  "Friday" --refs "Approved dispatch memo, section 2" --query "dispatch weekday"
"${library_compose[@]}" run --rm library search "dispatch weekday"
```

Capture the record ID returned by the save command and use `recall --id ID` in a fresh
container to read the original question, search terms, answer and source. Each invocation of
`run --rm` uses a new container while retaining the selected storage. To inspect the assigned limit,
run `cat /sys/fs/cgroup/memory.max` inside a runtime container on a host using cgroup v2.

## Snapshot and restore the wiki

The Rust command packages committed Markdown and its Git history in a tar archive with a
SHA-256 manifest. Use a new archive path outside the wiki and restore into a new directory.

```bash
"${library_compose[@]}" run --rm library backup snapshot --config /data/library.json --out /data/wiki-backup.tar
"${library_compose[@]}" run --rm library backup restore --archive /data/wiki-backup.tar --target /data/recovered-wiki
```

Both commands verify the Git bundle. Restore also verifies the commit and each Markdown file
before the recovered wiki becomes visible. Preserve the database and shelf separately.

## The librarian

`bin/install-project` starts the `librarian` service of the `rooms` Compose profile together with the room. Once a day it rebuilds the index, measures the golden questions and records the result. With `--autostart on` it starts again with the host. `--librarian off` installs without it, for example for a read-only wiki. The installation summary shows `Librarian running: rebuilds the index once a day` or `Librarian off`. Check it, or start it later:

```bash
"${library_compose[@]}" --profile rooms ps librarian
"${library_compose[@]}" --profile rooms logs --tail 20 librarian
"${library_compose[@]}" --profile rooms up -d --no-build librarian
```

### Run a librarian cycle by hand

After activation, run the Rust librarian against the selected library. A golden file contains
questions paired with expected wiki documents. Supply the path visible inside the container.

```bash
"${library_compose[@]}" run --rm library librarian --library main --golden /data/golden.jsonl
"${library_compose[@]}" run --rm library room memory --room librarian --library main
```

The cycle rebuilds the index, opens the retrieved sources during evaluation and writes its
actual start, end and result to the librarian room and the selected database. Use the returned
`record_id` with `recall --id` after replacing the container. A missing golden configuration
or a retrieval miss returns 1. An execution or journal failure returns 2 and stops the loop.
For a finite schedule add `--iterations N --interval SECONDS`. To create a verified wiki snapshot
on each cycle, also supply `--backup-dir /data/backups`.

## Remove an installation

Run these from the Benedict checkout with the project you installed. Removing goes in three steps, from the one
that keeps everything to the one that cannot be undone; stop at the step you need.

```bash
profile=~/projects/notes/.benedict/profile.json
PROJECT=$(jq -r .name "$profile")
# 1. Stop the library: the containers go, the data volume, the image and the project files stay.
LIBRARY_IMAGE=$PROJECT-library docker compose -p "$PROJECT" -f compose.yaml -f "$profile" --profile rooms down
# 2. Also remove the image the installer tagged for this project.
docker image rm "$PROJECT-library"
# 3. Also remove the project's data volume: indexes, records, room snapshots and the embedding model
#    (a wiki connected from a host folder stays where it is). Take a snapshot first; this cannot be undone.
LIBRARY_IMAGE=$PROJECT-library docker compose -p "$PROJECT" -f compose.yaml -f "$profile" --profile rooms down --volumes
```

Then delete the project's `.benedict` folder and, in `AGENTS.md`, `CLAUDE.md` and `GEMINI.md`, the lines from
`<!-- Benedict project instructions -->` to `<!-- End Benedict project instructions -->`. A shelf volume you
created yourself (`--shelf-volume`, `--shelf-add-volume`) is external and is never removed by these commands.
