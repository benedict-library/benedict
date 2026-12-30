# Move a library to another computer

Everything a library knows is in its folder: the registry (`library.json`), the wiki, the records and the index (`library.sqlite3`), your settings (`settings.env`) and the names its gate keeps. Moving it is: stop it, copy the folder, install Benedict on the new computer with that folder, and give the readers a way to it. A wiki of 1,300 documents with 17,800 vectors and 62,000 records was away for 26 seconds this way, and nothing was embedded again.

This page is for a library installed with `install.sh` on Linux or macOS. `NAME` is the library's name (`--name`) and `DIR` its folder (default `~/.local/share/benedict/NAME`). A library called `library` has services without the name: `benedict-room`, `benedict-librarian`.

## 1. Find what points at it

This takes longer than the move. Write down:

- **Places outside the folder:** `grep '"/' DIR/library.json` shows the wiki or shelves that stand elsewhere. They must be on the new computer too, or reachable from it.
- **Libraries that read it:** every `library.json` whose `gate` is this library's address (`LIBRARY_GATE` in `DIR/settings.env`).
- **Libraries it reads:** the rows with a `gate` in its own `library.json`. The addresses may differ from the new computer.
- **Your own scripts:** backups, timers and programs that name `DIR`.

## 2. Stop it and copy the folder

Two rooms must not write two copies, so stop the librarian and the room first, also for the next login.

```bash
systemctl --user disable --now benedict-librarian-NAME benedict-room-NAME   # macOS: launchctl unload -w ~/Library/LaunchAgents/library.benedict.*.NAME.plist
rsync -a --exclude=rooms.sock DIR/ NEW:DIR/
```

To rehearse while the library still runs, copy the folder without `library.sqlite3*` and take the database with SQLite's own backup (`sqlite3 DIR/library.sqlite3 ".backup copy.sqlite3"`); copying the file of a running library can give a broken one.

## 3. Install it on the new computer

1. In the copied `library.json`, change the paths and gate addresses that differ here. In `settings.env`, change `LIBRARY_GATE` and an embedding server of your own.
2. Run the installer with the folder; it keeps the library that is there:

   ```bash
   curl -fsSL https://raw.githubusercontent.com/benedict-library/benedict/main/install.sh | sh -s -- --name NAME --library DIR
   ```

3. Index once. The index names the folder it was made from, so until then a search may answer `index does not match selected library; rebuild index`:

   ```bash
   . ~/.config/benedict/NAME.env   # ~/.config/benedict/env for the library without a name
   benedict index
   ```

Vectors stay as long as the embedding model is the same (`LIBRARY_EMBED_MODEL`); with another model the librarian makes them again in the background.

## 4. Give the readers a way to it

- **Do not open the gate wider than it was.** An address on the local network is open to everyone the firewall lets in, and the new computer's firewall may let in more than the old one's.
- **An SSH tunnel keeps the old address.** Let the gate listen on the new computer only (`LIBRARY_GATE=127.0.0.1:PORT`), and run this on the old computer as a service that starts again by itself:

  ```bash
  ssh -N -o ExitOnForwardFailure=yes -o ServerAliveInterval=15 -L OLD_ADDRESS:PORT:127.0.0.1:PORT NEW
  ```

  The readers change nothing and still show their pass or key. Every call through a tunnel looks local to the gate, so set `LIBRARY_GATE_KEYS=kept` ([the gate](gate.md)).
- **A library it reads with its own key** knows the old computer's key. Run `benedict gate key` on the new computer with this library's `LIBRARY_AGENT`, and `benedict gate keys add NAME PUBLIC` at the library it reads.

## 5. Check, then retire the old copy

- Ask both the same five questions, before and after: the same documents should come in the same order.
- Ask once from every reader you wrote down in step 1, and run your backup once.
- Keep the old folder until you trust the new one. Then `install.sh --uninstall --name NAME --library DIR` removes the old services; the folder stays until you delete it.

**Going back:** stop the library on the new computer, end the tunnel and start the old services again (`systemctl --user enable --now …`, `launchctl load -w …`). What was saved on the new computer in between is only there; copy the folder back the same way to keep it.
