<!-- 107T Fleet Link: new file, not part of the original Hardpoint. -->
# fleet-command-app

The 107T Fleet Command app (`fleet-command` binary). It reads Star Citizen's local telemetry and
sends the player's chosen status to the fleet session they join on 107tbot.org. The design is in
[`docs/fleet-link/DESIGN.md`](../../docs/fleet-link/DESIGN.md).

Status: build step 4, first part. Login, session pick, what-I-send and sending all work and are
tested end to end on a Mac with a recording. Still to come: a native window and tray icon on
Windows (today the control page opens in the player's browser), the exe's name, icon and version
information, and a release build in GitHub Actions.

## What it reuses from Hardpoint, unchanged

- `sc-game`: the game's telemetry connection (gRPC on 127.0.0.1:2942), and replaying recordings.
- `sc-core`: the state model that turns frames into values, with staleness.
- `sc-service::fleet::card`: the card builder and the UP / DOWNED / DEAD / RESPAWNED tracker.
- `fleet-proto`: the card's fields, and the per-field consent with its last-guard filter.

## Modules

| Module | What |
|---|---|
| `login` | The login handshake: state, verifier and challenge (like OAuth PKCE) |
| `site` | Calls to 107tbot.org: code exchange, servers, sessions, relay tokens, logout |
| `vault` | Keeps the 12-hour login in Windows Credential Manager (memory only elsewhere) |
| `settings` | What the player sends, in `%APPDATA%\107T Fleet Command\settings.json` |
| `app` | Shared state, and building the player's card |
| `sender` | The relay connection: a card each second, token renewal, reconnecting |
| `ui` | The control page on 127.0.0.1, and the login callback |

## Safety

- **No Discord secrets.** The app logs in through the website and holds only a 12-hour credential
  that the player (or "Sign out everywhere" on the website) can revoke. The website re-checks the
  player's Discord roles every time the app asks for a relay token (every 5 minutes).
- **The login code is useless to anyone else.** Swapping it needs a secret verifier that never
  leaves the app.
- **Only what the player ticks is sent.** The card is built from the consent and passed through
  the same filter Hardpoint uses as the last guard. The aUEC balance is never read for a card.
- **The control page is for this computer only.** It listens on 127.0.0.1, refuses requests that
  name another host (DNS rebinding), and its API needs a random key carried after `#` in the
  page's address, so other web pages cannot drive it.
- **Encrypted connections only.** The website must be `https://` and the relay `wss://` (plain
  addresses are allowed only on this computer, for testing).

## Running it for testing

```bash
cargo run -p fleet-command-app -- --site http://localhost:3000 --replay tools/sim-telemetry/recordings/combat.jsonl
```

Options: `--site` (or `FC_SITE`, default `https://www.107tbot.org`), `--replay <file.jsonl>`
instead of the game, `--port` for the control page, `--no-browser` to print its address.
