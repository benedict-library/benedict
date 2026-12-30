# The gate: let agents in other containers use the library

A library runs in its own container. Agents that work in other containers (for example one container per
person) cannot run `.benedict/library`, because that needs Docker on the host. The gate gives them a narrow
entrance: **search, read and the list of shelf families**, and **saving for a caller the owner granted it**, only with a
**pass** the library's owner issued, or with the agent's **own key** (or a being its verifier proves).
`benedict families` through the gate gives the names of the shelf originals that are versions or formats of one
document, so a file explorer in the agent's container can fold each family into one line. Results are masked and
recorded exactly as on the command line. Other commands, `--config`, `--web` and unknown options are refused, and
a request without a valid pass or signature is refused before anything else is read.

A central library reading this one hands it the question's vector as `search --vector MODEL:HEX` (the model's name,
a colon, the vector's little-endian f32 bytes in hex), so the question is embedded once for every library it reads.
This library uses it only when its own model made it and its length matches its vectors; otherwise it embeds the
question itself.

The gate opens inside the library's `room` container, so a library stays one container. It is closed unless
you name an address.

## 1. Open the gate

Name the address in the `room` service of the project's profile, then recreate the room. From the Benedict
checkout, with the project you installed:

```bash
profile=~/projects/notes/.benedict/profile.json
jq '.services.room.environment.LIBRARY_GATE = "0.0.0.0:8740"' "$profile" > "$profile.new" && mv "$profile.new" "$profile"
PROJECT=$(jq -r .name "$profile")
LIBRARY_IMAGE=$PROJECT-library docker compose -p "$PROJECT" -f compose.yaml -f "$profile" up -d --no-build room
```

Later runs of `bin/install-project` keep the profile, so the gate stays open. To close it, delete the line
(`jq 'del(.services.room.environment.LIBRARY_GATE)'`) and recreate the room the same way.

If the address cannot be opened (for example the port is taken), the room keeps serving and tries again every five
seconds; `docker logs "$PROJECT-room-1"` says why.

## 2. Issue a pass to each caller

A caller shows a pass, or proves itself with its own key (below). Issue one pass per caller (an agent's container, a central library, a person), so you can take
one back without touching the others, and the library's records name that caller (`benedict activity`):

```bash
docker exec "$PROJECT-room-1" benedict gate pass add central     # Docker installation
benedict gate pass add central                                   # without Docker, in the library's settings
```

It prints `{"pass":"central","token":"…"}` once. A pass issued with `--save` (`benedict gate pass add central --save`) may
also save: `{"cmd":"save","args":["--query","ferry","When does the ferry leave?","At dawn."],"token":…}` keeps that
question and answer as a record in this library, and the record names the pass. A save takes `--query`, `--refs`, a
question and an answer; other passes, and every pass while the gate is limited, are refused. The same grant lets a
caller work in this library's reading room: `{"cmd":"work","args":["open","When does the ferry leave?","the owner asked"],…}`,
then `note ID JUDGMENT [SOURCE]`, `show ID` and `list`, with no option. A source stays text: the gate never reads it as a
file of this computer, and `work ran` and `work condition` are refused. On the caller's side `benedict work … --library
harbor` goes to harbor's gate when its registry row names one. Meeting rooms go the same way: `task open NAME`, `list TASK`, `get TASK KEY [--lines A-B]`, `put TASK SLOT VALUE` and
`add TASK KEY VALUE`, the value as the last word (it may hold several lines); `benedict task … --library harbor` reads the
value from standard input or a file on the caller's side and sends it so. The library keeps only the token's SHA-256 (in `gate-passes` beside
its registry), so copy the token now. `benedict gate pass list` shows the names, and `benedict gate pass remove central`
takes the pass back; the next request with it is refused.

### Or let each agent prove itself with its own key

An agent whose registry row names the gate and holds no pass needs nothing issued: the first time it calls, `benedict`
makes a key for it under its name (`LIBRARY_AGENT`, else the computer's name) in the account's Benedict folder
(`~/.config/benedict/keys/NAME.pk8`, readable by its owner only). For each request it asks the gate for a challenge
(`{"cmd":"nonce"}`, good once for a minute) and signs the challenge with the command and its arguments; the request
carries `"signed": {"name", "public", "nonce", "signature"}`.

The gate keeps each name with its public key in `gate-beings` beside its registry. A name it does not keep yet is kept
with its key on the first call **from the gate's own computer**; from other computers only after the owner opens it:

```bash
benedict gate keys open      # new names from any computer
benedict gate keys close     # new names from this computer only (the default)
benedict gate keys list      # the names kept, and which computers new names may come from
benedict gate keys remove NAME
```

To keep a known resident on another computer without opening new names, run `benedict gate key` on its computer (with
its `LIBRARY_AGENT`), which prints `{"name","public"}`, and keep that key at the gate:
`benedict gate keys add NAME PUBLIC`.

A relay you write in front of a library on another computer may give no challenge. The request then carries the caller's
name alone (`"agent"`), which the relay may pass on as `LIBRARY_AGENT`. It is a name, not a proof.

Calls from the gate's own computer are told by their address, so behind a reverse proxy or an SSH tunnel every call looks
local. There, and wherever other people's programs run on that computer, set `LIBRARY_GATE_KEYS=kept` in the library's
settings: only names already kept come in, and the owner adds each one. `LIBRARY_GATE_KEYS=off` takes no agent's own key.

A pass or a kept key reads every library the gate's registry names (`--library KEY`), also ones the library does not read
itself. Give the gate a registry that names only what its callers may read.

A kept name with another key, a signature by another key, a signature moved to another command, and a challenge used
or never given are refused. A being proven by its key searches and reads; it saves only after the owner lets it (`benedict gate keys save NAME`), as a pass issued with `--save` does.

## 3. Put the library on the agents' network

The gate listens on port 8740 inside Docker and publishes nothing on the host. Connect the library's container to
the network the agent containers already use, under a name they can reach:

```bash
docker network connect --alias notes-library AGENTS_NETWORK "$PROJECT-room-1"
```

Every container on that network can then search and read this library. Use a separate network when only
some containers may.

## 4. Give the agents the client and the instruction

The client is the `benedict` program itself: it needs no Docker, database or other runtime in the agent container.
Copy the binary for that container's system into it, for example to `~/.local/bin/benedict` (a release binary, or
`docker cp "$PROJECT-room-1":/usr/local/bin/benedict .` when the container's system matches the image's), with a
registry that names only the gate:

```json
{"version":1,"libraries":{"notes":{"name":"Notes library","gate":"notes-library:8740","token":"PASS"}}}
```

`PASS` is the token the owner issued to that caller. Keep this registry readable only by the caller.

Set `LIBRARY_CONFIG` to that file in the agent's environment. Then:

```bash
benedict search --library notes "refund window"
benedict search --library notes --text "refund window"
benedict read --library notes entities/refund.md
benedict read --library notes --pages 1-3 shelf:report.pdf
```

`--text` prints one line per hit, for a person or a shell pipe; without it the reply is JSON. A reader that closes the
pipe early (`| head`) ends the command quietly.

Add a short instruction to the agent's global instructions (for Codex `~/.codex/AGENTS.md`):

```markdown
## Library
When a task depends on project knowledge, search the library first with `benedict search --library notes --text "..."`,
read the original with `benedict read --library notes PATH`, and say which original your answer rests on.
```

An agent that supports prompt hooks can be reminded on every request; for Codex, a `UserPromptSubmit` hook
that prints the same line works. Hooks only remind; the instruction is what the agent follows.

A library that runs without Docker can open the same gate with `benedict gate --listen HOST:PORT`. A shared library
(`LIBRARY_SHARED=1`, set by `install.sh --shared`) opens it inside its sandbox.

## 5. Let the central library read it

A central library reads a library in another container through that library's gate. Give the other library a
registry row that names its gate and has no `wiki_root`, and list it in the central library's `reads`:

```json
{"version":1,"libraries":{
  "main":{"name":"Main library","wiki_root":"wiki","central":true,"reads":["harbor"]},
  "harbor":{"name":"Harbor library","gate":"harbor-library:8740","token":"PASS"}}}
```

A search of the central library then adds that library's top three hits under `near`, and `search --library harbor`
and `read --library harbor PATH` go to its gate. The library behind the gate keeps its pages, index and records in its
own container and does not read the central library. When a gate gives no sign of life for about a
minute, or no answer within `LIBRARY_GATE_TIMEOUT` (whole seconds) where that is set, `near` says so for that library and
the central hits come back as usual.
The central library's container must reach the address: put both on one network (step 3), or publish the gate's port on
a host address that only the central library's host can reach.

A record kept in the central library may cite an original of a library it reads: `benedict save --refs harbor:entities/ferry.md ...`
reads that page through the gate before keeping the record, and a later reader opens it with `read --library harbor PATH`.
Nothing is written in the library behind the gate by that. To keep a record in the library behind the gate instead,
`benedict save --library harbor QUESTION ANSWER` sends it through the gate, which takes it only from a pass issued with
`--save` (or a being the verifier lets save, step 6).

## 6. Commands the operator adds, and beings proven by an outside verifier

The operator can open more commands at the gate, each answered by an add-on program `benedict-NAME` (docs/agent-usage.md):

```bash
LIBRARY_GATE_COMMANDS='notes=list,show'
```

`{"cmd":"notes","args":["list", …]}` then runs `benedict notes list …` as the caller (LIBRARY_AGENT), also while the
gate is limited. Only the first words named pass, and no option does; another library sends one with
`benedict gate send KEY notes list`.

A gate can also let in a request that proves a being instead of showing a pass, when the operator names an outside
verifier for it. The gate itself keeps no list of beings and checks no signature: it writes the request on the
verifier's standard input and acts on one JSON answer.

```bash
LIBRARY_GATE_VERIFY_CMD='/path/to/your-verifier'
```

- A request carrying `"being"` or `"lease"` goes to the verifier. `{"caller": "being:NAME"}` lets it run as that
  being (the records name the caller so); `{"caller": …, "lease": L}` also puts L beside the command's answer;
  `{"error": E}` refuses it.
- The being searches and reads this library: its search shows this library's hits only, not the libraries it reads, the
  notes of the reading room, saved answers or a side step. What else it may do is the verifier's answer too, under `"may"`:
  `{"caller": "being:NAME", "may": {"save": true, "tasks": "guest-"}}` lets it save a question and its answer, citing
  this library only, and list, read and put values in the meeting-room tasks whose names start with `guest-`. It opens
  no task itself; the library does (`benedict task add guest-ferry FILE`). An empty prefix opens no room.
- The reading room, the librarian, the shelf families, commands the operator adds and other libraries
  (`--library`) stay closed to such a being. The gate keeps no list of what it may do.
- `{"cmd":"challenge"|"memory"|"alarm"|"who", …}` is the verifier's to answer: `{"reply": X}` goes back as it is. Name
  more such commands with `LIBRARY_GATE_VERIFY_COMMANDS='WORD,WORD'`; the gate's own commands stay the gate's.
- Without a verifier the gate takes passes and agents' own keys only. `benedict gate pass close` closes the passes; the
  agents' own keys stay until `LIBRARY_GATE_KEYS=off`, and with both only the verifier's way is left.
  `benedict gate pass reopen` lets passes back for search, read and the commands the gate adds, and
  `benedict gate pass open` for everything they were issued for.

A library that calls another library's gate can prove a being the same way: a signer the operator names
(`LIBRARY_GATE_SIGN_CMD`) reads `{"library","cmd","args"}` on its standard input for each request and prints one JSON
object of fields to add to it; with no signer, or an empty answer, the library shows its pass.
