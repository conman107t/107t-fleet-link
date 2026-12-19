# fleet-card

<!-- 107T Fleet Link: changed. Was Hardpoint's fleet-proto README (the whole wire protocol). -->

The 107T fleet card, shared by Fleet Command (`fleet-command-app`) and its relay
(`fleet-command-relay`): pure types and logic, no transport, clock or files.

| Module | What |
|---|---|
| `card` | The card: what one member shares, its fields (ship and character groups, plus detail fields that stay off in version 1), the life state, and `Card::check` for a received card |
| `consent` | What a sender agrees to send, field by field, applied in the sender's own app before anything leaves it, and what a viewer subscribes to. A sender sends only the fields it consents to that some viewer asked for |

Started as Hardpoint's `fleet-proto` by Spy Incognito Games (Apache-2.0); the rest of that
protocol (identity keys, invites, roles, unit structure, roll-ups, ship cards and messages) is
not used by Fleet Command and was removed.

```sh
cargo test -p fleet-card
```
