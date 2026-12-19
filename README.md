# 107T Fleet Link

Fleet status for Star Citizen groups on the 107T Discord. Each player runs **107T Fleet Command**
(`fleet-command.exe`) on Windows; it reads the game's own local telemetry and shares only what the
player chooses with the fleet session they join. Organizers arrange people into groups on a shared
board, in the app or on [107tbot.org](https://www.107tbot.org).

> 107T Fleet Link is a modified version of [Hardpoint](https://github.com/SpyIncognito/cic-hardpoint)
> by Spy Incognito Games, used under the Apache License, Version 2.0. It is not affiliated with or
> endorsed by Spy Incognito Games or Cloud Imperium Games. See [NOTICE](NOTICE) and
> [CHANGES.md](CHANGES.md) for what was changed.

## What it does

- **Status tab:** log in with Discord (through 107tbot.org), pick a server, join or start a
  session, and tick exactly which items you send (ship, hull, shields, fuel, health and so on).
- **Fleet tab:** the session's board: groups and subgroups on a grid, each person's card with
  their shared status, and alerts when someone is downed or dead. Organizers drag groups, resize
  them, move people between groups and end or reopen sessions.
- **Overlay:** a small click-through window over the game (borderless windowed mode) showing the
  groups you pick, coloured by health. Toggle it with **Ctrl+Alt+O** or from the tray icon.

## Safety and privacy

- Only the items you tick ever leave your computer; nothing is sent until you join a session.
- No Discord password or token is stored. The app holds a login that lasts 12 hours from its last use (at most 7 days) that you, or "Sign out
  everywhere" on the website, can revoke, and your Discord roles are re-checked every few minutes.
- Status cards are never stored: they exist only while you are connected.
- The overlay is a separate window; nothing touches the game itself.
- All connections are encrypted (`https://` and `wss://`).

More detail: [`crates/fleet-command-app/README.md`](crates/fleet-command-app/README.md) and the
design in [`docs/fleet-link/DESIGN.md`](docs/fleet-link/DESIGN.md).

## Layout

| Path | What |
|---|---|
| `crates/fleet-command-app` | The Windows app: window, tray, overlay, control page |
| `crates/fleet-command-relay` | The relay that passes status cards between the session's players |
| `crates/fleet-proto` | The card's fields and per-field consent (from Hardpoint) |
| `crates/sc-game`, `crates/sc-core` | The game's telemetry connection and state model (from Hardpoint) |
| `schema` | The game's telemetry schema, compiled into `sc-game` |
| `tools` | The identity check run before every push, and test tools (simulated players and telemetry) |
| `docs/fleet-link` | The design |

## Build from source

```sh
cargo test -p fleet-command-app -p fleet-command-relay
cargo build --release -p fleet-command-app
```

Windows release builds are made by the `release` workflow on GitHub's Windows machines.

## Licence

Copyright 2026 conman107t, and Copyright 2026 Spy Incognito Games for the original Hardpoint.
Licensed under the Apache License, Version 2.0; see [`LICENSE`](LICENSE). Third-party parts keep
their own licences, listed in [`NOTICE`](NOTICE).

Provided "as is", without warranties or conditions of any kind; the authors accept no liability
for any damage arising from its use (Apache 2.0, sections 7 and 8).
