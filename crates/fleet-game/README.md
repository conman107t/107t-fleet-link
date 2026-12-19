# fleet-game

<!-- 107T Fleet Link: changed. Hardpoint's sc-game and the state half of sc-core, merged; the
action engine and the calls that trigger game actions are removed. -->

The game side of 107T Fleet Command: Star Citizen's local telemetry stream (served by the game on
`127.0.0.1:2942`, with the in-game passphrase) and the state model the card is built from.
**Read only:** this crate has no call that sends anything to the game. Hardpoint's action list,
trigger call, action engine, keybinding catalog and sequences were removed.

A frame is one decoded telemetry message as JSON: field names as in the schema (snake_case), enums
by name, 64-bit integers as strings, and absent fields left absent (proto3 does not send zeros,
false or empty values).

## Modules

| Module | What |
|---|---|
| `schema` | The telemetry schema, compiled at build time from [`schema/`](../../schema/README.md), the gRPC codec over dynamic messages, the mapping from a decoded message to a JSON frame, and the report of fields the schema does not know |
| `client` | `GameClient`: the live game over gRPC (plain HTTP/2), sending the passphrase on every call. It connects on first use, so a client can be made before the game runs |
| `link` | `TelemetryLink`: one shared telemetry stream for any number of subscribers, with reconnect and backoff, reopened when it goes silent or freezes (frame number stuck) |
| `replay` | `ReplayGame`: plays a recording (one `{ "t": ms, "frame": {...} }` per line, `.jsonl`) on its original timing, looped, for tests and for running without the game |
| `scrub` | `scrub_frame`: a copy of a frame without what identifies the player (the aUEC balance becomes 0; ship, seat, weapon and preset names become generic) |
| `state` | `StateModel`: sections of the latest frames with their age, and the value table that turns paths into display text |
| `control` | `TelemetryCore`: the state, the link and change listeners together, as the app uses them |
| `types` | `Frame`, `GameApi` (open a stream, close) and `LinkStatus` |

## Build and test

```sh
cargo test -p fleet-game
cargo run -p fleet-game --example fake_game -- <passphrase>   # a fake game for trying the app
```

The tests run against an in-process fake gRPC server (`tests/fake_server`), not the game.

Started as Hardpoint's `sc-game` and `sc-core` by Spy Incognito Games (Apache-2.0).
