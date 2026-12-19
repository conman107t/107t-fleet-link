// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The app's state, shared by the control page and the sender: the login, what the player
//! sends, and the session they joined.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::card::{EVENT_RESPAWN, LifeTracker, REVIVED_AT, Sender, build_card, health_fraction};
use fleet_card::card::{Card, FieldValue, Fields, Life, Tone, card_fields};
use fleet_card::consent::{Subscription, filter_card};
use fleet_game::GameClient;
use fleet_game::TelemetryCore;
use fleet_game::state::Freshness;
use fleet_game::state::StateModel;
use fleet_game::state::values::DASH;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::board::Board;
use crate::login::PendingLogin;
use crate::settings::{self, Overlay, Settings};
use crate::site::{Account, Site};
use crate::vault::Vault;

/// The session the player joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Target {
    pub guild: String,
    pub guild_name: String,
    pub session: String,
    pub session_name: String,
}

/// How the connection to the session is doing, for the control page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum LinkView {
    /// Not in a session.
    Off,
    Connecting {
        target: Target,
        attempt: u32,
    },
    Live {
        target: Target,
    },
    /// Stopped for a reason the player should see (ended, no access, logged out).
    Stopped {
        target: Target,
        reason: String,
    },
}

pub struct App {
    pub site: Site,
    pub core: Arc<TelemetryCore>,
    pub vault: Vault,
    settings_path: PathBuf,
    settings: Mutex<Settings>,
    pub pending: Mutex<Option<PendingLogin>>,
    account: Mutex<Option<Account>>,
    pub link: watch::Sender<LinkView>,
    /// Set to stop the current sender; a new join replaces it.
    sender: Mutex<Option<watch::Sender<bool>>>,
    /// Follows the player's state from the game's events while the app runs.
    pub life: Arc<Mutex<LifeTracker>>,
    /// Ends DEAD when the game sends no respawn event (see [`AfterDeath`]).
    after_death: Mutex<AfterDeath>,
    /// The joined session as the relay shows it, for the board view and the overlay.
    pub board: Mutex<Board>,
    /// Organizer actions waiting for the relay connection, while there is one.
    pub outbox: Mutex<Option<tokio::sync::mpsc::Sender<String>>>,
    /// The overlay is being dragged into place (it takes the mouse until "Done"). Not saved.
    pub overlay_moving: std::sync::atomic::AtomicBool,
    /// The live game connection, for its passphrase; `None` while playing a recording.
    pub game: Option<Arc<GameClient>>,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn new(
        site: Site,
        core: Arc<TelemetryCore>,
        vault: Vault,
        settings_path: PathBuf,
        game: Option<Arc<GameClient>>,
    ) -> Arc<Self> {
        let settings = settings::load(&settings_path);
        let account = vault.load();
        let (link, _) = watch::channel(LinkView::Off);
        Arc::new(Self {
            site,
            core,
            vault,
            settings_path,
            settings: Mutex::new(settings),
            pending: Mutex::new(None),
            account: Mutex::new(account),
            link,
            sender: Mutex::new(None),
            life: Arc::new(Mutex::new(LifeTracker::default())),
            after_death: Mutex::new(AfterDeath::default()),
            board: Mutex::new(Board::default()),
            outbox: Mutex::new(None),
            overlay_moving: std::sync::atomic::AtomicBool::new(false),
            game,
        })
    }

    /// Sets the game's telemetry passphrase (pasted by the player) and saves it, or forgets it.
    pub fn set_passphrase(&self, passphrase: Option<&str>) -> Result<(), String> {
        let Some(game) = &self.game else {
            return Err("not reading the game (a recording is playing)".to_owned());
        };
        game.set_passphrase(passphrase).map_err(|e| e.to_string())?;
        self.vault.set_passphrase(passphrase);
        tracing::info!(
            "game passphrase {}",
            if passphrase.is_some() {
                "set"
            } else {
                "cleared"
            }
        );
        Ok(())
    }

    pub fn account(&self) -> Option<Account> {
        let mut account = lock(&self.account);
        if account
            .as_ref()
            .is_some_and(|a| a.expires <= crate::now_secs())
        {
            *account = None;
        }
        account.clone()
    }

    /// The website kept the login alive until `expires`: remember that, here and in the vault.
    /// Only ever later, and only for the login that asked (not one replaced meanwhile).
    pub fn extend_account(&self, credential: &str, expires: i64) {
        let mut account = lock(&self.account);
        if let Some(a) = account.as_mut()
            && a.credential == credential
            && expires > a.expires
        {
            a.expires = expires;
            self.vault.save(a);
        }
    }

    pub fn set_account(&self, account: Account) {
        self.vault.save(&account);
        *lock(&self.account) = Some(account);
    }

    /// Forgets the login here (and stops sending). The website is told separately.
    pub fn forget_account(&self) {
        self.vault.clear();
        *lock(&self.account) = None;
        self.leave_with(Some("logged out"));
    }

    pub fn settings(&self) -> Settings {
        lock(&self.settings).clone()
    }

    pub fn set_fields(&self, ids: &[String]) {
        let mut s = lock(&self.settings);
        s.set_fields(ids.iter().map(String::as_str));
        if let Err(e) = settings::save(&self.settings_path, &s) {
            tracing::warn!("could not save settings: {e}");
        }
    }

    /// Keeps the session for the Rejoin button on the setup checklist.
    fn remember_session(&self, target: &Target) {
        let mut s = lock(&self.settings);
        if s.last_session.as_ref() == Some(target) {
            return;
        }
        s.last_session = Some(target.clone());
        if let Err(e) = settings::save(&self.settings_path, &s) {
            tracing::warn!("could not save settings: {e}");
        }
    }

    /// Changes the overlay's settings (the window follows them within a second).
    pub fn set_overlay(&self, overlay: Overlay) {
        let mut s = lock(&self.settings);
        s.overlay = overlay.checked();
        if let Err(e) = settings::save(&self.settings_path, &s) {
            tracing::warn!("could not save settings: {e}");
        }
    }

    /// The board view and the overlay's data: the session as the relay shows it, with this
    /// player's own card in it.
    pub fn board_view(&self) -> serde_json::Value {
        let own = self
            .account()
            .and_then(|a| serde_json::to_value(self.card(&a.name)).ok());
        lock(&self.board).view(own)
    }

    /// An organizer action from the Fleet tab, sent to the relay over the session connection.
    /// The relay refuses it unless the player is one of the session's organizers.
    pub fn fleet_action(
        &self,
        req: &serde_json::Value,
    ) -> Result<Vec<serde_json::Value>, &'static str> {
        let msgs = lock(&self.board).action(req)?;
        let outbox = lock(&self.outbox);
        let tx = outbox.as_ref().ok_or("not connected to the session")?;
        // All or nothing: a group and its subgroups move together.
        if tx.capacity() < msgs.len() {
            return Err("too many changes at once; try again");
        }
        for msg in &msgs {
            tx.try_send(msg.to_string())
                .map_err(|_| "too many changes at once; try again")?;
        }
        Ok(msgs)
    }

    /// This player's card right now: only fields they chose to send, built by Hardpoint's card
    /// builder and passed through the same last-guard filter.
    pub fn card(&self, handle: &str) -> Card {
        let consent = lock(&self.settings).consent.clone();
        let wanted = Subscription::of(card_fields().map(|f| f.id));
        let fields: HashSet<&'static str> = wanted.fields.iter().copied().collect();
        let now = crate::now_ms();
        let mut life = lock(&self.life);
        let state = self
            .core
            .state()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let health = health_fraction(&state);
        life.observe_health(health, now);
        if lock(&self.after_death).respawned(life.life(now), place_of(&state), health) {
            // The same path as the game's own respawn event: RESPAWNED, then UP after 30 s.
            let respawn =
                serde_json::json!({ "events": { "events": [{ "type": EVENT_RESPAWN }] } });
            life.observe_frame(&respawn, now);
            tracing::info!("respawn seen without a respawn event: DEAD cleared");
        }
        let sender = Sender {
            // The relay replaces these with the Discord id and name from the token.
            member: "me".to_owned(),
            handle: if handle.is_empty() {
                "Me".to_owned()
            } else {
                handle.to_owned()
            },
            consent: consent.clone(),
        };
        let mut card = build_card(&state, &life, now, &sender, &fields);
        hide_unreported(&mut card.fields, &state);
        drop(state);
        drop(life);
        filter_card(&mut card, &consent, &wanted);
        card
    }

    /// Starts sending to a session, replacing any session joined before.
    pub fn join(self: &Arc<Self>, target: Target) {
        self.leave_with(None);
        self.remember_session(&target);
        let (stop_tx, stop_rx) = watch::channel(false);
        *lock(&self.sender) = Some(stop_tx);
        let _ = self.link.send_replace(LinkView::Connecting {
            target: target.clone(),
            attempt: 1,
        });
        tokio::spawn(crate::sender::run(Arc::clone(self), target, stop_rx));
    }

    pub fn leave(&self) {
        self.leave_with(None);
    }

    fn leave_with(&self, reason: Option<&str>) {
        if let Some(stop) = lock(&self.sender).take() {
            let _ = stop.send(true);
        }
        *lock(&self.board) = Board::default();
        let next = match (&*self.link.borrow(), reason) {
            (
                LinkView::Connecting { target, .. }
                | LinkView::Live { target }
                | LinkView::Stopped { target, .. },
                Some(reason),
            ) => LinkView::Stopped {
                target: target.clone(),
                reason: reason.to_owned(),
            },
            _ => LinkView::Off,
        };
        let _ = self.link.send_replace(next);
    }
}

/// Where the player's character is: how it moves (seated, on foot, EVA), the seat's name and the
/// crew role (pilot, gunner...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub locomotion: String,
    pub seat: Option<String>,
    pub role: Option<String>,
}

/// The character's place from fresh game state, if the game is reporting it.
fn place_of(state: &StateModel) -> Option<Place> {
    let text = |path: &str| {
        let r = state.read(path, None);
        r.value
            .filter(|_| r.freshness == Freshness::Fresh)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    Some(Place {
        locomotion: text("actor.state.locomotion")?,
        seat: text("actor.state.seat_name"),
        role: text("actor.state.crew_role"),
    })
}

/// The game does not always send a respawn event: waking up in a hospital med bed left players
/// shown DEAD. So the app notes where the character was when DEAD began and takes them as
/// respawned at any change after that: seated, on foot, EVA, another seat or another crew role.
/// One guard: while the game reports health at zero (a body), it stays DEAD. Dying in a pilot
/// seat and waking in a med bed counts, because the seat changes.
#[derive(Debug, Default)]
pub struct AfterDeath {
    /// `Some` while DEAD: where the character was when it began (`None` inside if unknown).
    at_death: Option<Option<Place>>,
}

impl AfterDeath {
    /// Whether to take the player as respawned now.
    pub fn respawned(&mut self, life: Life, place: Option<Place>, health: Option<f64>) -> bool {
        if life != Life::Dead {
            self.at_death = None;
            return false;
        }
        let Some(at_death) = &self.at_death else {
            self.at_death = Some(place);
            return false;
        };
        let Some(now) = place else {
            return false;
        };
        let moved = at_death.as_ref() != Some(&now);
        // Unknown health does not block; health known to be low does.
        let alive = health.is_none_or(|h| h >= REVIVED_AT);
        if moved && alive {
            self.at_death = None;
            return true;
        }
        false
    }
}

/// Card fields whose game value can be left out entirely, with where the game puts them.
/// Star Citizen 4.x does not send hull health or shields at all; 5.0 does.
const MAY_BE_UNREPORTED: [(&str, &str); 2] = [
    ("ship.hull", "vehicle.state.health"),
    ("ship.shields", "vehicle.state.shields"),
];

/// Hardpoint's state model reads a value the game left out as 0, which would show as an empty
/// hull or shield bar ("wrecked") on 4.x. A value the game does not send at all is sent as
/// "no value" instead, so the board shows no bar. A value the game does send is kept, 0 too.
/// (Edge case: the format leaves out a hull of exactly 0, so a destroyed hull shows no bar.)
fn hide_unreported(fields: &mut Fields, state: &StateModel) {
    for (id, value) in &mut fields.0 {
        let unreported = MAY_BE_UNREPORTED
            .iter()
            .any(|(field, path)| field == id && state.read(path, None).value.is_none());
        if unreported {
            *value = FieldValue::text(DASH, Tone::Unknown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bar(fraction: f64) -> FieldValue {
        FieldValue {
            text: "0%".to_owned(),
            tone: Tone::Bad,
            fraction: Some(fraction),
            items: None,
        }
    }

    fn after(frame: serde_json::Value) -> Fields {
        let mut state = StateModel::default();
        state.ingest(&frame);
        let mut fields = Fields(vec![
            ("ship.name", FieldValue::text("Cutlass Black", Tone::Info)),
            ("ship.shields", bar(0.0)),
            ("ship.hull", bar(0.0)),
        ]);
        hide_unreported(&mut fields, &state);
        fields
    }

    const SEATED: &str = "ACTOR_LOCOMOTION_STATE_SEATED";
    const ON_FOOT: &str = "ACTOR_LOCOMOTION_STATE_ON_FOOT";
    const EVA: &str = "ACTOR_LOCOMOTION_STATE_EVA";

    fn place(locomotion: &str, seat: Option<&str>, role: Option<&str>) -> Option<Place> {
        Some(Place {
            locomotion: locomotion.to_owned(),
            seat: seat.map(str::to_owned),
            role: role.map(str::to_owned),
        })
    }

    #[test]
    fn a_med_bed_after_dying_in_a_pilot_seat_ends_dead() {
        let mut w = AfterDeath::default();
        let pilot = place(SEATED, Some("Pilot"), Some("ACTOR_CREW_ROLE_PILOT"));
        assert!(!w.respawned(Life::Dead, pilot.clone(), Some(0.0)));
        // The body stays put: still dead.
        assert!(!w.respawned(Life::Dead, pilot, Some(0.0)));
        // Awake in a med bed.
        assert!(w.respawned(Life::Dead, place(SEATED, Some("Med bed"), None), Some(1.0)));
    }

    #[test]
    fn any_change_counts_unless_health_reads_zero() {
        let mut w = AfterDeath::default();
        assert!(!w.respawned(Life::Dead, place(SEATED, Some("Pilot"), None), Some(0.0)));
        // A body moving with health at zero stays dead.
        assert!(!w.respawned(Life::Dead, place(ON_FOOT, None, None), Some(0.0)));
        // No place reported: nothing to go on.
        assert!(!w.respawned(Life::Dead, None, Some(1.0)));
        // EVA with no health reading counts.
        assert!(w.respawned(Life::Dead, place(EVA, None, None), None));
    }

    #[test]
    fn a_new_crew_role_counts_and_leaving_dead_resets() {
        let mut w = AfterDeath::default();
        assert!(!w.respawned(Life::Dead, place(SEATED, Some("Seat"), None), None));
        assert!(w.respawned(
            Life::Dead,
            place(SEATED, Some("Seat"), Some("ACTOR_CREW_ROLE_PILOT")),
            Some(0.9)
        ));
        // Not dead: nothing to do, and the next death starts fresh.
        assert!(!w.respawned(Life::Up, place(ON_FOOT, None, None), Some(1.0)));
        assert!(!w.respawned(Life::Dead, place(ON_FOOT, None, None), Some(1.0)));
    }

    #[test]
    fn values_a_4x_game_does_not_send_show_no_bar() {
        let fields = after(json!({ "vehicle": { "state": { "name": "Cutlass Black" } } }));
        for id in ["ship.shields", "ship.hull"] {
            let v = fields.get(id).unwrap();
            assert_eq!((v.text.as_str(), v.fraction), (DASH, None), "{id}");
        }
        assert_eq!(fields.get("ship.name").unwrap().text, "Cutlass Black");
    }

    #[test]
    fn values_the_game_sends_are_kept_even_at_zero() {
        let fields = after(json!({ "vehicle": { "state": {
            "name": "Cutlass Black", "health": 0.4, "shields": { "faces": [0.0, 0.0] },
        } } }));
        // Shields down to 0 (the level left out, the shields message there) still shows a bar.
        assert_eq!(fields.get("ship.shields").unwrap().fraction, Some(0.0));
        assert_eq!(fields.get("ship.hull").unwrap().fraction, Some(0.0));
    }
}
