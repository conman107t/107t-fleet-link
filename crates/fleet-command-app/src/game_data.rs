// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The "Game data" panel: what Star Citizen 5.0 added to its telemetry, shown on the player's own
//! screen only. None of it goes on the card or to the relay; it is here to see which fields the
//! live game actually sends before any feature relies on them.

use fleet_game::state::{Freshness, StateModel};
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    pub label: &'static str,
    /// The value as shown, or None when the game has not sent it (or not recently).
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Group {
    pub title: &'static str,
    pub rows: Vec<Row>,
}

/// A fresh value at `path`, if the game sent one in the last few seconds.
fn get<'a>(state: &'a StateModel, path: &str) -> Option<&'a Value> {
    let r = state.read(path, None);
    if r.freshness == Freshness::Fresh {
        r.value.filter(|v| !v.is_null())
    } else {
        None
    }
}

fn number(state: &StateModel, path: &str) -> Option<f64> {
    get(state, path).and_then(|v| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    })
}

fn text(state: &StateModel, path: &str) -> Option<String> {
    get(state, path)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// `GAME_STATE_IN_GAME` with prefix `GAME_STATE_` → "In game".
fn enum_text(state: &StateModel, path: &str, prefix: &str) -> Option<String> {
    let raw = text(state, path)?;
    let words = raw.strip_prefix(prefix).unwrap_or(&raw).replace('_', " ");
    if words == "UNSPECIFIED" {
        return None;
    }
    let lower = words.to_lowercase();
    let mut chars = lower.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
}

fn with_unit(n: Option<f64>, decimals: usize, unit: &str) -> Option<String> {
    n.filter(|n| n.is_finite())
        .map(|n| format!("{n:.decimals$}{unit}"))
}

/// A gauge (`{ current, max }`) as a percentage of its max, or its current value with `unit`.
fn gauge(state: &StateModel, path: &str, unit: &str) -> Option<String> {
    let current = number(state, &format!("{path}.current")).unwrap_or(0.0);
    let max = number(state, &format!("{path}.max"));
    get(state, path)?;
    match max {
        Some(m) if m > 0.0 && unit.is_empty() => Some(format!("{:.1}%", current / m * 100.0)),
        _ => with_unit(Some(current), 1, unit),
    }
}

/// A gauge as the game sends it, current and max (e.g. "95 / 100"), so a lowered maximum shows.
fn gauge_raw(state: &StateModel, path: &str) -> Option<String> {
    get(state, path)?;
    let current = number(state, &format!("{path}.current")).unwrap_or(0.0);
    let max = number(state, &format!("{path}.max")).unwrap_or(0.0);
    let show = |n: f64| {
        let text = format!("{n:.1}");
        text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
    };
    (current.is_finite() && max.is_finite()).then(|| format!("{} / {}", show(current), show(max)))
}

fn row(label: &'static str, text: Option<String>) -> Row {
    Row { label, text }
}

pub fn groups(state: &StateModel) -> Vec<Group> {
    let flag = |path: &str| get(state, path).and_then(Value::as_bool);
    let yes_no = |b: Option<bool>| b.map(|b| if b { "Yes" } else { "No" }.to_owned());
    // Scalars the game leaves out when they are zero or false: shown as such once the section
    // they belong to is there.
    let section_here = |path: &str| get(state, path).is_some();
    let or_default = |here: bool, v: Option<String>, default: &str| {
        v.or_else(|| here.then(|| default.to_owned()))
    };
    let game_here = section_here("game");
    let qt = "vehicle.state.quantum_travel";
    let qt_here = section_here(qt);
    let vitals_here = section_here("actor.vitals");
    let env_here = section_here("actor.environment");

    vec![
        Group {
            title: "Game",
            rows: vec![
                row("State", enum_text(state, "game.state", "GAME_STATE_")),
                row(
                    "Menu open",
                    or_default(game_here, yes_no(flag("game.menu_open")), "No"),
                ),
                row("Mode", text(state, "game.game_mode")),
                row("Shard", text(state, "game.debug.shard_name")),
                row("Shard ID", text(state, "game.debug.shard_id")),
                row(
                    "Ping",
                    with_unit(number(state, "game.debug.network.ping_ms"), 0, " ms"),
                ),
                row(
                    "Packet loss",
                    with_unit(
                        number(state, "game.debug.network.packet_loss_percent"),
                        1,
                        "%",
                    ),
                ),
                row(
                    "Your FPS",
                    with_unit(number(state, "game.debug.fps"), 0, ""),
                ),
                row(
                    "Server FPS",
                    with_unit(number(state, "game.debug.server.fps"), 0, ""),
                ),
            ],
        },
        Group {
            title: "What you're doing",
            rows: vec![row(
                "Operator mode",
                enum_text(state, "actor.state.operator_mode", "ACTOR_OPERATOR_MODE_"),
            )],
        },
        Group {
            title: "Quantum travel",
            rows: vec![
                row(
                    "State",
                    enum_text(state, &format!("{qt}.state"), "QUANTUM_TRAVEL_STATE_"),
                ),
                row(
                    "Destination",
                    text(state, &format!("{qt}.destination.display_name")),
                ),
                row(
                    "ETA",
                    with_unit(number(state, &format!("{qt}.eta_seconds")), 0, " s"),
                ),
                row(
                    "Distance left",
                    with_unit(
                        number(state, &format!("{qt}.remaining_distance_m")).map(|m| m / 1000.0),
                        0,
                        " km",
                    ),
                ),
                row(
                    "Spool",
                    or_default(
                        qt_here,
                        with_unit(
                            number(state, &format!("{qt}.spool_ratio")).map(|r| r * 100.0),
                            0,
                            "%",
                        ),
                        "0%",
                    ),
                ),
            ],
        },
        Group {
            title: "Body",
            rows: vec![
                // 107T: to see how injuries cap health (lower max, or current held below it).
                row(
                    "Health (current / max)",
                    gauge_raw(state, "actor.vitals.health"),
                ),
                row("Hunger", gauge(state, "actor.vitals.hunger", "")),
                row("Thirst", gauge(state, "actor.vitals.thirst", "")),
                row(
                    "Body temperature",
                    gauge(state, "actor.vitals.body_temperature", " °C"),
                ),
                row(
                    "Heart rate",
                    with_unit(number(state, "actor.vitals.heart_rate"), 0, " bpm"),
                ),
                row(
                    "Gravity",
                    with_unit(number(state, "actor.vitals.gravity"), 2, " g"),
                ),
                row(
                    "Pressure",
                    with_unit(number(state, "actor.vitals.pressure"), 2, ""),
                ),
                row(
                    "Intoxication",
                    or_default(
                        vitals_here,
                        with_unit(number(state, "actor.vitals.intoxication_level"), 0, ""),
                        "0",
                    ),
                ),
            ],
        },
        Group {
            title: "Surroundings",
            rows: vec![
                row(
                    "Outside temperature",
                    with_unit(
                        number(state, "actor.environment.external_temperature"),
                        1,
                        " °C",
                    ),
                ),
                row(
                    "Radiation",
                    or_default(
                        env_here,
                        with_unit(
                            number(state, "actor.environment.ambient_radiation_rate"),
                            2,
                            "",
                        ),
                        "0",
                    ),
                ),
                row(
                    "Breathable air",
                    or_default(
                        env_here,
                        yes_no(flag("actor.environment.breathable_atmosphere")),
                        "No",
                    ),
                ),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn shown(groups: &[Group], label: &str) -> Option<String> {
        groups
            .iter()
            .flat_map(|g| &g.rows)
            .find(|r| r.label == label)
            .and_then(|r| r.text.clone())
    }

    #[test]
    fn shows_what_the_game_sent_and_nothing_it_did_not() {
        let mut state = StateModel::default();
        state.ingest(&json!({
            "game": { "state": "GAME_STATE_IN_GAME", "game_mode": "PU",
                      "debug": { "shard_name": "USE1B-042", "network": { "ping_ms": 35.4 } } },
            "actor": {
                "state": { "operator_mode": "ACTOR_OPERATOR_MODE_QUANTUM_NAVIGATION" },
                "vitals": { "hunger": { "current": 40, "max": 100 }, "heart_rate": 72,
                            "health": { "current": 95, "max": 95.5 } }
            },
            "vehicle": { "state": { "quantum_travel": {
                "state": "QUANTUM_TRAVEL_STATE_TRAVELING",
                "destination": { "display_name": "Hurston" },
                "eta_seconds": 42.4, "remaining_distance_m": 1500000.0
            } } }
        }));
        let g = groups(&state);
        assert_eq!(
            shown(&g, "Operator mode").as_deref(),
            Some("Quantum navigation")
        );
        assert_eq!(shown(&g, "Shard").as_deref(), Some("USE1B-042"));
        assert_eq!(shown(&g, "Ping").as_deref(), Some("35 ms"));
        assert_eq!(shown(&g, "Destination").as_deref(), Some("Hurston"));
        assert_eq!(shown(&g, "ETA").as_deref(), Some("42 s"));
        assert_eq!(shown(&g, "Distance left").as_deref(), Some("1500 km"));
        assert_eq!(shown(&g, "Hunger").as_deref(), Some("40.0%"));
        assert_eq!(
            shown(&g, "Health (current / max)").as_deref(),
            Some("95 / 95.5")
        );
        assert_eq!(shown(&g, "Menu open").as_deref(), Some("No"));
        // Not sent: blank, never a made-up value.
        assert_eq!(shown(&g, "Server FPS"), None);
        assert_eq!(shown(&g, "Outside temperature"), None);
        assert_eq!(shown(&g, "Breathable air"), None);
    }

    #[test]
    fn nothing_before_the_game_sends_anything() {
        let g = groups(&StateModel::default());
        assert!(g.iter().flat_map(|g| &g.rows).all(|r| r.text.is_none()));
    }
}
