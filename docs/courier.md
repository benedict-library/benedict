# The courier

Searching, reading, meeting and filing happen inside a library. Real work also needs tools outside it: build, test,
git, a program, a remote host. The courier is the one door for that work. An agent hands it the command and the reason;
the courier runs it, keeps the whole output in a file, shows the agent only what it needs and writes one ledger line.

```bash
cargo build --locked --release --manifest-path courier/Cargo.toml
courier/target/release/courier --why "run the tests before the merge" -- 'cargo test --locked'
```

## Return a result to the requesting room

The courier runs on a trusted Unix host. Give the host an executable entry point for the assigned library. For the example below, `library-cli` is a host script on PATH with `exec docker compose -p benedict-demo run --rm -T library "$@"` after its shebang. Use the same Compose project, files and storage settings used for installation. The room containers need neither a host shell nor a Docker socket.

In the reading room, dispatch a question and take the returned numeric ID:

```sh
library-cli room dispatch --library main --room reading --question "What size is the release artifact?"
```

On the host, choose a command whose output the requesting library is allowed to receive, a **new** receipt path in a private directory, and the ID from that room. The following example assumes an existing artifact and request ID 7:

```sh
umask 077
receipt_dir=$(mktemp -d)
courier/target/release/courier handoff library-cli main 7 "$receipt_dir/size.json" -- 'wc -c < release.tar'
library-cli room responses --library main --id 7
```

The host supplies the executable command. The question stored by the room is used only as its reason. The courier returns the exit status and bounded output to the same library and room through the assigned entry point, including on command failure. It keeps full logs on the host. Use `room dispatch --room meeting` for a meeting. Its participants can also see the reply in `room open --id ID`.

If the command finished but the library was unavailable during delivery, run `courier deliver library-cli "$receipt_dir/size.json"` from the host. This rechecks the original request and sends the saved result without repeating the external command. After a successful delivery, a repeated delivery of that receipt returns the existing result. An incomplete receipt after a host crash requires checking the external action and host ledger before choosing whether to rerun it.

## What it does

- **Reason with the command.** `--why` is required; a run without one is refused (exit 2). The reason goes to the
  ledger with the command, so the record of why the agent left the library is the run itself.
- **Short output in full, long output cut with a note.** Up to `COURIER_SHOW` characters (default 3000) are shown as
  they are. Longer output shows head lines (up to 20, within a third of the limit) and tail lines (up to 40, within the
  rest) and one line naming the hidden range and the file that holds everything
  (`… 140 lines hidden (lines 21-160 of <file>) — --show all prints every line`), so what the agent reads stays near
  the limit however few or long the lines are. Nothing is cut silently. Read the hidden part from that file, or run
  again with `--show N` (characters) or `--show all` when the whole output is what the work needs.
- **Standard input passes through.** What is piped to the courier reaches the command, as it would without the
  courier (`courier --why … -- 'ssh host "cat > f"' < local`).
- **Same exit code.** The command's exit code is the courier's. The courier sets no time limit: a command runs to
  its end, and a wrapper that measures how long commands take may limit it (`courier --why … -- 'capped …'`). `--timeout`
  of earlier versions is accepted and limits nothing.
- **Ledger.** `ledger.jsonl` in the state folder: time, reason, command (first 300 characters), exit code, time,
  output and shown sizes, the full-output file, and whether the deny list and sandbox were set. Refusals are there too.
- **Secret values are not kept.** A value named by a header (`Authorization: token …`), a name (`API_KEY=…`), a flag
  (`--token …`) or its issuer's prefix is written as `[비밀값]` in the ledger, the output file, the search before the
  run and the record the library keeps. The command runs, and the agent sees its output, as they are. A secret that
  nothing names is not recognised, and neither is a value that is only letters (except in `…PASSWORD=`) or begins with
  `/`, so pass secrets by file or variable name where the program allows it.

## File work

Writing and editing files go through the same door, so the reason travels with the change and the agent reads one line
back instead of the file:

    courier --why "add the note" --write notes/today.md <<'END'
    new content
    END
    courier --why "fix the limit" --edit src/limits.py <<'END'
    <<<<<<< old
    LIMIT = 10
    =======
    LIMIT = 20
    >>>>>>> new
    END

`--write` refuses an existing file unless `--replace` is given. `--edit` takes one or more blocks and changes nothing
unless every old text appears exactly once. When `COURIER_SANDBOX` is set, direct file operations are refused before opening the target. Use a command inside the configured sandbox for file changes. The deny list is checked against `write <path>` / `edit <path>` too.

## Settings

| Variable | Default | Meaning |
|---|---|---|
| `COURIER_HOME` | `~/.local/state/library/courier` | State folder: `ledger.jsonl` and `runs/` (files mode 600). |
| `COURIER_SHOW` | `3000` | Characters shown in full before cutting. |
| `COURIER_DENY` | not set | Deny file: one rule per line, `name: regex` (case-insensitive); `#` lines are comments. A file that cannot be read or a rule that does not compile is a failure, not an open door. |
| `COURIER_SANDBOX` | not set | Command prefix every run goes through, e.g. a container exec or a sandbox tool. The footer says `sandbox on` or `sandbox not set`. |
| `COURIER_LIBRARY` | not set | The library's entry command (e.g. `benedict`). Each run is kept on the session's work through it; see below. |
| `COURIER_WORK` | not set | A work ID: runs are kept on that work instead of the session's. |
| `COURIER_RECALL_SECONDS` | `5` | How long to wait for earlier runs before a run (below); `0` turns the search off. |

What the environment leaves unset of `COURIER_DENY`, `COURIER_SANDBOX` and `COURIER_SHOW` is read from the settings
file `~/.config/benedict/courier.env` (`$XDG_CONFIG_HOME/benedict/courier.env` when that is set): one `NAME=value` per
line, `export`, quotes and a leading `~/` allowed, `#` lines are comments. An agent's shell often reads no login file,
so the courier reads this file itself. `install.sh` writes it the first time with `COURIER_DENY` pointing at
`courier.deny` beside it, a list for common accidents; after that both files are yours and a new install keeps them.

Your own rules and prefixes belong in your own files, outside this repository.

## Keep runs on the work

A session's searches and reads already pile into its work. The results of real work (a test run, a count, a diff)
happen outside the library, so without help only the judgments written by hand reach the work, and the next session
cannot see what they rest on. Set `COURIER_LIBRARY` to the library's entry command and each run, and each
`--write`/`--edit`, is handed to `benedict work ran`: the reason, the command, the exit code, the head of what was
shown and the path of the run file are noted on the session's work (on `COURIER_WORK` when that names one). The
session is the one the entry gives (`LIBRARY_SESSION`, or what the host's entry sets for the agent's conversation).

The footer says where it went (` · work 42`) or why it did not (` · work not kept: …`); the entry has 15 seconds.
The run's output and exit code are the same either way. A command that is itself a call of the entry is not handed
over: the library keeps its own record of searches and reads.

## Earlier runs before a run

With `COURIER_LIBRARY` set, the courier first searches the library with the run's reason and command and shows, on
standard error, up to three earlier runs that works kept (`work ran`): the work, who ran it and when, the command and
the line that opens that work (`benedict work show ID`). The agent decides whether one is the same job and takes it up
from there. A search that takes longer than `COURIER_RECALL_SECONDS` (default 5, the median search time in our courier
ledger) or fails is skipped (`earlier runs skipped: …`) and the run goes on unchanged. A search that went by words only
ends with 1 and still prints its earlier runs; they are shown. A call of the library itself is not searched for.

## Security: a deny list is not a boundary

A deny list catches accidents (`rm -rf`, a forced push). It does not stop someone who wants past it: encodings,
indirection and another interpreter (`python3 -c …`) get around any pattern list. A study of 1,709 real agent deny
lists found 69–98.6% of them bypassable ([arXiv 2606.15549](https://arxiv.org/abs/2606.15549)). The boundary is
isolation: run the courier, or set `COURIER_SANDBOX` so that every command runs, inside a container or sandbox with only
the files and network the work needs, and keep credentials out of it.

## Why output is cut this way

Silent truncation makes agents act on half a result. Showing the head and tail, saying what was hidden and keeping the
full output behind a path is the common practice for agent tools (head-and-tail preview plus a file the agent can
read further). In one comparison of twelve everyday jobs the courier cut what the agent had to read from 59,402 to
17,117 characters with the same exit codes.

Run the Unix CLI tests with `cargo test --locked --manifest-path courier/Cargo.toml`. To check delivery using the actual Rust room service, build both executables and run from the checkout root:

```sh
cargo build --locked --manifest-path core/Cargo.toml
cargo build --locked --manifest-path courier/Cargo.toml
bash courier/tests/handoff.sh "$PWD/core/target/debug/benedict" "$PWD/courier/target/debug/courier"
```
