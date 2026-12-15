# The gate: let agents in other containers use the library

A library runs in its own container. Agents that work in other containers (for example one container per
person) cannot run `.benedict/library`, because that needs Docker on the host. The gate gives them a narrow
entrance: **search, read and the list of shelf families only**, and only with a **pass** the library's owner issued.
`benedict families` through the gate gives the names of the shelf originals that are versions or formats of one
document, so a file explorer in the agent's container can fold each family into one line. Results are masked and
recorded exactly as on the command line. Other commands, `--config`, `--web` and unknown options are refused, and
a request without a valid pass is refused before anything else is read.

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

Every caller shows a pass. Issue one per caller (an agent's container, a central library, a person), so you can take
one back without touching the others, and the library's records name that caller (`benedict activity`):

```bash
docker exec "$PROJECT-room-1" benedict gate pass add central     # Docker installation
benedict gate pass add central                                   # without Docker, in the library's settings
```

It prints `{"pass":"central","token":"…"}` once. The library keeps only the token's SHA-256 (in `gate-passes` beside
its registry), so copy the token now. `benedict gate pass list` shows the names, and `benedict gate pass remove central`
takes the pass back; the next request with it is refused.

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
own container and does not read the central library. When a gate does not answer within ten seconds
(`LIBRARY_GATE_TIMEOUT`, whole seconds), `near` says so for that library and the central hits come back as usual.
The central library's container must reach the address: put both on one network (step 3), or publish the gate's port on
a host address that only the central library's host can reach.

A record kept in the central library may cite an original of a library it reads: `benedict save --refs harbor:entities/ferry.md ...`
reads that page through the gate before keeping the record, and a later reader opens it with `read --library harbor PATH`.
Nothing is written in the library behind the gate.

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
- `{"cmd":"challenge"|"memory"|"alarm"|"who", …}` is the verifier's to answer: `{"reply": X}` goes back as it is.
- Without a verifier the gate takes passes only. `benedict gate pass close` leaves only the verifier's way;
  `benedict gate pass reopen` lets passes back for search, read and the commands the gate adds.

A library that calls another library's gate can prove a being the same way: a signer the operator names
(`LIBRARY_GATE_SIGN_CMD`) reads `{"library","cmd","args"}` on its standard input for each request and prints one JSON
object of fields to add to it; with no signer, or an empty answer, the library shows its pass.
