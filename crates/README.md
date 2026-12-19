# Crates

The Rust workspace. Each crate has its own README.

| Crate | What | Depends on |
|---|---|---|
| [`fleet-command-app`](fleet-command-app/README.md) | 107T Fleet Command, the Windows app (`fleet-command` binary) | `fleet-game`, `fleet-card` |
| [`fleet-command-relay`](fleet-command-relay/README.md) | The relay that passes cards between a session's players | `fleet-card` |
| [`fleet-card`](fleet-card/README.md) | The card's fields and per-field consent (started from Hardpoint's `fleet-proto`) | (none of these) |
| [`fleet-game`](fleet-game/README.md) | The game side, read only: telemetry stream with passphrase, link, replay, scrub and the state model (started from Hardpoint's `sc-game` and `sc-core`) | (none of these) |

Build and test them all from the repository root (see the [root README](../README.md)), or one
at a time with `cargo test -p <crate>`. No crate uses unsafe code (`unsafe_code = "forbid"` for
the whole workspace).
