# Sharing a library

`benedict share` puts a library's documents in a private git repository, for someone else's library to read. It needs git
and a repository of its own that is empty and private, on GitHub or another git server.

## What is shared

Choose it the first time. It is remembered for that repository, and nothing is sent before it is chosen.

| `--scope` | What goes |
|---|---|
| `wiki` | the pages the library made (`wiki/`): articles, saved answers, skills. They may quote the originals. |
| `wiki+shelf` | those and the text originals of the shelf (`shelf/`, md and txt) |

Other originals such as PDF files stay, and so do those `LIBRARY_SHELF_PRIVATE` keeps by name only; the answer counts them
as `originals_left` (not for a shelf that is a git project). The pattern is read from the shell or the library's
`settings.env`, and `kept_by_name` in the answer shows it: `null` means that no original is kept by name. A library this one
follows is not shared again. Records of the reading and meeting rooms are never shared.

## Share

```bash
benedict share --check --scope wiki https://github.com/OWNER/NAME.git   # what would go and what would stay; sends nothing
benedict share --scope wiki https://github.com/OWNER/NAME.git           # share
benedict share https://github.com/OWNER/NAME.git                        # share again after the library changed
```

Give `--library KEY` for a library other than the central one. The exit code is 0 when everything went, 1 when some
documents were held and the rest went, and 2 when nothing was sent.

## What stays

- A document with a secret value (password, API key, token, private key) or personal data (phone number, email address,
  resident number, a person's name beside a title and the like) is held before git sees it. `held` names the document, the
  reason and the lines, not the value. One that was shared before stays in the repository as it was last sent.
- Take the value out and share again. When the owner has looked and wants it shared as it is, use `--allow PATH`, with the
  path as `held` shows it. It is held again when its text changes. An agent asks the owner before it uses `--allow`.
- The check knows a value by its shape or by the words before it, and personal data mostly as it is written in Korean
  documents. A password of plain words, one far from its label (a table with the label in its head) or a phone number of
  another country can pass, so look at what the library holds before the first share.
- A repository that anyone can read is refused, and so is one whose server does not say. This is asked each time.
- A repository with commits this library did not make is refused.

## Read it in another library

```bash
benedict shelf follow ideas https://github.com/OWNER/NAME.git
```

The documents are found at once as `shelf:ideas/...`. The library keeps a copy of its own, and its librarian brings the copy
up to date in each scheduled cycle (`steps.follow`): new documents come and removed ones go. A repository that does not
answer leaves what came before and is asked again in the next cycle. Nothing is written back. git needs read access to the
repository; a read-only deploy key is enough. `benedict shelf remove ideas` stops it and deletes the copy.

A library in Docker, or one older than 0.7.0, follows a repository with the intake command instead
([portability](portability.md)).

## Stop sharing

Remove the reader from the repository, or delete the repository. A document you delete leaves the repository's files at the
next share and stays in its history. What a reader already has stays with them, so change a secret that ever got out.
