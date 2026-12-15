# Hooks: earlier work arrives with the request

An agent searches its library when it thinks of it. A hook does it at every request: the agent's program runs
`benedict hook`, and what the library already holds for the request is added to the conversation.

- At the start of a conversation: the library itself, as one text that is the same to the letter until a document
  changes, so the model's provider reads it once and reuses that reading (cache-augmented generation). A library of up
  to 10,000 characters, the most Claude Code takes from a hook, is there whole; a larger one as the list of its
  documents. After a compaction it is there again. `benedict bundle --chars N` prints a longer one for a program that
  takes the start of its conversation from a file.
- Saved answers: first the one to the same question, then answers that share words with it, with their sources.
- Pages: the first three a search of your library finds, and the sentences nearest the request with their line numbers,
  chosen across the twenty pages it ranks highest.

The answer is often in a page the request's words do not lead to. For that the agent has
`benedict find "word|word" --in "question"`: the question brings up to a hundred documents, and the words are found in
all of them at once, with their lines. The next words narrow it down, without reading page by page (the second step of
[DR-DCI](https://arxiv.org/abs/2606.14885)).

The hook only adds text. It never stops a request or changes a file, and it sends nothing itself: it asks your library's
room on this machine (and its embedding server when you set one, as a search does). What it adds becomes part of the
conversation, so it goes with it to the model your agent's program uses (Anthropic for Claude Code, OpenAI for Codex),
as a file the agent reads does. The plugin gives it three seconds:
in a library of 42,500 pages 28 of 30 requests took 0.4 to 1.0 seconds, and a slower one goes on without the text. Personal data is masked as in a
search. Its look is not recorded, so `benedict activity` goes on counting what agents did.

## Claude Code and Codex

On Linux and macOS the [one-line installer](../README.md) adds the Benedict plugin to Claude Code and Codex when it finds
them, with their own plugin commands; `--no-hooks` leaves them alone, and a plugin that is already there stays as you set
it. `--uninstall` takes it out with the programs. The installer starts the room; with `--no-autostart` start it yourself (`benedict room serve`).

Codex runs a hook only after you reviewed it: type `/hooks` in Codex and trust the two Benedict hooks.

By hand in Claude Code (2.1.275 or later takes it in one step):

```text
/plugin install benedict --marketplace benedict-library/benedict
```

By hand for Codex:

```bash
codex plugin marketplace add benedict-library/benedict
codex plugin add benedict@benedict
```

The plugin also carries the [library skill](skills/benedict-library/SKILL.md). Turn it off with
`/plugin disable benedict@benedict`, or in Codex in `/hooks`. It runs `sh`, so it works on Linux, macOS and Windows with Git Bash.

## What the agent sees

```text
What Example library holds for this request:
- Answered before, the same question: When can a fictional product be returned?
  Within 14 days.
  Sources: entities/refund.md
- entities/refund.md — Synthetic refund policy
  2: Unused fictional products may be returned within 14 days.
benedict read PATH opens an original, benedict search "WORDS" searches with other words, benedict find "WORD|WORD" --in "QUESTION" looks inside up to a hundred related documents at once, and benedict save keeps a decision for the next session.
```

`LIBRARY_LANG=ko` writes it in Korean. When the room is not running the text says so and names the command that
starts it. Without a library on the machine nothing is added.

## Another program

`benedict hook` reads the hook's JSON on standard input (`hook_event_name`, and `prompt` or `source`) and prints
`hookSpecificOutput.additionalContext`, or nothing. It always ends with 0.
