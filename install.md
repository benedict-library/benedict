# Install Benedict with an agent

This file is for the agent that installs Benedict for a user. Read it to the end before running any installation command.

OBJECTIVE: Install a Benedict library into the user's project folder while asking the user as little as possible: one question about where to start, one about where the originals live when the user brings their own wiki, one about embeddings only when you find some that already exist, and another only if the installer finds something the user must decide.

DONE WHEN:

- The installer prints `Benedict is ready in PROJECT` and its summary.
- `PROJECT/.benedict/library room ping` prints `"ready":true`.
- You have shown the user the summary, including how to change a choice.

## TODO

- [ ] Ask where the library starts from
- [ ] Find where the originals live (own wiki only)
- [ ] Find embeddings, an embedding server and a GPU that already exist (own wiki only)
- [ ] Check that Docker and jq work
- [ ] Run the installer
- [ ] If it stops, tell the user the reason and the proposed fix, and run it again after they agree
- [ ] Show the summary

## 1. Ask where the library starts from

Ask one question and wait for the answer: **“어떤 자료로 시작할까요?”** — the bundled example, an empty library, or the user's own wiki folder. If the user names a wiki folder, resolve it to an absolute path and show it. Ask nothing else now except the shelf (step 2) and existing embeddings (step 3): the installer chooses the rest and reports it.

## 2. Find where the originals live

Do this only when the user starts from their own wiki. The shelf holds the originals the wiki was written from (PDFs, office files, scans), read-only. Without a shelf the library answers from wiki pages but cannot open an original.

1. Look before asking. Read a few wiki pages: `sources:` lines and links name the original files. Then look for those files on this machine and on network storage the machine already uses (`mount`, `df -h`, `/etc/fstab`, `docker volume ls`). Originals often live in more than one place: list every place you find, not only the first.
2. Ask one question with what you found: **“서가 원본은 어디에서 읽을까요?”** — a folder on this machine, network storage (an SMB or NFS share), or no shelf for now. Recommend the place where you found the originals and say how you found it.
3. Check that the library will reach it. The library runs in containers, so check from a container, not from the host shell:
   - A folder on this machine: `--shelf DIR`. On macOS and Windows, Docker runs in a virtual machine; a network share the host has mounted may not pass into it, so use a Docker volume instead.
   - Network storage: ask the user to create a Docker volume that mounts the share read-only with an account that can only read those folders, for example `docker volume create --driver local --opt type=cifs --opt device=//HOST/SHARE --opt o=ro,username=USER,password=...,vers=3.0 originals`. The password then stays in Docker's volume settings, readable by anyone who can run `docker volume inspect`; say so. Never write the password into the project, the wiki or a log yourself.
   - Test it: `docker run --rm -v VOLUME:/s:ro alpine ls /s` lists the folders, and a write is refused. Pass `--shelf-volume VOLUME`, and `--shelf-subpath DIR` when the originals are one folder inside the share.
4. More than one place: install with `--shelf none` and give each place a short name with `--shelf-add NAME=DIR` (a folder) or `--shelf-add-volume NAME=VOLUME[:SUBPATH]` (network storage), once for each. Each is read-only, and an original is then read as `shelf:NAME/PATH`. Nothing is written into those places, so a folder mirrored from another system stays as it is.
5. If nothing is reachable yet, install with `--shelf none`. A shelf can be added to the installed project at any time, and removed again, without a new project folder: `bin/install-project --shelf-add NAME=DIR PROJECT`, `--shelf-add-volume NAME=VOLUME[:SUBPATH]`, `--shelf-remove NAME`. The wiki, the database and the other choices stay; the library is restarted and indexes what came or went. A project installed with one unnamed shelf (`--shelf DIR`) gives it up first with `--shelf-remove unnamed` and adds it again by name; its originals are then `shelf:NAME/PATH` instead of `shelf:PATH`.

## 3. Find embeddings, an embedding server and a GPU that already exist

Do this only when the user starts from their own wiki. Semantic search finds pages that say the same thing in other words; it needs an embedding model, and one library keeps one model. The user may know nothing about embeddings, may already search these pages with another system, or may want a model of their own. Look first, then ask at most one question.

1. Look before asking. Every check here only reads; none needs more permission than the user already gave you.
   - **Vectors that already exist for these pages.** A table or file another search system fills from this wiki (a pgvector table, a vector database, a file beside the wiki): look at the wiki's own tooling and settings, `docker ps`, and the databases the user names. Note the model name, the number of dimensions, whether each document has a content hash, and the address of the server that embeds questions with that model.
   - **An embedding server that already runs.** `docker ps`, the listening ports, and `curl http://HOST:PORT/v1/models` on a candidate.
   - **A GPU.** `nvidia-smi -L` on Linux; on a Mac, Apple silicon has one. Seeing a GPU needs no permission. Installing or starting a server on it does, so propose it and let the user do it or agree to it; never install one yourself unasked.
2. Decide with what you found.
   - **Nothing found, or the user does not know.** Ask nothing. The installer chooses: EmbeddingGemma 2 in a container on this machine when it fits, and nothing leaves the machine.
   - **Vectors and their server exist.** Recommend keeping them, and say what you found: **“이미 만들어 둔 임베딩이 있습니다. 그대로 가져와 쓸까요?”** Install with `--embed-url` (that server) and `--embed-model` (that model's name), then import the vectors (below). Do not ask the user to change their model. Without the server, questions cannot be embedded with that model, so the vectors cannot be used: say so, and let the installer's default embed the pages.
   - **A GPU, and no server.** The default container runs on the CPU. For a wiki of thousands of pages, tell the user a server on the GPU is much faster and that [docs/embedding.md](docs/embedding.md) has the commands; install with the default now if they prefer.
   - **The user names a model or a server of their own.** Pass `--embed-url` and `--embed-model`. The server must answer `POST /v1/embeddings` over plain HTTP without a key; the text of every page and question is sent to it, so say where that server is.
3. Import existing vectors after step 5 has finished. Write a JSON Lines file with one line per page, `{"path": "WIKI_PATH.md", "hash": "SHA-256 of the file the vector was computed from", "vector": [...]}`, from the other system (if it keeps another kind of hash, write the SHA-256 of the current file only for pages whose own hash still matches). Then:

   ```bash
   PROJECT/.benedict/library import vectors --model NAME - < vectors.jsonl
   ```

   A vector is kept only when its hash is the current file's; the librarian embeds the pages that are left, and no page is embedded twice. Show the user the counts it prints (`imported`, and `skipped` with the reasons).

## 4. Check that Docker and jq work

Run `docker info --format '{{.ServerVersion}}'` and `jq --version`. If either fails, tell the user which one and stop. A permission error from Docker means the user must be in the `docker` group or start Docker Desktop. On Windows, run the installer inside WSL 2 (`wsl`), not in PowerShell or cmd.

## 5. Run the installer

From the Benedict checkout. `PROJECT` must already exist.

```bash
bin/install-project --start example PROJECT
bin/install-project --wiki WIKI --shelf DIR PROJECT
bin/install-project --wiki WIKI --shelf-volume VOLUME [--shelf-subpath DIR] PROJECT
```

The installer prints one line per step and takes care of these choices:

| Choice | Default | What the installer checks |
| --- | --- | --- |
| Memory limit | 1 GiB per container up to about 50,000 pages, 1 GiB more for each further 50,000, at most two thirds of Docker's memory | If initial indexing runs out of memory, it doubles the limit and tries again |
| Wiki access | — | Writes a test file as UID 10001, the account the library runs as |
| Database | SQLite in the project's data volume | — |
| Shelf | The answer from step 2; none if you pass no shelf option | Activation stops if `/shelf` cannot be read |
| Librarian | Started: rebuilds the index once a day | — |
| After a reboot | The library starts again by itself | — |
| Semantic search | On when a 2 GiB embedding server fits beside the library in two thirds of Docker's memory; off with PostgreSQL | Downloads the embedding model once (558 MB) and checks its SHA-256. The choices and their costs: [docs/embedding.md](docs/embedding.md) |

Pass an option only if the user asked for something else: `--memory SIZE`, `--database postgres --database-secret-file FILE`, `--autostart off`, `--librarian off`, `--semantic on|off`, `--embed-url http://HOST:PORT` (an embedding server that already runs, reachable from the containers; no embedder service is started), `--embed-model NAME` (its model, from step 3). On macOS, Docker runs containers in a virtual machine without the GPU, so the embedder container is slow for wikis of thousands of pages: when the summary shows semantic search on with the embedder container, tell the user that [docs/embedding.md](docs/embedding.md) explains turning it off or running the server on the host, and let them choose. If you want to relay progress yourself, add `--progress json`: standard output then carries one JSON event per step (`step`, `done`, `error` with a `reason`).

## 6. If the installer stops

It prints the step, the reason and the log path (`PROJECT/.benedict/install.log`). Tell the user all three in one message.

- **The library cannot write the wiki.** The installer prints the exact `setfacl` command. It gives UID 10001 read and write access to that folder only. Before proposing it, run `getent passwd 10001`: if an account is printed, that person could also edit the wiki, so say so. No output (exit status 2) means no account uses that UID. Run the command only after the user agrees, then run the installer again with the same options. Run in a terminal, the installer asks this itself.
- **Docker cannot give enough memory.** The installer warns when the recommended limit is larger than two thirds of Docker's memory. Tell the user they can raise Docker Desktop's memory or use a machine with more memory.
- **The bundled skill page was edited.** An upgrade replaces `entities/skill_benedict-library.md` when it is the page an earlier version wrote. If someone changed it, the installer stops. Ask the user before moving their version to another name (for example `entities/skill_benedict-library.local.md`), then run the installer again.
- **Anything else.** Show the reason line and the last lines of the log. Do not change files or permissions without the user's agreement.

To retry, run the installer again with the same options. Once step 5 has written `PROJECT/.benedict/profile.json`, `bin/install-project PROJECT` with no options also retries with the same choices. Semantic search can be turned on or off later with `bin/install-project --semantic on|off PROJECT`; a run with the image that last indexed the project keeps the index instead of indexing the wiki again. Shelves can be added and removed the same way (step 2). To change another choice after that, choose a new project folder.

## 7. Show the summary

When the room service starts, the search room loads the index into memory (about 12 seconds for 31,000 documents); a search in that time fails with `still loading the index` and works when repeated. The summary lists where the library started from, the number of indexed documents, the memory limit and why, the database, the librarian and what happens after a reboot, with the options that change each of them. Show it to the user as it is. Then run `PROJECT/.benedict/library room ping` and report the result.

## Upgrading an installed library

Use this section instead of steps 1 to 5 when the user asks to update or upgrade Benedict and `PROJECT/.benedict/profile.json` already exists. Ask nothing.

From the Benedict checkout:

```bash
git fetch --tags
git checkout "$(git describe --tags --abbrev=0 origin/main)"
bin/install-project PROJECT
```

At a release tag the installer downloads that release's image (it builds only when the image is not available, and says so); it starts the room and the librarian again from it and indexes the wiki again when the image changed (it records the image in `PROJECT/.benedict/indexed-image`). The profile, the wiki, the shelf and the data volume stay as they are, so the choices made at installation are kept. Do not pass `--start` or `--wiki`. If the librarian was turned off at installation, pass `--librarian off` again; without it the installer starts the librarian.

On a small server, build the image on another machine from the same commit (`docker build -t benedict-library .`), move it to the server with `docker save` and `docker load`, and run `bin/install-project --image benedict-library PROJECT` there; the server then does not compile.

Do not rebuild or restart the containers with `docker compose` yourself: that can leave the librarian on the old version. If the installer stops, follow step 6. Afterwards do step 7, and read the [changelog](CHANGELOG.md) for anything a version asks you to do by hand.

## EXECUTE NOW

Start with step 1. For an installed library that the user wants updated, go to “Upgrading an installed library” instead.
