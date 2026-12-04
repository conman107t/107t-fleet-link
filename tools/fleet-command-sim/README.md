<!-- 107T Fleet Link: new file, not part of the original Hardpoint. -->
# fleet-command-sim

Simulated players for 107T Fleet Command. Each one connects to the relay as the Windows app
will and plays a short loop: flying, combat damage, downed, dead, respawned. Use it to build and
test the fleet board before the game's telemetry is back, or with more people than are online.

It signs its own tokens, so it needs a **dev** signing seed. Never give it the website's real
`FLEET_TOKEN_SIGNING_KEY`, and never point it at the real relay.

```bash
# A throwaway dev seed, and the public key the relay must use with it
SEED=$(node -e 'console.log(require("crypto").randomBytes(32).toString("base64url"))')
node tools/fleet-command-sim/sim.mjs --seed "$SEED" --print-public-key

# A local relay with one in-memory session (no database)
FC_PUBLIC_KEY=<printed key> FC_DEV_SESSION="<guild id>/<session id>/Sim run/<your Discord id>" \
  cargo run -p fleet-command-relay

# Six players until Ctrl+C (or --seconds N)
node tools/fleet-command-sim/sim.mjs --seed "$SEED" --guild <guild id> --session <session id> --players 6
```

Options: `--relay` (default `ws://127.0.0.1:8443/ws`), `--players` 1 to 50, `--seconds` (0 runs until
Ctrl+C). Needs Node 22 or newer; no packages.

The fake players use Discord-shaped ids from `900000000000000001` up, so they never match a real
account.
