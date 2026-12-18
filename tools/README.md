# tools

Scripts and test tools. Run them from anywhere in the repository; they work from its root.

| Path | What |
|---|---|
| `check-identity.sh` | Fails when a tracked file, or any commit's author, committer or message, carries an identity or internal detail that must not be published. Run it before every push |
| `identity-patterns.txt` | The public patterns `check-identity.sh` looks for |
| `fleet-command-sim/` | Simulated players for testing the relay and the fleet board (see its README) |
| `sim-telemetry/` | Simulated game telemetry recordings, for running the app without the game (see its README) |

`check-identity.sh` runs three checks: the patterns in `identity-patterns.txt`, any email address
other than the project's own, and an optional private list of names and hostnames kept outside
the repository (the first argument, or `HARDPOINT_IDENTITY_DENY`). Without a private list it skips
that check and says so.

```sh
tools/check-identity.sh [private-list]
```

The release workflow (`.github/workflows/release.yml`) runs the same identity check (public
patterns only).
