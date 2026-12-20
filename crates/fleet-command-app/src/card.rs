// 107T Fleet Link: moved here from crates/sc-service/src/fleet/card.rs (Hardpoint), with
// tone_of_text and shield_faces from crates/sc-service/src/portal/status.rs and the card tests from
// crates/sc-service/src/fleet/tests.rs, so the app no longer needs the sc-service crate.
//! The fleet card builder: what this player shares, built from their own game state. The card's
//! shape, its fields and the consent rules are in `fleet-card`, shared with the relay.
//!
//! What goes on a card is capped twice: by what the sender consents to send ([`SendConsent`],
//! field by field) and by what viewers asked for (the subscription). The aUEC balance, keybinds
//! and sequences are never read here.

use std::collections::HashSet;

use serde_json::Value;

pub use fleet_card::card::{
    CARD_SCHEMA, Card, Consent, FIELDS, FieldDef, FieldValue, Fields, Life, Sharing, card_fields,
    detail_fields, field_def,
};
pub use fleet_card::consent::SendConsent;
use fleet_card::consent::sendable;

use fleet_game::js;
use fleet_game::state::values::DASH;
use fleet_game::state::{Freshness, StateModel, read_value, value_def};

use fleet_card::card::{Reading, Tone};

/// How long a member shows RESPAWNED before going back to UP.
pub const RESPAWNED_MS: i64 = 30_000;
/// The game sends no revive event; a downed member whose health is back at or above this is taken
/// as revived. Not checked in game.
pub const REVIVED_AT: f64 = 0.5;

pub const EVENT_SPAWN: &str = "GAME_EVENT_TYPE_ACTOR_SPAWN";
pub const EVENT_DEAD: &str = "GAME_EVENT_TYPE_ACTOR_DEAD";
pub const EVENT_RESPAWN: &str = "GAME_EVENT_TYPE_ACTOR_RESPAWN";
pub const EVENT_DOWNED: &str = "GAME_EVENT_TYPE_ACTOR_DOWNED";

/// Follows the game's spawn, downed, dead and respawn events, frame by frame (the state model
/// keeps only the last events section, so events are read as frames arrive), and the health gauge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LifeTracker {
    life: Life,
    since_ms: i64,
}

impl Default for LifeTracker {
    fn default() -> Self {
        Self {
            life: Life::Up,
            since_ms: 0,
        }
    }
}

impl LifeTracker {
    fn set(&mut self, life: Life, now_ms: i64) {
        if self.life != life {
            self.life = life;
            self.since_ms = now_ms;
        }
    }

    /// The events in one frame, in order.
    pub fn observe_frame(&mut self, frame: &Value, now_ms: i64) {
        let Some(events) = frame
            .get("events")
            .and_then(|e| e.get("events"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for event in events {
            match event.get("type").and_then(Value::as_str) {
                Some(EVENT_SPAWN) => self.set(Life::Up, now_ms),
                Some(EVENT_RESPAWN) => self.set(Life::Respawned, now_ms),
                Some(EVENT_DEAD) => self.set(Life::Dead, now_ms),
                Some(EVENT_DOWNED) if self.life != Life::Dead => self.set(Life::Downed, now_ms),
                _ => {}
            }
        }
    }

    /// The health gauge as a 0..1 fraction, when fresh. Health at zero is downed; a downed member
    /// back at [`REVIVED_AT`] is up. Only a respawn ends DEAD.
    pub fn observe_health(&mut self, health: Option<f64>, now_ms: i64) {
        let Some(health) = health.filter(|h| h.is_finite()) else {
            return;
        };
        match self.life {
            Life::Up | Life::Respawned if health <= 0.0 => self.set(Life::Downed, now_ms),
            Life::Downed if health >= REVIVED_AT => self.set(Life::Up, now_ms),
            _ => {}
        }
    }

    pub fn life(&self, now_ms: i64) -> Life {
        match self.life {
            Life::Respawned if now_ms - self.since_ms >= RESPAWNED_MS => Life::Up,
            life => life,
        }
    }
}

fn dash() -> FieldValue {
    FieldValue::text(DASH, Tone::Unknown)
}

/// Who a card is from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sender {
    pub member: String,
    pub handle: String,
    pub consent: SendConsent,
}

/// A percent value's fraction: the core's own, else the raw number when it is already 0..1
/// (hull health arrives as a 0..1 number).
fn fraction_of(state: &StateModel, id: &str) -> FieldValue {
    let Some(view) = read_value(state, id) else {
        return dash();
    };
    if view.freshness != Freshness::Fresh || view.text == DASH {
        return dash();
    }
    let fraction = view.fraction.or_else(|| {
        let def = value_def(id)?;
        let n = js::to_number(state.read(&def.path, def.fallback.as_ref()).value?);
        (0.0..=1.0).contains(&n).then_some(n)
    });
    match fraction {
        Some(f) => FieldValue {
            text: format!("{}%", js::number_to_string((f * 100.0).round())),
            tone: tone_of_text("x", Some(f), None),
            fraction: Some(f),
            items: None,
        },
        None => FieldValue::text(view.text, Tone::Info),
    }
}

fn text_of(state: &StateModel, id: &str) -> FieldValue {
    match read_value(state, id) {
        Some(view) if view.freshness == Freshness::Fresh && view.text != DASH => {
            let tone = tone_of_text(&view.text, view.fraction, view.on);
            FieldValue::text(view.text, tone)
        }
        _ => dash(),
    }
}

const CAUTIONS: [&str; 10] = [
    "pwr", "wpn", "thr", "shld", "cool", "qdrv", "radr", "prox", "hit", "misl",
];

/// The lit cautions by their short names, NONE when all are clear.
fn cautions(state: &StateModel) -> FieldValue {
    if !state.in_vehicle() {
        return dash();
    }
    let mut lit = Vec::new();
    let mut warning = false;
    for k in CAUTIONS {
        let text = read_value(state, &format!("caution.{k}")).map(|v| v.text);
        match text.as_deref() {
            Some("WARNING") => {
                warning = true;
                lit.push(k.to_uppercase());
            }
            Some("CAUTION") => lit.push(k.to_uppercase()),
            _ => {}
        }
    }
    if lit.is_empty() {
        FieldValue::text("NONE", Tone::Ok)
    } else {
        FieldValue::text(lit.join(" "), if warning { Tone::Bad } else { Tone::Warn })
    }
}

fn weapons_ready(state: &StateModel) -> FieldValue {
    let section = state.read("weapons", None);
    let Some(weapons) = section
        .value
        .filter(|v| section.freshness == Freshness::Fresh && js::truthy(v))
        .and_then(|w| w.get("weapons"))
        .and_then(Value::as_array)
    else {
        return dash();
    };
    let ready = weapons
        .iter()
        .filter(|w| w.get("ready_to_fire").is_some_and(js::truthy))
        .count();
    let tone = match (ready, weapons.len()) {
        (_, 0) | (0, _) => Tone::Off,
        (r, n) if r == n => Tone::Ok,
        _ => Tone::Warn,
    };
    FieldValue::text(format!("{ready}/{}", weapons.len()), tone)
}

fn aboard(state: &StateModel) -> FieldValue {
    if state.in_vehicle() {
        FieldValue::text("IN SHIP", Tone::Ok)
    } else {
        FieldValue::text("NOT IN SHIP", Tone::Off)
    }
}

fn activity(state: &StateModel) -> FieldValue {
    let read = |path| {
        let r = state.read(path, None);
        r.value
            .filter(|_| r.freshness == Freshness::Fresh)
            .and_then(Value::as_str)
    };
    let role = match read("actor.state.crew_role") {
        Some("ACTOR_CREW_ROLE_PILOT") => ", PILOT",
        Some("ACTOR_CREW_ROLE_GUNNER") => ", GUNNER",
        Some("ACTOR_CREW_ROLE_CREW") => ", CREW",
        _ => "",
    };
    match read("actor.state.locomotion") {
        Some("ACTOR_LOCOMOTION_STATE_SEATED") => {
            FieldValue::text(format!("SEATED{role}"), Tone::Info)
        }
        Some("ACTOR_LOCOMOTION_STATE_ON_FOOT") => FieldValue::text("ON FOOT", Tone::Info),
        Some("ACTOR_LOCOMOTION_STATE_EVA") => FieldValue::text("EVA", Tone::Info),
        _ => dash(),
    }
}

fn list(items: Vec<Reading>) -> FieldValue {
    if items.is_empty() {
        return dash();
    }
    FieldValue {
        text: String::new(),
        tone: Tone::Info,
        fraction: None,
        items: Some(items),
    }
}

const POWER: [&str; 9] = [
    "powerplants",
    "engines",
    "weapons",
    "shield_generators",
    "coolers",
    "life_support",
    "gravity_generators",
    "sensors",
    "shield_emitters",
];

fn power(state: &StateModel) -> FieldValue {
    let items = POWER
        .iter()
        .filter_map(|k| read_value(state, &format!("power.{k}")))
        .filter(|v| v.freshness == Freshness::Fresh && v.text != DASH)
        .map(|v| Reading {
            label: v.label.to_owned(),
            tone: tone_of_text(&v.text, v.fraction, v.on),
            text: v.text,
            fraction: None,
        })
        .collect();
    list(items)
}

fn value_of(state: &StateModel, id: &str) -> FieldValue {
    match id {
        "ship.name" => text_of(state, "ship.name"),
        "ship.class" => text_of(state, "ship.class_name"),
        "ship.mode" => text_of(state, "ship.master_mode"),
        "ship.shields" => fraction_of(state, "ship.shields"),
        "ship.hull" => fraction_of(state, "ship.hull"),
        "ship.fuel" => fraction_of(state, "ship.hydrogen_fuel"),
        "ship.quantum" => fraction_of(state, "ship.quantum_fuel"),
        "ship.cautions" => cautions(state),
        "ship.weapons" => weapons_ready(state),
        "ship.aboard" => aboard(state),
        "ship.crew_role" => text_of(state, "actor.crew_role"),
        "ship.seat" => text_of(state, "actor.seat"),
        "char.health" => health(state),
        "char.oxygen" => fraction_of(state, "actor.oxygen"),
        "char.activity" => activity(state),
        "detail.shield_faces" => list(shield_faces(state)),
        "detail.power" => power(state),
        "detail.speed" => text_of(state, "ship.speed"),
        "detail.altitude" => text_of(state, "ship.altitude"),
        _ => dash(),
    }
}

/// Full health for an uninjured player. The game reports an injury only by lowering the gauge's
/// max below this (seen live 2026-12-19: 89.9 / 95.2 while the game's own HUD read 89%).
const FULL_HEALTH: f64 = 100.0;

/// The label of the row the health field carries while injured; the overlay, the Fleet tab and
/// the website look for it.
pub const INJURED: &str = "INJURED";

/// Health out of full health and rounded down, as the game's HUD shows it, not out of the max an
/// injury has lowered. While injured, the text says so and one [`INJURED`] row has the cap.
fn health(state: &StateModel) -> FieldValue {
    let shown = fraction_of(state, "actor.health");
    let part = |name: &str| {
        state
            .read(&format!("actor.vitals.health.{name}"), None)
            .value
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
    };
    // No fraction: not sent, or not recently. The game leaves out a current of zero.
    let (Some(_), Some(max)) = (shown.fraction, part("max")) else {
        return shown;
    };
    let current = part("current").unwrap_or(0.0);
    let percent = |n: f64| (n / max.max(FULL_HEALTH) * 100.0).clamp(0.0, 100.0);
    let mut now = percent(current).floor();
    if current > 0.0 {
        now = now.max(1.0);
    }
    let cap = percent(max).floor();
    let injured = cap < 100.0;
    FieldValue {
        text: if injured {
            format!("{now}%, injured (max {cap}%)")
        } else {
            format!("{now}%")
        },
        tone: tone_of_text("x", Some(now / 100.0), None),
        fraction: Some(now / 100.0),
        items: injured.then(|| {
            vec![Reading {
                label: INJURED.to_owned(),
                text: format!("max {cap}%"),
                tone: Tone::Warn,
                fraction: Some(cap / 100.0),
            }]
        }),
    }
}

/// The health gauge as a 0..1 fraction while the actor section is fresh, for [`LifeTracker`].
/// Out of the current max, so a revived player with a low injury cap still counts as up.
pub fn health_fraction(state: &StateModel) -> Option<f64> {
    read_value(state, "actor.health")
        .filter(|v| v.freshness == Freshness::Fresh)
        .and_then(|v| v.fraction)
}

/// Build the card a sender sends: only fields that are both consented to and `wanted`.
pub fn build_card(
    state: &StateModel,
    life: &LifeTracker,
    now_ms: i64,
    sender: &Sender,
    wanted: &HashSet<&'static str>,
) -> Card {
    let fields = sendable(&sender.consent, |id| wanted.contains(id))
        .map(|f| (f.id, value_of(state, f.id)))
        .collect();
    let sharing = sender.consent.sharing();
    Card {
        schema: CARD_SCHEMA,
        member: sender.member.clone(),
        handle: sender.handle.clone(),
        sharing,
        state: sharing.character.then(|| life.life(now_ms)),
        fields: Fields(fields),
    }
}

// From Hardpoint's status page (crates/sc-service/src/portal/status.rs).

pub fn tone_of_text(text: &str, fraction: Option<f64>, on: Option<bool>) -> Tone {
    match text {
        DASH => Tone::Unknown,
        "WARNING" => Tone::Bad,
        "CAUTION" => Tone::Warn,
        "OK" => Tone::Ok,
        "OFF" => Tone::Off,
        _ => match (on, fraction) {
            (Some(true), _) => Tone::Ok,
            (Some(false), _) => Tone::Off,
            (None, Some(f)) if f >= 0.5 => Tone::Ok,
            (None, Some(f)) if f >= 0.25 => Tone::Warn,
            (None, Some(_)) => Tone::Bad,
            (None, None) => Tone::Info,
        },
    }
}

/// Per-face shield levels, each that face's own 0..1 fraction (not its share of the total), shown
/// as a percent. With four faces the game sends front, back, left, right (Corsair, PTU, 22 Nov; left
/// by elimination); other counts are numbered. None out of a ship.
pub fn shield_faces(state: &StateModel) -> Vec<Reading> {
    if !state.in_vehicle() {
        return vec![];
    }
    let Some(Value::Array(faces)) = state.read("vehicle.state.shields.faces", None).value else {
        return vec![];
    };
    const FACE_LABELS: [&str; 4] = ["Front", "Back", "Left", "Right"];
    let named = faces.len() == 4;
    faces
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let n = js::to_number(f);
            let fraction = (0.0..=1.0).contains(&n).then_some(n);
            let text = fraction.map_or_else(
                || js::number_to_string(n),
                |f| format!("{}%", js::number_to_string((f * 100.0).round())),
            );
            Reading {
                label: if named {
                    FACE_LABELS[i].to_string()
                } else {
                    format!("Face {}", i + 1)
                },
                text,
                tone: tone_of_text("x", fraction, None),
                fraction,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use serde_json::{Value, json};

    use fleet_game::state::StateModel;

    use super::*;

    fn to_text(card: &Card) -> String {
        serde_json::to_string(card).unwrap()
    }

    fn frame() -> Value {
        json!({
            "vehicle": { "state": {
                "name": "Test ship",
                "health": 0.8,
                "master_mode": { "mode": "VEHICLE_MASTER_MODE_SCM" },
                "flight": { "instruments": { "speed": 120, "hydrogen_fuel": 0.5, "quantum_fuel": 0.2, "altitude": 1500 } },
                "shields": { "level": 0.9, "faces": [1, 0.5, 0.2, 0.9] },
                "power": { "engines": true, "weapons": false },
                "annunciators": {
                    "hit": "ANNUNCIATOR_STATE_MAJOR_FLASHING",
                    "qdrv": "ANNUNCIATOR_STATE_MINOR_ON",
                    "pwr": "ANNUNCIATOR_STATE_NOMINAL",
                },
            } },
            "weapons": { "weapons": [
                { "name": "Gun 1", "is_powered": true, "ready_to_fire": true },
                { "name": "Gun 2", "is_powered": true },
            ] },
            "actor": {
                "vitals": { "health": { "current": 70, "max": 100 }, "oxygen": { "current": 1, "max": 1 } },
                "state": { "locomotion": "ACTOR_LOCOMOTION_STATE_SEATED", "crew_role": "ACTOR_CREW_ROLE_PILOT", "uec_balance": "123456" },
            },
        })
    }

    fn state_of(frame: &Value) -> StateModel {
        let mut state = StateModel::default();
        state.ingest(frame);
        state
    }

    fn sender(sharing: Sharing) -> Sender {
        Sender {
            member: "m-1".to_owned(),
            handle: "Tester".to_owned(),
            consent: SendConsent::groups(sharing),
        }
    }

    fn all_fields() -> HashSet<&'static str> {
        FIELDS.iter().map(|f| f.id).collect()
    }

    #[test]
    fn health_is_out_of_full_health_and_an_injury_shows() {
        let of = |gauge: Value| {
            value_of(
                &state_of(&json!({ "actor": { "vitals": { "health": gauge } } })),
                "char.health",
            )
        };
        // As seen live: the game's HUD read 89%.
        let hurt = of(json!({ "current": 89.9, "max": 95.2 }));
        assert_eq!(hurt.text, "89%, injured (max 95%)");
        assert_eq!(hurt.fraction, Some(0.89));
        let rows = hurt.items.unwrap();
        assert_eq!((rows.len(), rows[0].label.as_str()), (1, INJURED));
        assert_eq!(rows[0].text, "max 95%");
        // At the cap: not 100%.
        assert_eq!(
            of(json!({ "current": 95.2, "max": 95.2 })).fraction,
            Some(0.95)
        );
        // Plain damage is not an injury.
        let damaged = of(json!({ "current": 60, "max": 100 }));
        assert_eq!((damaged.text.as_str(), damaged.items), ("60%", None));
        // Barely alive is not 0%; a left-out current is.
        assert_eq!(of(json!({ "current": 0.4, "max": 100 })).text, "1%");
        assert_eq!(of(json!({ "max": 100 })).text, "0%");
        assert_eq!(of(json!({})).text, DASH);
    }

    #[test]
    fn builds_a_card_from_the_game_state() {
        let state = state_of(&frame());
        let card = build_card(
            &state,
            &LifeTracker::default(),
            0,
            &sender(Sharing::ALL),
            &all_fields(),
        );
        assert_eq!(card.schema, 1);
        assert_eq!(card.state, Some(Life::Up));
        let f = |id| card.fields.get(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(f("ship.name").text, "Test ship");
        assert_eq!(f("ship.mode").text, "SCM");
        assert_eq!(f("ship.shields").fraction, Some(0.9));
        assert_eq!(f("ship.shields").text, "90%");
        // Hull arrives as a plain 0..1 number.
        assert_eq!(f("ship.hull").text, "80%");
        assert_eq!(f("ship.hull").fraction, Some(0.8));
        assert_eq!(f("ship.fuel").text, "50%");
        assert_eq!(f("ship.quantum").tone, Tone::Bad);
        assert_eq!(f("ship.cautions").text, "QDRV HIT");
        assert_eq!(f("ship.cautions").tone, Tone::Bad);
        assert_eq!(f("ship.weapons").text, "1/2");
        assert_eq!(f("ship.weapons").tone, Tone::Warn);
        assert_eq!(f("ship.aboard").text, "IN SHIP");
        assert_eq!(f("char.health").text, "70%");
        assert_eq!(f("char.oxygen").fraction, Some(1.0));
        assert_eq!(f("char.activity").text, "SEATED, PILOT");
        assert_eq!(f("detail.shield_faces").items.as_ref().unwrap().len(), 4);
        let power = f("detail.power").items.clone().unwrap();
        assert!(
            power
                .iter()
                .any(|r| r.label == "Engines power" && r.text == "ON")
        );
        assert_eq!(f("detail.speed").text, "120 m/s");
        // Fields in display order, and never the balance.
        let ids: Vec<&str> = card.fields.0.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, FIELDS.iter().map(|f| f.id).collect::<Vec<_>>());
        let text = to_text(&card);
        assert!(!text.contains("123456") && !text.contains("uec"), "{text}");
    }

    #[test]
    fn the_card_names_the_ship_as_the_dashboard_does() {
        let mut state = state_of(&json!({ "vehicle": { "state": {
            "name": "DRAK_Corsair_877723283935", "class_name": "DRAK_Corsair" } } }));
        let name = |state: &StateModel| {
            let card = build_card(
                state,
                &LifeTracker::default(),
                0,
                &sender(Sharing::ALL),
                &all_fields(),
            );
            card.fields.get("ship.name").unwrap().text.clone()
        };
        assert_eq!(name(&state), "Drake Corsair");
        state.set_ship_names(std::collections::HashMap::from([(
            "DRAK_Corsair".to_owned(),
            "Old Betsy".to_owned(),
        )]));
        assert_eq!(name(&state), "Old Betsy");
    }

    #[test]
    fn a_card_carries_only_what_the_sender_allows_and_the_viewer_wants() {
        let state = state_of(&frame());
        let life = LifeTracker::default();
        let ship_only = Sharing {
            ship: true,
            ..Sharing::default()
        };
        let card = build_card(&state, &life, 0, &sender(ship_only), &all_fields());
        assert_eq!(card.state, None);
        assert!(card.fields.0.iter().all(|(id, _)| id.starts_with("ship.")));
        assert!(!to_text(&card).contains("\"state\""));

        let nothing = build_card(&state, &life, 0, &sender(Sharing::default()), &all_fields());
        assert!(nothing.fields.0.is_empty() && nothing.state.is_none());

        // The viewer's card fields: no detail unless a detail view asked for it.
        let wanted: HashSet<_> = ["ship.hull", "char.health"].into();
        let card = build_card(&state, &life, 0, &sender(Sharing::ALL), &wanted);
        let ids: Vec<&str> = card.fields.0.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, ["ship.hull", "char.health"]);
    }

    #[test]
    fn a_card_carries_only_the_single_fields_consented_to() {
        let state = state_of(&frame());
        let mut consent = SendConsent::none();
        consent.set("ship.hull", true);
        consent.set("char.health", true);
        let s = Sender {
            consent,
            ..sender(Sharing::default())
        };
        let card = build_card(&state, &LifeTracker::default(), 0, &s, &all_fields());
        let ids: Vec<&str> = card.fields.ids().collect();
        assert_eq!(ids, ["ship.hull", "char.health"]);
        assert!(card.sharing.ship && card.sharing.character && !card.sharing.detail);
        assert_eq!(card.state, Some(Life::Up));
        assert!(card.check().is_ok());
    }

    #[test]
    fn out_of_a_ship_the_ship_fields_are_dashes() {
        let mut f = frame();
        f.as_object_mut().unwrap().remove("vehicle");
        f["actor"]["state"]["locomotion"] = json!("ACTOR_LOCOMOTION_STATE_ON_FOOT");
        let card = build_card(
            &state_of(&f),
            &LifeTracker::default(),
            0,
            &sender(Sharing::ALL),
            &all_fields(),
        );
        let f = |id| card.fields.get(id).unwrap().clone();
        assert_eq!(f("ship.shields").text, "\u{2014}");
        assert_eq!(f("ship.shields").tone, Tone::Unknown);
        assert_eq!(f("ship.cautions").text, "\u{2014}");
        assert_eq!(f("ship.aboard").text, "NOT IN SHIP");
        assert_eq!(f("char.activity").text, "ON FOOT");
        assert_eq!(f("char.health").text, "70%");
    }

    fn events(types: &[&str]) -> Value {
        let list: Vec<Value> = types.iter().map(|t| json!({ "type": t })).collect();
        json!({ "events": { "events": list } })
    }

    #[test]
    fn the_state_follows_game_events_and_health() {
        let mut life = LifeTracker::default();
        assert_eq!(life.life(0), Life::Up);
        life.observe_frame(&events(&[EVENT_DOWNED]), 1_000);
        assert_eq!(life.life(1_000), Life::Downed);
        // Health back up is taken as revived.
        life.observe_health(Some(0.3), 2_000);
        assert_eq!(life.life(2_000), Life::Downed);
        life.observe_health(Some(0.5), 3_000);
        assert_eq!(life.life(3_000), Life::Up);
        // Health at zero is downed, then dead stays dead whatever the health and a later downed.
        life.observe_health(Some(0.0), 4_000);
        assert_eq!(life.life(4_000), Life::Downed);
        life.observe_frame(&events(&[EVENT_DEAD, EVENT_DOWNED]), 5_000);
        assert_eq!(life.life(5_000), Life::Dead);
        life.observe_health(Some(1.0), 6_000);
        assert_eq!(life.life(6_000), Life::Dead);
        // Respawned for a while, then up.
        life.observe_frame(&events(&[EVENT_RESPAWN]), 7_000);
        assert_eq!(life.life(7_000), Life::Respawned);
        assert_eq!(life.life(7_000 + RESPAWNED_MS - 1), Life::Respawned);
        assert_eq!(life.life(7_000 + RESPAWNED_MS), Life::Up);
        // Spawn is up; other events and frames without events change nothing.
        life.observe_frame(&events(&[EVENT_DEAD, EVENT_SPAWN]), 50_000);
        assert_eq!(life.life(50_000), Life::Up);
        life.observe_frame(&events(&["GAME_EVENT_TYPE_ACTOR_ENTER_SEAT"]), 51_000);
        life.observe_frame(&frame(), 51_000);
        life.observe_health(None, 51_000);
        assert_eq!(life.life(51_000), Life::Up);
    }
}
