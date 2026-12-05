# Changes from Hardpoint

107T Fleet Link is a fork of [Hardpoint](https://github.com/SpyIncognito/cic-hardpoint) by Spy
Incognito Games, licensed under the Apache License, Version 2.0. Section 4(b) of that licence asks
that modified files carry a notice saying they were changed. This file lists every change made in
this fork, newest first, alongside the per-file notices.

## Unreleased

- `.github/workflows/release.yml`: also uploads `fleet-command.exe` on its own (not zipped) as a
  second workflow artifact.

- `crates/fleet-command-app/src/app.rs`: hull and shields the game does not send at all (Star
  Citizen 4.x) go on the card as "no value" instead of the 0 Hardpoint's state model fills in,
  so the board shows no bar rather than an empty one. Values the game does send are unchanged.

- `.github/workflows/release.yml`: also builds `fleet-command-relay.exe`, the relay, for hosting
  it on a Windows server, with its checksum and build provenance.

- `deny.toml`: ignores RUSTSEC-2026-0620 (curve25519-dalek's AVX-512 backend, used in 4.x only
  with a nightly compiler; our builds use stable), with the reason written beside it.
- `Cargo.lock`: `pin-project-lite` 0.2.18 (yanked) updated to 0.2.19.

- `.github/workflows/release.yml`: also builds `fleet-command.exe` (107T Fleet Command), with its
  checksum, build provenance and a line in the release notes. App README and design notes
  updated to match.

- `crates/fleet-command-app/`: the app's own window on Windows (`src/gui.rs`, new): the control
  page in a WebView2 window, a tray icon (Open, Quit), closing hides to the tray, error dialogs,
  and a log file. Adds `tao`, `wry`, `tray-icon`, `rfd` and `png` (Windows only, the same versions
  as Hardpoint's app) and `embed-resource` (build); `Cargo.lock` updated to match. `getrandom`
  now has its `std` feature.
- `crates/fleet-command-app/src/instance.rs`: copied from `crates/sc-app/src/instance.rs` and
  changed (lock and address file names, the app's name in the error). One app at a time.
- `crates/fleet-command-app/build.rs`: adapted from `crates/sc-app/build.rs`: the exe's icon and
  version information name 107T Fleet Command.
- `crates/fleet-command-app/assets/`: new. The 107T icon (from the bot's emblem) as `.ico` and PNG.
- `crates/fleet-command-app/src/start.rs`: new; starting the app, moved out of `main.rs`.
- `crates/fleet-command-app/ui/index.html`: in the app's window, a note that closing it keeps the
  app running in the tray.

- `docs/fleet-link/DESIGN.md`: the relay's hosting described in general terms only.
- `crates/fleet-command-app/`: new. The 107T Fleet Command app: logs in through 107tbot.org,
  lists the player's sessions, and sends the status they choose, using Hardpoint's game
  connection, state model and card builder unchanged. Adds `keyring` (Windows only), `sha2` and
  `getrandom` as dependencies.
- `Cargo.toml`: the new app crate added to the workspace members; `Cargo.lock` updated to match.
- `docs/fleet-link/DESIGN.md`: the app's first part (control page in the browser for now).
- `crates/fleet-command-relay`: sessions are read from and saved to the bot's Turso database
  (`TursoStore`, over its HTTP API) when `TURSO_DATABASE_URL` and `TURSO_AUTH_TOKEN` are set; saves
  run in order on a background task so the live board never waits on the database. Adds `reqwest`
  (rustls) as a dependency; `Cargo.lock` updated to match.
- `tools/fleet-command-sim/`: new. Simulated players that connect to the relay like the app and
  play a short loop (flying, damage, downed, dead, respawned), for testing the board.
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
