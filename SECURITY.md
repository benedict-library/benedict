# Security

library keeps what a team knows and decides who may read which library, so please report security problems privately:
use the repository's private vulnerability reporting (Security > Report a vulnerability) rather than a public issue.
Include the version, the part (registry, filing cabinet, ...), what you did and what happened.

What is open where, and the limits we know of, are listed in [the portability guide](docs/portability.md) and [the scope audit](docs/scope-audit.md).

## Who can reach a library

- **A library one person uses alone** has no boundary beyond the account: any program running as that account can
  read it, and the registry's `reads` only chooses what a search looks at. That is enough when nobody else runs
  programs as that account.
- **A library others use** must not share the owner's account with them. Install it with `--shared` (`-Shared` on
  Windows): its room and gate run in the operating system's sandbox (bubblewrap, `sandbox-exec`, or a low-integrity
  process in a job object), may write only the library's folder, and cannot read the account's other libraries
  listed in `~/.config/benedict/libraries`. Run a guest's agent the same way with `benedict sandbox -- AGENT`.
  When the sandbox cannot be set up, Benedict stops instead of running without it.
- **The gate** answers only search and read, and only for a caller that shows a pass the owner issued
  (`benedict gate pass add NAME`); the library keeps a hash of each pass, and `benedict gate pass remove NAME` takes
  it back at once. A gate on a port other machines can reach should still sit behind your network's own controls.
- On Windows the sandbox labels the library's folder low integrity so the room may write it, and the account's other
  library folders "no read up", so low-integrity programs cannot read them.
