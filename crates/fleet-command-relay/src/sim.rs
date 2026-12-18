// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Simulated players for TEST sessions. A session the website created with `test_players` set
//! gets that many made-up players, played by the relay itself while the session is live: they
//! fly, take damage, go down, die and respawn, as `tools/fleet-command-sim` does from outside.
//! They exist only in the relay's memory and only in their own session; nothing about them is
//! stored. No real player's data is involved.

use fleet_proto::Card;
use serde_json::{Value, json};

/// At most this many simulated players in one session.
pub const MAX_TEST_PLAYERS: u8 = 20;

/// Simulated players' ids: 19-digit Discord-style ids dated 2030 by Discord's id clock, so none
/// can be a real account's yet, and they pass the relay's member-id checks.
const ID_BASE: u64 = 1_999_999_999_999_999_000;

/// Names on the board say SIM, so nobody mistakes them for people.
const ROSTER: [(&str, &str, &str, &str, &str); 10] = [
    (
        "Vex",
        "Anvil Carrack",
        "ANVL_Carrack",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Halloway",
        "Anvil Carrack",
        "ANVL_Carrack",
        "GUNNER",
        "Remote turret 1",
    ),
    (
        "Mags",
        "Drake Cutlass Black",
        "DRAK_Cutlass_Black",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Rook",
        "Aegis Gladius",
        "AEGS_Gladius",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Juno",
        "Esperia Prowler Utility",
        "ESPR_Prowler_Utility",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Tamsin",
        "Esperia Prowler Utility",
        "ESPR_Prowler_Utility",
        "CREW",
        "Co-pilot seat",
    ),
    (
        "Okafor",
        "RSI Constellation Andromeda",
        "RSI_Constellation_Andromeda",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Bishop",
        "RSI Constellation Andromeda",
        "RSI_Constellation_Andromeda",
        "GUNNER",
        "Top turret",
    ),
    (
        "Quill",
        "MISC Prospector",
        "MISC_Prospector",
        "PILOT",
        "Pilot seat",
    ),
    (
        "Sable",
        "Aegis Hammerhead",
        "AEGS_Hammerhead",
        "GUNNER",
        "Turret 3",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Life {
    Up,
    Downed,
    Dead,
    Respawned,
}

impl Life {
    fn word(self) -> &'static str {
        match self {
            Self::Up => "UP",
            Self::Downed => "DOWNED",
            Self::Dead => "DEAD",
            Self::Respawned => "RESPAWNED",
        }
    }
}

#[derive(Debug, Clone)]
struct Player {
    id: String,
    name: String,
    ship: &'static str,
    class: &'static str,
    role: &'static str,
    seat: &'static str,
    health: f64,
    shields: f64,
    hull: f64,
    fuel: f64,
    quantum: f64,
    life: Life,
    aboard: bool,
    combat: bool,
    ticks: u32,
}

/// The simulated players of one session.
#[derive(Debug, Clone)]
pub struct Sim {
    players: Vec<Player>,
    rng: u64,
}

fn clamp(n: f64) -> f64 {
    n.clamp(0.0, 1.0)
}

fn fraction(f: f64) -> Value {
    let tone = if f >= 0.5 {
        "ok"
    } else if f >= 0.25 {
        "warn"
    } else {
        "bad"
    };
    json!({ "text": format!("{}%", (f * 100.0).round()), "tone": tone, "fraction": (f * 1000.0).round() / 1000.0 })
}

fn text(t: &str, tone: &str) -> Value {
    json!({ "text": t, "tone": tone })
}

impl Sim {
    /// `count` players (capped at [`MAX_TEST_PLAYERS`]); `seed` varies their starting fuel and
    /// what happens to them.
    pub fn new(count: u8, seed: u64) -> Self {
        let mut sim = Self {
            players: Vec::new(),
            rng: seed | 1,
        };
        for i in 0..usize::from(count.min(MAX_TEST_PLAYERS)) {
            let (name, ship, class, role, seat) = ROSTER[i % ROSTER.len()];
            let name = if i < ROSTER.len() {
                format!("SIM {name}")
            } else {
                format!("SIM {name} {}", i / ROSTER.len() + 1)
            };
            let fuel = 0.6 + sim.random() * 0.4;
            let quantum = 0.5 + sim.random() * 0.5;
            sim.players.push(Player {
                id: (ID_BASE + i as u64 + 1).to_string(),
                name,
                ship,
                class,
                role,
                seat,
                health: 1.0,
                shields: 1.0,
                hull: 1.0,
                fuel,
                quantum,
                life: Life::Up,
                aboard: true,
                combat: i % 3 == 1,
                ticks: 0,
            });
        }
        sim
    }

    /// xorshift64*: varied enough for a simulation, and no dependency.
    fn random(&mut self) -> f64 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        let n = self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (n >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Every player's id and name, for the member list.
    pub fn members(&self) -> impl Iterator<Item = (&str, &str)> {
        self.players
            .iter()
            .map(|p| (p.id.as_str(), p.name.as_str()))
    }

    /// Whether this id is one of the simulated players.
    pub fn has(&self, id: &str) -> bool {
        self.players.iter().any(|p| p.id == id)
    }

    /// One second of play; returns every player's new card.
    pub fn step(&mut self) -> Vec<Card> {
        for i in 0..self.players.len() {
            let r: [f64; 4] = [self.random(), self.random(), self.random(), self.random()];
            step_player(&mut self.players[i], r);
        }
        self.players.iter().map(card).collect()
    }
}

fn step_player(p: &mut Player, r: [f64; 4]) {
    p.ticks += 1;
    if r[0] < 0.02 {
        p.combat = !p.combat;
    }
    p.fuel = clamp(p.fuel - 0.0015);
    match p.life {
        Life::Up => {
            if p.combat {
                p.shields = clamp(p.shields - r[1] * 0.08);
                if p.shields < 0.1 {
                    p.hull = clamp(p.hull - r[2] * 0.04);
                }
                if r[3] < 0.05 {
                    p.health = clamp(p.health - 0.2);
                }
            } else {
                p.shields = clamp(p.shields + 0.05);
                p.health = clamp(p.health + 0.01);
            }
            if p.health <= 0.2 || p.hull <= 0.15 {
                p.life = Life::Downed;
                p.ticks = 0;
            }
        }
        Life::Downed => {
            p.health = clamp(p.health - 0.01);
            if p.ticks > 20 {
                if r[1] < 0.5 {
                    p.life = Life::Up;
                    p.health = 0.5;
                } else {
                    p.life = Life::Dead;
                    p.health = 0.0;
                }
                p.ticks = 0;
            }
        }
        Life::Dead if p.ticks > 15 => {
            p.life = Life::Respawned;
            p.aboard = false;
            p.health = 1.0;
            p.hull = 1.0;
            p.shields = 1.0;
            p.combat = false;
            p.ticks = 0;
        }
        Life::Respawned if p.ticks > 30 => {
            p.life = Life::Up;
            p.aboard = true;
            p.ticks = 0;
        }
        Life::Dead | Life::Respawned => {}
    }
}

fn card(p: &Player) -> Card {
    let in_ship = p.aboard && p.life != Life::Dead;
    let mut fields = serde_json::Map::new();
    if in_ship {
        let mut cautions = Vec::new();
        if p.shields < 0.25 {
            cautions.push("SHLD");
        }
        if p.hull < 0.5 {
            cautions.push("HIT");
        }
        if p.fuel < 0.2 {
            cautions.push("THR");
        }
        let caution = if cautions.is_empty() {
            text("NONE", "ok")
        } else {
            text(
                &cautions.join(" "),
                if p.hull < 0.3 { "bad" } else { "warn" },
            )
        };
        for (id, value) in [
            ("ship.name", text(p.ship, "info")),
            ("ship.class", text(p.class, "info")),
            (
                "ship.mode",
                text(if p.combat { "SCM" } else { "NAV" }, "info"),
            ),
            ("ship.shields", fraction(p.shields)),
            ("ship.hull", fraction(p.hull)),
            ("ship.fuel", fraction(p.fuel)),
            ("ship.quantum", fraction(p.quantum)),
            ("ship.cautions", caution),
            (
                "ship.weapons",
                if p.role == "CREW" {
                    text("0/0", "off")
                } else {
                    text("4/4", "ok")
                },
            ),
            ("ship.aboard", text("IN SHIP", "ok")),
            ("ship.crew_role", text(p.role, "info")),
            (
                "ship.seat",
                text(
                    &format!("{}_Seat_{}", p.class, p.seat.replace(' ', "_")),
                    "info",
                ),
            ),
        ] {
            fields.insert(id.to_owned(), value);
        }
    } else {
        fields.insert("ship.name".to_owned(), text("\u{2014}", "unknown"));
        fields.insert("ship.aboard".to_owned(), text("NOT IN SHIP", "off"));
        fields.insert("ship.cautions".to_owned(), text("\u{2014}", "unknown"));
    }
    fields.insert("char.health".to_owned(), fraction(p.health));
    fields.insert("char.oxygen".to_owned(), fraction(1.0));
    fields.insert(
        "char.activity".to_owned(),
        if in_ship {
            text(&format!("SEATED, {}", p.role), "info")
        } else {
            text("ON FOOT", "info")
        },
    );
    let card = json!({
        "schema": 1,
        "member": p.id,
        "handle": p.name,
        "sharing": { "ship": true, "character": true, "detail": false },
        "state": p.life.word(),
        "fields": fields,
    });
    serde_json::from_value(card).expect("a simulated card is a valid card")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_players_send_valid_cards_and_go_through_every_state() {
        let mut sim = Sim::new(MAX_TEST_PLAYERS + 5, 42);
        assert_eq!(sim.members().count(), usize::from(MAX_TEST_PLAYERS));
        let ids: Vec<String> = sim.members().map(|(id, _)| id.to_owned()).collect();
        assert!(
            ids.iter()
                .all(|id| id.len() == 19 && id.starts_with("1999999999999999"))
        );
        assert!(sim.members().all(|(_, name)| name.starts_with("SIM ")));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..1200 {
            for card in sim.step() {
                card.check().expect("a valid card");
                assert!(sim.has(&card.member));
                seen.insert(card.state.map(|s| format!("{s:?}")));
            }
        }
        for state in ["Up", "Downed", "Dead", "Respawned"] {
            assert!(seen.contains(&Some(state.to_owned())), "never {state}");
        }
    }
}
