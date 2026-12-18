# Crates

The Rust workspace. Each crate has its own README.

| Crate | What | Depends on |
|---|---|---|
| [`fleet-command-app`](fleet-command-app/README.md) | 107T Fleet Command, the Windows app (`fleet-command` binary) | `sc-game`, `sc-core`, `fleet-proto` |
| [`fleet-command-relay`](fleet-command-relay/README.md) | The relay that passes cards between a session's players | `fleet-proto` |
| [`fleet-proto`](fleet-proto/README.md) | The card's fields and per-field consent (from Hardpoint) | (none of these) |
| [`sc-game`](sc-game/README.md) | The game's local telemetry API: gRPC client, shared link, replay and scrub (from Hardpoint) | (none of these) |
| [`sc-core`](sc-core/README.md) | The state model that turns frames into values (from Hardpoint) | `sc-game` |

Build and test them all from the repository root (see the [root README](../README.md)), or one
at a time with `cargo test -p <crate>`. No crate uses unsafe code (`unsafe_code = "forbid"` for
the whole workspace).
