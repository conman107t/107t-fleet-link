# Changes from Hardpoint

107T Fleet Link is a fork of [Hardpoint](https://github.com/SpyIncognito/cic-hardpoint) by Spy
Incognito Games, licensed under the Apache License, Version 2.0. Section 4(b) of that licence asks
that modified files carry a notice saying they were changed. This file lists every change made in
this fork, newest first, alongside the per-file notices.

## Unreleased

- `crates/fleet-command-relay`: tests that a token from the website's signer verifies, and that a
  session saved by the website reads back in the same shape.
- `docs/fleet-link/DESIGN.md`: storage is one `fleet_sessions` table with the session state as JSON.
- `crates/fleet-command-relay/`: new. The Fleet Command relay core: tokens, sessions, cards,
  the shared layout, renewal, the nightly clear, and end-to-end security tests.
- `Cargo.toml`: the new crate added to the workspace members; `Cargo.lock` updated to match.
- `docs/fleet-link/DESIGN.md`: new. The version 1 design for 107T Fleet Command.
- `tools/sim-telemetry/`: new. Generates simulated telemetry recordings (flight, combat,
  downed/dead/respawn, each for 5.0 and 4.x) and validates any recording against the schema.
- `.gitignore`: ignore the generated recordings in `tools/sim-telemetry/recordings/`.
- `tools/check-identity.sh`: also allow the fork's own identity (GitHub's private noreply
  address) and the Claude Code co-author trailer in commit messages.
- `NOTICE`: added the 107T Fleet Link notice above the original Hardpoint notice, which is kept
  unchanged.
- `README.md`: added a fork notice at the top.
- `CHANGES.md`: new (this file).
