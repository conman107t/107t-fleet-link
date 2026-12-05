// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The session as the relay shows it, kept from the messages the relay sends the app: the same
//! ones the website's board gets, under the same access check. Used by the app's board view and
//! the overlay. In memory only, and cleared when the app leaves the session or reconnects.

use std::collections::BTreeMap;

use serde_json::{Value, json};

#[derive(Debug, Default, Clone)]
pub struct Board {
    /// This player's member id, from the relay's welcome.
    you: Option<String>,
    session: Option<String>,
    groups: Value,
    assignments: Value,
    members: BTreeMap<String, Value>,
    cards: BTreeMap<String, Value>,
}

fn by_member(list: &Value, key: impl Fn(&Value) -> Option<&str>) -> BTreeMap<String, Value> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| key(v).map(|m| (m.to_owned(), v.clone())))
        .collect()
}

impl Board {
    /// One message from the relay.
    pub fn apply(&mut self, msg: &Value) {
        match msg["type"].as_str() {
            Some("welcome") => {
                self.you = msg["you"]["member"].as_str().map(str::to_owned);
                self.session = msg["session"]["name"].as_str().map(str::to_owned);
            }
            Some("snapshot") => {
                self.groups = msg["layout"]["groups"].clone();
                self.assignments = msg["layout"]["assignments"].clone();
                self.members = by_member(&msg["members"], |m| m["member"].as_str());
                self.cards = by_member(&msg["cards"], |c| c["member"].as_str());
            }
            Some("layout") => {
                self.groups = msg["layout"]["groups"].clone();
                self.assignments = msg["layout"]["assignments"].clone();
            }
            Some("card") => {
                if let Some(m) = msg["card"]["member"].as_str() {
                    self.cards.insert(m.to_owned(), msg["card"].clone());
                }
            }
            Some("presence") => {
                if let Some(m) = msg["member"]["member"].as_str() {
                    if msg["member"]["connected"] != true {
                        self.cards.remove(m);
                    }
                    self.members.insert(m.to_owned(), msg["member"].clone());
                }
            }
            _ => {}
        }
    }

    /// What the board view and the overlay show. `own` is this player's own card (the relay does
    /// not echo it back), shown under their member id.
    pub fn view(&self, own: Option<Value>) -> Value {
        let mut cards = self.cards.clone();
        if let (Some(you), Some(mut card)) = (&self.you, own) {
            card["member"] = json!(you);
            cards.insert(you.clone(), card);
        }
        let empty = || json!([]);
        json!({
            "you": self.you,
            "session": self.session,
            "groups": if self.groups.is_array() { self.groups.clone() } else { empty() },
            "assignments": if self.assignments.is_object() { self.assignments.clone() } else { json!({}) },
            "members": self.members.values().collect::<Vec<_>>(),
            "cards": cards,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_session_from_relay_messages() {
        let mut b = Board::default();
        b.apply(
            &json!({ "type": "welcome", "you": { "member": "1", "organizer": false },
            "session": { "id": "s", "name": "Op Night" }, "expires": 0 }),
        );
        b.apply(&json!({ "type": "snapshot",
            "layout": { "groups": [{ "id": "g1", "name": "Alpha" }], "assignments": { "2": "g1" }, "organizers": [] },
            "members": [{ "member": "2", "name": "Vex", "connected": true }],
            "cards": [{ "member": "2", "state": "UP", "fields": {} }] }));
        b.apply(
            &json!({ "type": "card", "card": { "member": "2", "state": "DEAD", "fields": {} } }),
        );
        let v = b.view(Some(json!({ "member": "me", "state": "UP", "fields": {} })));
        assert_eq!(v["session"], "Op Night");
        assert_eq!(v["groups"][0]["name"], "Alpha");
        assert_eq!(v["assignments"]["2"], "g1");
        assert_eq!(v["cards"]["2"]["state"], "DEAD");
        // The player's own card, under their own member id.
        assert_eq!(v["cards"]["1"]["member"], "1");

        // Someone disconnecting takes their card away.
        b.apply(&json!({ "type": "presence", "member": { "member": "2", "name": "Vex", "connected": false } }));
        let v = b.view(None);
        assert!(v["cards"].get("2").is_none());
        assert_eq!(v["members"][0]["connected"], false);
    }
}
