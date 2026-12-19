<!-- 107T Fleet Link: new file, not part of the original Hardpoint. -->
# fleet-command-app

The 107T Fleet Command app (`fleet-command` binary). It reads Star Citizen's local telemetry and
sends the player's chosen status to the fleet session they join on 107tbot.org. The design is in
[`docs/fleet-link/DESIGN.md`](../../docs/fleet-link/DESIGN.md).

Status: build step 4, second part. Login, session pick, what-I-send and sending all work and are
tested end to end on a Mac with a recording. On Windows the app has its own window (WebView2) with
the 107T icon and a tray icon; closing the window keeps it sending, and Quit in the tray stops it.
Elsewhere the control page opens in the browser (for development). The release workflow builds
`fleet-command.exe` on GitHub's Windows machines.

## What it builds on

- `fleet-game`: the game's telemetry connection (gRPC on 127.0.0.1:2942, read only), replaying
  recordings, and the state model that turns frames into values, with staleness (from
  Hardpoint's `sc-game` and `sc-core`).
- `card` (this crate, moved from Hardpoint's `sc-service`): the card builder and the UP / DOWNED /
  DEAD / RESPAWNED tracker.
- `fleet-card`: the card's fields, and the per-field consent with its last-guard filter (from
  Hardpoint's `fleet-proto`).

## Modules

| Module | What |
|---|---|
| `login` | The login handshake: state, verifier and challenge (like OAuth PKCE) |
| `site` | Calls to 107tbot.org: code exchange, servers, sessions, relay tokens, logout |
| `vault` | Keeps the login (12 hours from last use, at most 7 days) in Windows Credential Manager (memory only elsewhere) |
| `settings` | What the player sends, in `%APPDATA%\107T Fleet Command\settings.json` |
| `app` | Shared state, and building the player's card |
| `sender` | The relay connection: a card each second, token renewal, reconnecting |
| `ui` | The control page on 127.0.0.1, and the login callback |
| `start` | Options, and starting everything above |
| `board` | The joined session as the relay shows it (Fleet tab, overlay), and organizer actions |
| `vault` (passphrase) | The game's telemetry passphrase (Star Citizen 5.0), pasted on the Status tab and kept in Windows Credential Manager; `sc-game` sends it with every call |
| `instance` | One app at a time; a second launch shows the first one's window |
| `gui` (in the binary, Windows only) | The window, the overlay window, Ctrl+Alt+O, the tray icon and error dialogs |

## Safety

- **No Discord secrets.** The app logs in through the website and holds only a credential that lasts 12 hours from its last use, at most 7 days,
  that the player (or "Sign out everywhere" on the website) can revoke. The website re-checks the
  player's Discord roles every time the app asks for a relay token (every 5 minutes).
- **The login code is useless to anyone else.** Swapping it needs a secret verifier that never
  leaves the app.
- **Only what the player ticks is sent.** The card is built from the consent and passed through
  the same filter Hardpoint uses as the last guard. The aUEC balance is never read for a card.
- **The control page is for this computer only.** It listens on 127.0.0.1, refuses requests that
  name another host (DNS rebinding), and its API needs a random key carried after `#` in the
  page's address, so other web pages cannot drive it.
- **Organizer tools need organizer rights.** The Fleet tab's group and session changes go to the
  relay, which accepts them only from the session's organizers, exactly as from the website.
  Starting and reopening sessions go through the website, which re-checks Discord roles.
- **The board view and overlay show nothing new.** They use the messages the relay already sends
  the app (the same ones the website's board gets, under the same Discord role check), kept in
  memory only and cleared on leaving. The overlay is a separate click-through window over the
  game, never anything inside it; the game must run in borderless windowed mode.
- **Encrypted connections only.** The website must be `https://` and the relay `wss://` (plain
  addresses are allowed only on this computer, for testing).

## Running it for testing

```bash
cargo run -p fleet-command-app -- --site http://localhost:3000 --replay tools/sim-telemetry/recordings/combat.jsonl
```

On Windows `cargo run` opens the app's window; elsewhere the page opens in the browser. The log
and settings are in `%APPDATA%\107T Fleet Command\`.

Options: `--site` (or `FC_SITE`, default `https://www.107tbot.org`), `--replay <file.jsonl>`
instead of the game, `--port` for the control page, `--no-browser` to print its address.
