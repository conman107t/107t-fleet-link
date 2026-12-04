// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Where sessions, groups and the layout are kept (design, section 7). Status cards are never
//! stored: they live in the relay's memory only.
//!
//! [`MemoryStore`] is for tests and local runs; the Turso store (the bot's database) comes with
//! the website API (build order, step 2) behind the same [`Store`] trait.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

/// A session is named by its guild and its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SessionKey {
    pub guild: String,
    pub id: String,
}

impl SessionKey {
    pub fn new(guild: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            guild: guild.into(),
            id: id.into(),
        }
    }
}

/// A group's box on the board's grid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// The group it sits inside; one level deep in version 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

/// Everything stored about one session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionData {
    pub guild: String,
    pub id: String,
    pub name: String,
    /// The Discord user id that started it.
    pub created_by: String,
    /// Session organizers: the creator and everyone promoted.
    pub organizers: BTreeSet<String>,
    pub groups: Vec<Group>,
    /// Discord user id to group id; absent means Unassigned.
    pub assignments: BTreeMap<String, String>,
    pub ended: bool,
    /// The next group id's number.
    pub next_group: u32,
}

impl SessionData {
    /// A new, open session with its creator as organizer and no groups.
    pub fn new(guild: &str, id: &str, name: &str, created_by: &str) -> Self {
        Self {
            guild: guild.to_owned(),
            id: id.to_owned(),
            name: name.to_owned(),
            created_by: created_by.to_owned(),
            organizers: BTreeSet::from([created_by.to_owned()]),
            groups: Vec::new(),
            assignments: BTreeMap::new(),
            ended: false,
            next_group: 1,
        }
    }

    pub fn key(&self) -> SessionKey {
        SessionKey::new(&self.guild, &self.id)
    }
}

pub trait Store: Send + Sync + 'static {
    fn load(&self, key: &SessionKey) -> Option<SessionData>;
    fn save(&self, data: &SessionData);
    fn delete(&self, key: &SessionKey);
    fn list(&self) -> Vec<SessionKey>;
}

#[derive(Default)]
pub struct MemoryStore {
    sessions: Mutex<HashMap<SessionKey, SessionData>>,
}

impl MemoryStore {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<SessionKey, SessionData>> {
        self.sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Store for MemoryStore {
    fn load(&self, key: &SessionKey) -> Option<SessionData> {
        self.lock().get(key).cloned()
    }

    fn save(&self, data: &SessionData) {
        self.lock().insert(data.key(), data.clone());
    }

    fn delete(&self, key: &SessionKey) {
        self.lock().remove(key);
    }

    fn list(&self) -> Vec<SessionKey> {
        let mut keys: Vec<_> = self.lock().keys().cloned().collect();
        keys.sort();
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `data` column as the website writes it (107t-dashboard `src/lib/fleet/sessions.ts`).
    #[test]
    fn reads_a_session_the_website_saved() {
        let json = r#"{"guild":"111111111111111111","id":"0b9a6a52-6f1e-4c1a-9d7e-2c5f0a1b3c4d","name":"Mining run","created_by":"100000000000000001","organizers":["100000000000000001"],"groups":[{"id":"g1","name":"Crew","x":0,"y":0,"w":6,"h":4},{"id":"g2","name":"Inner","parent":"g1","x":0,"y":4,"w":6,"h":3}],"assignments":{"100000000000000003":"g1"},"ended":false,"next_group":3}"#;
        let data: SessionData = serde_json::from_str(json).unwrap();
        assert_eq!(data.organizers.len(), 1);
        assert_eq!(data.groups[1].parent.as_deref(), Some("g1"));
        assert_eq!(data.groups[0].parent, None);
        // And back, in the same shape: no `parent` on a top-level group.
        let again = serde_json::to_string(&data).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&again).unwrap(),
            serde_json::from_str::<serde_json::Value>(json).unwrap()
        );
    }
}
