# fleet-command-relay

> 107T Fleet Link: new crate, not part of the original Hardpoint.

The 107T Fleet Command relay: live fleet sessions over WebSocket. Players' apps send their status
cards here; the fleet board on 107tbot.org watches and, for a session's organizers, edits the
shared layout. The design is in [`docs/fleet-link/DESIGN.md`](../../docs/fleet-link/DESIGN.md).

Status: steps 1 to 3 of the build order. Sessions live in the bot's Turso database (created by
the website) and the board on 107tbot.org connects to it; the Windows app comes in step 4.

## How a connection works

1. Connect to `/ws` and send `{"type":"auth","token":"..."}` within 10 seconds. The token comes
   from the website, which signs it after checking the user's Discord roles. Anything else, or a
   token that does not check out, gets no answer at all: the connection just closes.
2. The relay sends `welcome` (the session, whether you organize it, when your token expires) and
   `snapshot` (the layout, the people, the latest cards).
3. Send `renew` with a fresh token before the current one expires (tokens last at most 10
   minutes), or the connection closes.

| From | Message | What it does |
|---|---|---|
| App | `card` | The player's card. The relay replaces its member and name with the token's |
| Board or app, organizers | `addGroup`, `updateGroup`, `removeGroup` | Groups on the 24-column grid |
| Board or app, organizers | `assign` | A person into a group, or back to Unassigned |
| Board or app, organizers | `promote` | Makes another member an organizer of the session |
| Board or app, organizers | `endSession` | Ends it for everyone |
| Relay | `card`, `presence`, `layout`, `renewed`, `refused`, `ended` | Updates; `refused` keeps the connection open |

Every session with nobody connected is deleted at midnight Eastern each night. Cards are never
written anywhere: they live in memory while someone is connected.

## Test sessions

A session the website created with `test_players` set (only people listed in the website's
`FLEET_TEST_SESSION_USERS` may) is a TEST session: while anyone is connected, the relay plays
that many simulated players in it (`src/sim.rs`), named `SIM …`, with ids no real Discord
account can have yet. They fly, take damage, go down, die and respawn; organizers can put them
in groups like anyone else. They exist only in memory and only in that session. Real sessions
never get any. For local runs, `FC_DEV_TEST_PLAYERS=8` makes the `FC_DEV_SESSION` one a test
session.

## Tokens

`<payload>.<signature>`, both base64url without padding. The payload is JSON:
`{"v":1,"sub":"<discord user id>","name":"<card name>","guild":"<server id>","session":"<id>",
"client":"app"|"board","iat":<unix s>,"exp":<unix s>}`, at most 10 minutes from `iat` to `exp`.
The signature is Ed25519 over the payload's base64url text. The relay holds only the public key.

## Run

```sh
FC_PUBLIC_KEY=<base64url public key> cargo run -p fleet-command-relay
```

- `FC_PUBLIC_KEY` (required): the website's token-signing public key.
- `FC_LISTEN`: where to listen (default `127.0.0.1:8443`).
- `TURSO_DATABASE_URL`, `TURSO_AUTH_TOKEN`: the bot's database, where the website creates
  sessions. The relay only updates and deletes rows there, never creates them. Without these it
  keeps sessions in memory (local testing only).
- `FC_DEV_SESSION`: local testing only, `guild/session/name/creator` opens one session at start
  (memory only). `tools/fleet-command-sim` can then fill it with simulated players.

## Test

```sh
cargo test -p fleet-command-relay
```

The tests in `tests/relay.rs` run real WebSocket connections against a relay on a free local
port: one for each security rule in the design, plus cards, the shared layout, ending a session
and the nightly clear.
