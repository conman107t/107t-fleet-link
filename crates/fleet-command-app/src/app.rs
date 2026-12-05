// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The app's state, shared by the control page and the sender: the login, what the player
//! sends, and the session they joined.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use fleet_proto::card::{Card, FieldValue, Fields, Tone, card_fields};
use fleet_proto::consent::{Subscription, filter_card};
use sc_core::ControlCore;
use sc_core::state::StateModel;
use sc_core::state::values::DASH;
use sc_service::fleet::card::{LifeTracker, Sender, build_card, health_fraction};
use serde::Serialize;
use tokio::sync::watch;

use crate::login::PendingLogin;
use crate::settings::{self, Settings};
use crate::site::{Account, Site};
use crate::vault::Vault;

/// The session the player joined.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    pub core: Arc<ControlCore>,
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
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl App {
    pub fn new(
        site: Site,
        core: Arc<ControlCore>,
        vault: Vault,
        settings_path: PathBuf,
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
        })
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
        life.observe_health(health_fraction(&state), now);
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
        let (stop_tx, stop_rx) = watch::channel(false);
        *lock(&self.sender) = Some(stop_tx);
        let _ = self.link.send(LinkView::Connecting {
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
        let _ = self.link.send(next);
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
