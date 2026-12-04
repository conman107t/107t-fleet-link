# sim-telemetry

> 107T Fleet Link: new tool, not part of the original Hardpoint.

Simulated Star Citizen telemetry, for developing and testing without the game. The recordings are
in the format Hardpoint's replay plays (`{"t": ms, "frame": {...}}` per line), so the service,
dashboards and fleet code run on them as if the game were live.

The values are invented. They follow the schema in [`schema/`](../../schema/README.md) and what is
known about how the game sends data, but they are not captured from the game. Real recordings
(tray menu, **Record telemetry**) should be checked against these and replace them where they
differ.

## Scenarios

| Scenario | What happens |
|---|---|
| `flight` | Walk to a Cutlass Black, sit, power up, lift off, climb, boost, leave the atmosphere, quantum travel, approach, land, power down, leave the seat (3 min) |
| `combat` | Launch, then SCM combat: shield faces drop, hull takes damage, HIT lamp, countermeasures used, heart rate up, then recovery (2 min) |
| `downed-dead-respawn` | On foot: hurt, DOWNED, revived by health coming back, hurt again, DOWNED, DEAD, death screen, RESPAWN (2 min) |

Each comes in two versions: the full set (5.0), and `-4x`, without shields, hull health and master
mode, which 4.x LIVE does not send.

## Use

```sh
python3 tools/sim-telemetry/generate.py              # all scenarios, 5.0
python3 tools/sim-telemetry/generate.py --game 4x    # all scenarios, as 4.x LIVE
python3 tools/sim-telemetry/validate.py tools/sim-telemetry/recordings/*.jsonl

cargo run -p sc-service -- --replay tools/sim-telemetry/recordings/combat.jsonl
# then open http://127.0.0.1:47520
```

The recordings are generated, not stored in git (`recordings/` is ignored). The seeds are fixed, so
every run makes the same files.

`validate.py` checks any recording, generated or real, against the schema: every field name, enum
and type, and that time only moves forward.

Python 3 standard library only.
