# Changes from Hardpoint

107T Fleet Link is a fork of [Hardpoint](https://github.com/SpyIncognito/cic-hardpoint) by Spy
Incognito Games, licensed under the Apache License, Version 2.0. Section 4(b) of that licence asks
that modified files carry a notice saying they were changed. This file lists every change made in
this fork, newest first, alongside the per-file notices.

## Unreleased

- Health is now out of full health (100), as the game's own HUD shows it. It was out of the
  gauge's max, which the game lowers while the player is injured, so the card read too high. While
  max is below 100 the health field says "injured (max N%)", and the overlay and Fleet tab show
  INJURED. It goes with the Health item: not sharing Health shares none of it.
- Game data panel: a "Health (current / max)" row with the two numbers the game sends for
  health, to see how an injury caps it (a lower max, or current held below max). Shown on the
  player's own screen only, like the rest of the panel; nothing new goes on the card.
- Hardpoint cleanup, stages 2 and 3. `crates/fleet-proto` is now `crates/fleet-card`: only the
  card and consent modules are kept; hello, identity keys, invites, roles, unit structure,
  roll-ups, relay ship cards and wire messages are removed (Fleet Command's relay never used
  them), and the crate no longer depends on ed25519, SHA-256, base64 or a random-number source
  (the app and relay still use some of these for their own login and tokens). `crates/sc-game`
  and the state half of `crates/sc-core` are merged into `crates/fleet-game`; Hardpoint's action
  engine, keybinding catalog, sequences, and the calls that list and trigger game actions are
  removed, so Fleet Command has no way to send anything to the game. `ControlCore` is now the
  read-only `TelemetryCore`. A test checks the client only ever opens the telemetry stream.
- `.github/workflows/release.yml`: code signing with Azure Artifact Signing, in a separate `sign`
  job after the build. Only that job may ask for a GitHub OIDC token, and it runs no project
  code. It signs in to Azure without any secret, through the `signing` environment (allowed for
  `main` and `v*` tags only), signs both exes with a Microsoft timestamp, and fails if either
  signature is not valid. Checksums are taken after signing. Without the environment's
  variables, the files are left unsigned as before.
- Setup checklist at the top of the Status tab: game telemetry connected, logged in, joined a
  session, chose what to send; each step either ticked or saying what to do, and "All set" when
  all are done. A Rejoin button joins the last session again: `Settings.last_session` keeps
  the server's and session's ids and names (nothing else) in `settings.json`, and `/state`
  returns it as `lastSession`.
- Frozen-stream check (`crates/sc-game/src/link.rs`): when the game keeps sending frames but its
  frame number (`header.sequence`) has not moved for 3 seconds, those frames are not used, the
  link reports a new `LinkStatus::Frozen`, and the stream is reopened by the existing silence
  check. The card goes stale instead of showing old data as current. Frames without a header
  are never treated as frozen. The Status tab shows it; the fake game now numbers its frames.
- Game data panel: a Shard ID row, and a note listing where the game sent fields this schema does
  not know, by number only (`sc_game::schema::unknown_field_paths`, `GameClient::unknown_fields`;
  reserved numbers skipped, values never read). For finding the shard name on live 5.0.
- `schema/sc_game_telemetry_v1.proto`: Star Citizen 5.0 sections from the community schema for
  5.0.202.35026 PTU: frame header, `game` (state, menu, mode, debug with shard name, ping and
  FPS), `actor.state.operator_mode` and `vehicle.state.quantum_travel`. The player's name,
  location, tracked contract and CrimeStat are left out on purpose (reserved), so they are never
  decoded. Tests in `crates/sc-game/tests/schema.rs`; the fake game sends the new sections.
- `crates/fleet-command-app`: a "Game data" panel on the Status tab (`src/game_data.rs`) shows
  those 5.0 fields plus hunger, thirst, temperatures and the like. On this screen only: none of
  it is on the card or sent anywhere.
- `crates/fleet-command-app`: the login stays alive while used. Each relay token from the
  website now carries `linkExpires` (12 hours from now, at most 7 days from login), which the app
  keeps (`App::extend_account`, saved in the vault). Before, a login ended 12 hours after it
  began, even mid-session. Needs the website change of the same day.
- `crates/fleet-command-app/ui/overlay.html`: overlay tiles change with what each person is
  doing. In a ship (when they share ship status): the ship's name, a hull bar coloured by hull
  and a blue shields bar. On foot: "On foot" and their health bar. DOWNED shows their health.
- `crates/fleet-command-app`: the overlay shows only the player's own group. The group picker
  is gone (`settings.rs` drops `overlay.groups`; old saved lists are ignored), so nobody tracks a
  whole fleet over the game.
- `crates/fleet-command-relay/`: TEST sessions. A session with `test_players` set (by the
  website, for allowed users only) gets that many simulated players played by the relay
  (`src/sim.rs`, a port of `tools/fleet-command-sim`), in memory and in that session only. New
  `test_players` in `SessionData` (`src/store.rs`), the simulator in `src/hub.rs`,
  `FC_DEV_TEST_PLAYERS` for local runs, tests and README.
- Star Citizen 5.0's telemetry passphrase. `crates/sc-game/src/client.rs` (changed) sends it with
  every call as the gRPC metadata `authorization: Bearer <passphrase>`, as CIG's Telemetry API
  documentation describes. It reports the game's refusals (no passphrase, wrong or remade
  passphrase, too many tries, no passphrase made yet), and does not retry a refused passphrase
  for 30 seconds unless it is changed. New: `tests/passphrase.rs`, a passphrase check in the test
  fake server, and `examples/fake_game.rs` (a fake game for trying the app without Star Citizen).
- `crates/fleet-command-app/`: a passphrase box on the Status tab with in-game steps (Options →
  Comms, FOIP, VR & Head Tracking → Game Telemetry), Change and Forget, and a plain message for
  each refusal. The passphrase is kept in Windows Credential Manager (`src/vault.rs`), never in
  settings or the log, and never sent back to the page. New `--game HOST:PORT` option for
  testing. `src/telemetry.rs` (the 4.x "Turn on game telemetry" button and `setx`) is removed:
  5.0 turns telemetry on in the game's own options.
- Removed the Hardpoint parts that 107T Fleet Command does not use: the Hardpoint desktop app
  (`crates/sc-app`), its service, portal and dashboards (`crates/sc-service`), its web pages
  (`pages/`), the Stream Deck plugin (`streamdeck/`), `tools/fleet-sim` and its `Dockerfile`,
  `tools/build-release.sh`, `tools/check-unit-grid.sh`, the JavaScript tests (`tests/`),
  `PROTOCOL.md`, and the Hardpoint wiki and screenshots (`docs/wiki`, `docs/screenshots`). They
  stay in the git history.
- `crates/fleet-command-app/src/card.rs`: the card builder and life-state tracker, moved from
  `crates/sc-service/src/fleet/card.rs` with `tone_of_text` and `shield_faces` from
  `crates/sc-service/src/portal/status.rs` and the card tests from
  `crates/sc-service/src/fleet/tests.rs`, unchanged apart from the imports, so the app no longer
  depends on `sc-service`.
- `.github/workflows/release.yml`: builds and releases only `fleet-command.exe` and
  `fleet-command-relay.exe`, with 107T Fleet Command release notes and title; a tag with a hyphen
  is published as a pre-release.
- `NOTICE`: the original Hardpoint notice's third-party entries (for `pages/` and `streamdeck/`)
  are left out now that those parts are gone; the Hardpoint notice itself is kept.
- `Cargo.toml` (workspace members and authors), `deny.toml` (a comment), `crates/README.md`,
  `tools/README.md`, `schema/README.md`, `tools/sim-telemetry/README.md` and the `sc-game`,
  `sc-core` and `fleet-proto` READMEs: updated for the removals.
- `README.md`: rewritten for 107T Fleet Link (what the app does, safety, layout, build, licence);
  Hardpoint's feature and install text removed. The attribution, NOTICE and LICENSE are kept.
- `crates/fleet-command-app/`: the Fleet tab is now the website's board, using the whole window:
  the 24-column grid with group windows organizers drag by the title bar and resize from the
  corner (subgroups move with their group, a move slides to the first free spot, a resize onto
  another group is not done, all as on the website), people dragged between groups and
  Unassigned, double-click to rename, the downed/dead alert strip, the same member cards and a
  per-computer zoom. Moves are checked by the app (`board.rs`, `placeGroup`) and sent as the same
  `updateGroup` messages the website sends; the relay is unchanged.
- `crates/fleet-command-relay/src/hub.rs`: organizers' layout changes (groups, assignments,
  promote, end session) are accepted from the app as well as the website's board; the organizer
  check is unchanged. Test and README updated.
- `crates/fleet-command-app/`: the control page has a Status tab and a Fleet tab. Start a session
  and reopen ended ones from the app (through new website endpoints, same role checks); in the
  Fleet tab, organizers add, rename and remove groups and subgroups, move people, make organizers
  and end the session, sent over the app's relay connection (`src/board.rs` builds only those
  messages; `src/sender.rs` sends them). The overlay can be dragged anywhere ("Move overlay", then
  Done), remembered across restarts, with multi-monitor placement and a fallback when that
  screen is gone (`src/settings.rs`, `src/gui.rs`, `ui/overlay.html`).

- `crates/fleet-command-app/`: a read-only Fleet board in the app's window (groups, subgroups and
  unassigned people with life state, ship, seat, hull, shields and a health bar), from the
  messages the relay already sends the app (`src/board.rs`, new). An overlay (`ui/overlay.html`,
  new; `src/gui.rs`): a transparent, always-on-top, click-through window with one tile per
  person, coloured by on-foot health with a bar, DOWNED flashing and DEAD greyed. The player picks
  the groups (default: their own), the corner and the size on the control page (saved in
  `settings.json`); Ctrl+Alt+O or the tray shows and hides it. Adds the `global-hotkey` crate
  (MIT or Apache-2.0, the tray icon's makers).
- `crates/fleet-command-app/src/app.rs`, `src/sender.rs`: the control page now shows the
  session link's state (connecting, sending, stopped). It stayed on "not joined" because the
  status was dropped when nothing was listening for it; sending itself was unaffected.

- `crates/fleet-command-app/src/app.rs`: DEAD also ends without the game's respawn event (it did
  not come after waking in a hospital med bed): any change of the character's place after death
  (seated, on foot, EVA, another seat or crew role) counts as a respawn, unless the game reports
  health at zero. Uses Hardpoint's own respawn path (RESPAWNED, then UP).
- `crates/fleet-command-app/build.rs`, `src/lib.rs`: the version shown in the app and its log
  carries the build's commit, e.g. `0.1.0 (1ff208a)`.

- `crates/fleet-command-app/src/telemetry.rs`: new. A "Turn on game telemetry" button in the app
  sets the Windows user setting Star Citizen 4.x reads (`GRPC_CLIENT_SERVER_ENABLED=true`, through
  Windows' own `setx`), only when the player clicks it; the app then tells them to restart the
  RSI Launcher. The control page explains both steps while the game is not connected.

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
