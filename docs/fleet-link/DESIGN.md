# 107T Fleet Command: design (version 1)

> 107T Fleet Link: new file, not part of the original Hardpoint.

Status: draft, 3 December 2026. Nothing here is built yet. Decisions marked **(decided)** came from
the project owner; everything else is a proposal open to change.

## 1. What version 1 is

The product is named **107T Fleet Command (decided)**, with the 107T bot's icon; the repository
keeps its name for now.

A live fleet board for the org. Players run a small Windows app that reads Star Citizen's local
telemetry and sends a status card (only the fields they choose) to a relay. Organizers lay out the
fleet on a board at 107tbot.org: groups they can resize and drag around, and people they drag into
groups. Everyone with access sees the same board, live.

**In version 1:**

- The app: Discord login, pick a session, choose what to share, send the card. A tray icon and a
  small window; no dashboards. **(decided)**
- The relay: takes cards in, sends them to everyone allowed to see them, and keeps the board's
  layout in sync.
- The website: start and end sessions, the fleet board, and the settings for who may use it.

**Not in version 1** (later, likely from Hardpoint): dashboards and touch buttons, ship dashboards,
the companion screen, Stream Deck, saved group templates, linking a session to a bot op, and a
"hide ships from members" option.

**Sessions are not tied to bot ops (decided).** A session is a standalone thing anyone allowed can
start for any activity, from a three-person mining run to a full op.

## 2. How the pieces fit

```text
 Player's gaming PC                    Relay server (self-hosted)           Vercel
 ┌──────────────────────┐              ┌───────────────────────┐            ┌────────────────────┐
 │ Star Citizen         │              │ Fleet relay           │            │ 107tbot.org        │
 │   telemetry API      │              │  - holds live cards   │            │  - Discord login   │
 │   127.0.0.1:2942     │              │    in memory only     │◄── wss ───►│  - fleet board     │
 │        │ gRPC        │              │  - checks tokens      │  (browser) │  - settings        │
 │        ▼             │     wss      │  - syncs the layout   │            │  - issues tokens   │
 │ 107T Fleet Link app ─┼─────────────►│                       │            │                    │
 │  (tray, Windows)     │  through     └──────────┬────────────┘            └─────────┬──────────┘
 └──────────────────────┘  Cloudflare             │ sessions, groups, layout          │ roles
                                                  ▼                                   ▼
                                           Turso (the bot's DB)               Discord API
```

- **App to relay** and **board to relay**: WebSocket over TLS (`wss://`), one JSON message per
  frame. WebSocket works through any firewall that allows web traffic, unlike CIC's raw TCP port.
- **Website**: the existing Next.js site on Vercel. It never holds a live connection itself; it
  checks who you are and hands out short-lived tokens for the relay.
- **Relay**: one Rust program on a self-hosted server, reusing Hardpoint's card, consent and roll-up
  code (`fleet-proto`) so the app and relay agree on the card format.
- **Database**: the bot's Turso database, new `fleet_*` tables (section 7). Cards are never stored.

## 3. Who can do what

Access comes from Discord roles in the org's server, checked by the website's server using the
same lookup the dashboard already uses (`fetchMemberRoles`). **(decided: Option A)**

| Who | How they qualify | Can |
|---|---|---|
| **Member** | Holds one of the roles already allowed to view the 107tbot.org dashboard (`guild_settings.viewer_role_ids`, set with `/dashboard-access add`) **(decided)** | Start a session; see open sessions; join with the app; view the whole board |
| **Session organizer** | Started the session, or was promoted by one of its organizers **(decided)** | End the session; create, rename, delete, resize and move groups; drag people between groups; promote other members to organizer of that session |
| **Anyone else** | No dashboard viewer role | Nothing: no sessions, no board, not even whether a session exists |

- Version 1 needs no new role settings: dashboard access is fleet access.
- **Members see the whole board (decided)**, since the point is the team's status as a whole.
- **One shared layout (decided).** Organizers edit it; members see exactly what organizers set.
- A member who loses their role loses access within the token lifetime (section 8).

## 4. A session's life

1. **Start.** Any member clicks **Start a fleet session** on 107tbot.org and names it ("Mining
   run", "Saturday PvP") and becomes its organizer. The board opens with an empty **Unassigned** list.
2. **Join.** Members open the app, log in with Discord, and see the open sessions for their
   server. They pick one and choose what to share. Their card appears in **Unassigned**.
3. **Organize.** Organizers create groups ("Cutlass crew", "Escorts", "Ground team"), drag people
   in, and resize and arrange the groups. Every change shows on every board at once.
4. **Fly.** Cards update about twice a second. Roll-ups show per group ("5/6 up, 1 downed") and
   alerts list who is downed or dead.
5. **End.** An organizer clicks **End session**; connected apps are told and disconnect. An ended
   session can be reopened until the nightly clear.
6. **Nightly clear (decided).** Every night at midnight Eastern (`America/New_York`, so it follows
   daylight saving), every session with nobody connected (no app and no board open) is ended if
   still open and deleted with its groups and layout. A session with anyone connected at midnight
   is left alone and checked again the next night, so an op running past midnight is unaffected.

A player can be in one session at a time. Several sessions can run at once in the same server.

## 5. The fleet board (website)

The board is a page at `107tbot.org/fleet/<session>`. Organizer requirements **(decided)**:

- **Groups are boxes on a grid.** Organizers drag a group's box to move it and drag its corner to
  resize it. Boxes snap to the grid and push others out of the way.
- **People are dragged into groups.** Drag a person's card from Unassigned (or another group) and
  drop it on a group. Dropping it back on Unassigned removes them from the group.
- **Groups can hold groups** (a fleet with ships inside, a wing with squadrons), one level deep in
  version 1.
- **One shared layout.** What organizers arrange is what everyone sees.

**The app's Fleet tab (added 2026-12)** does the same without the website: start, join and
reopen sessions (through the website's app API, under the same role checks), and for organizers
add, rename and remove groups and subgroups, move people, promote organizers and end the session
(through the relay, under the same organizer check). Moving and resizing group boxes stays on the
website's grid; groups the app adds are placed on it the way the website places them. The website
stays fully working alongside it.

Built on gridstack.js (MIT), which Hardpoint and CIC already use for this, and Hardpoint's
`unit-grid.js` layout logic (Apache 2.0, from cic-panel) where it fits the React page.

Each person's card shows what they share and what the board asks for:

| Shown | From card field |
|---|---|
| Name and status chip: UP, DOWNED, DEAD, RESPAWNED, or OFFLINE / STALE when no card arrives | state, card age |
| Ship and master mode | `ship.name`, `ship.mode` |
| Health, shields, hull, fuel bars | `char.health`, `ship.shields`, `ship.hull`, `ship.fuel` |
| Seat and crew role, in readable words (not `ESPR_Prowler_..._Seat_CoPilot_959…`) | `ship.seat`, `ship.crew_role` |

Clicking a card opens its detail (shield faces, power, speed, altitude) when the person shares
them. On the page: a roll-up per group, an alerts box for downed and dead members, and the
session's name and who organizes it.

**Status fix:** Hardpoint keeps a member DEAD until a respawn event arrives, and on 4.x LIVE one
seemed never to come. Fleet Link also treats healthy vitals for 5 seconds after death as a respawn.

## 6. Settings

None new in version 1 **(decided)**: fleet access follows the existing dashboard access roles. A
separate fleet role, or roles that may organize any session, can come later if needed.

## 7. What is stored, and what is not

**Stored in Turso** (the bot's database), one table, keyed by `guild_id` like the rest of the
bot's data. Changed from the five tables first proposed: one row per session, with the session's
state as JSON, keeps every change a single write and matches the relay's `SessionData` exactly.

| `fleet_sessions` column | Holds |
|---|---|
| `guild_id`, `id` | The server and the session (primary key) |
| `name`, `created_by`, `created_at`, `ended_at` | For listing sessions |
| `data` | JSON: organizers, groups (id, name, parent, x, y, w, h) and assignments |

The website creates the table if it is missing, and writes a new session's row; the relay reads
and updates `data` and deletes rows at the nightly clear.

**Never stored anywhere:** status cards and every field on them (health, ship, fuel, seat and so
on). They live in the relay's memory while a session runs and are gone when it ends. No logs carry
card fields, tokens or handles, only counts.

**Never leaves the player's PC:** any field they leave off; their aUEC balance; keybinds.

Sessions with nobody connected are deleted, with their groups and layout, at the nightly clear
(midnight Eastern, section 4).

## 8. Security rules

The goal **(decided)**: nobody without the right Discord role can see live fleet data, ever,
including fleet composition. Each rule below becomes a test.

1. **The server decides.** Roles are checked on the website's server against Discord's answer.
   Nothing the browser or app says about roles is trusted.
2. **Short-lived relay tokens.** To talk to the relay, the website issues a token after checking
   roles: signed by the website, valid for 10 minutes, naming the Discord user, the guild, the
   session and the access level. The app and board renew it every 5 minutes, and **each renewal
   re-checks roles**, so a removed role takes effect within 10 minutes. The relay drops any
   connection whose token has expired.
3. **The relay holds no Discord secrets.** Tokens are signed with an Ed25519 key that only the
   website holds; the relay has just the public half, so it can check a token but never make one.
4. **The relay enforces access on every message,** not just on connect: only organizers' layout
   changes are accepted; members' are refused.
5. **Nothing without a token.** The relay answers nothing (not even "no such session") to a
   connection without a valid token for that session.
6. **No Discord secrets in the app.** The app logs in through the website (below). It never holds
   the bot token or the Discord client secret.
7. **Each player's consent filter runs on their own PC.** Fields they turn off are never sent.
8. **Releases are verifiable:** built by GitHub Actions, with published SHA-256 hashes and build
   attestations, and code signing when set up.
9. **Tests prove it:** without a role, with an expired token, with a token for another session or
   guild, and as a member trying an organizer action, each is refused.

**App login:** the app opens the browser at `107tbot.org/fleet/app-login`, where the player logs
in with Discord as usual. The site checks their roles and sends a one-time code back to the app on
`127.0.0.1` (the app listens only for that moment), which the app swaps for its first relay token
and a renewal credential. The renewal credential lasts 12 hours from its last use for a relay token
(so a long session never logs out midway), never more than 7 days from login, is stored in
Windows' protected storage, and can be revoked from the website ("sign out everywhere").

## 9. Hosting the relay

On a self-hosted server, reached only through Cloudflare.

- Runs as a background service under a low-privilege account; uses little memory and CPU.
- One port opened for the relay, and allowed in the firewall for the relay only.
- A DNS name such as `fleet.107tbot.org` through Cloudflare's proxy, which gives TLS and keeps the
  server's own address private. The relay's port must be one Cloudflare proxies (for example 443
  or 8443).
- The relay needs: the token-checking public key, and a Turso token for the `fleet_*` tables.
- Keep the server's update restarts away from usual op times.

## 10. Build order

Everything up to step 5 can be built and tested on the Mac with simulated players and
`tools/sim-telemetry` recordings.

1. **Relay core**: tokens, sessions, cards in and out, layout sync, with tests for every rule in
   section 8. Simulated players from the recordings.
2. **Database tables and website API**: settings, sessions, token issuing.
3. **The board page**: groups on a grid, drag and resize, drag people, live cards, roll-ups,
   alerts.
4. **The app**: strip Hardpoint down to telemetry, the card builder and consent; add the website
   login, the session list and a tray icon; rename everything visible to 107T Fleet Link.
   *First part done (4 Dec 2026):* a new crate, `fleet-command-app`, reuses Hardpoint's game
   connection, state model and card builder unchanged (Hardpoint's own app is left as it is).
   Login, session pick, what-I-send and sending work end to end on the Mac.
   *Second part done:* on Windows the control page now lives in the app's own WebView2 window with
   the bot's icon, and a tray icon keeps it sending when the window is closed (Quit in the tray
   stops it). A second launch brings the first window forward. The exe is `fleet-command.exe`, with
   the 107T icon and version information. The release workflow builds it on GitHub.
5. **End-to-end on the Mac**: board in a browser, simulated app players, relay locally.
6. **On the relay server**: install the relay, DNS, the port; test with the org.
7. **Live game test** when you and a friend can play, on 4.x, and again on 5.0.

## 11. Open questions

1. **Other servers**: the tool works per guild like the rest of 107tbot.org, so other servers using
   the bot could use it. Version 1 is tested in the 107T server only; opening it up comes after.

Settled 3 December 2026: settings (dashboard access, no new settings), members' view (the whole
board), DNS (Cloudflare), name and icon (107T Fleet Command, the bot's icon), session clean-up (nightly at
midnight Eastern for sessions with nobody connected).