// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The session as the relay shows it, kept from the messages the relay sends the app: the same
//! ones the website's board gets, under the same access check. Used by the app's board view and
//! the overlay. In memory only, and cleared when the app leaves the session or reconnects. Also
//! turns the Fleet tab's organizer actions into relay messages; the relay checks the player is an
//! organizer, exactly as for the website's board.

use std::collections::BTreeMap;

use serde_json::{Value, json};

#[derive(Debug, Default, Clone)]
pub struct Board {
    /// This player's member id, from the relay's welcome.
    you: Option<String>,
    /// Whether this player may arrange the session (from the welcome and each layout).
    organizer: bool,
    /// The relay's last refusal (an organizer action it would not take), for the Fleet tab.
    notice: Option<String>,
    session: Option<String>,
    groups: Value,
    assignments: Value,
    organizers: Value,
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
                self.organizer = msg["you"]["organizer"] == true;
                self.session = msg["session"]["name"].as_str().map(str::to_owned);
            }
            Some("snapshot") => {
                self.groups = msg["layout"]["groups"].clone();
                self.assignments = msg["layout"]["assignments"].clone();
                self.organizers = msg["layout"]["organizers"].clone();
                self.members = by_member(&msg["members"], |m| m["member"].as_str());
                self.cards = by_member(&msg["cards"], |c| c["member"].as_str());
            }
            Some("layout") => {
                self.groups = msg["layout"]["groups"].clone();
                self.assignments = msg["layout"]["assignments"].clone();
                self.organizers = msg["layout"]["organizers"].clone();
                if msg["you"].is_object() {
                    self.organizer = msg["you"]["organizer"] == true;
                }
                self.notice = None;
            }
            Some("refused") => {
                self.notice = msg["reason"]
                    .as_str()
                    .map(|r| r.chars().take(120).collect());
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
            "organizer": self.organizer,
            "notice": self.notice,
            "session": self.session,
            "groups": if self.groups.is_array() { self.groups.clone() } else { empty() },
            "assignments": if self.assignments.is_object() { self.assignments.clone() } else { json!({}) },
            "organizers": if self.organizers.is_array() { self.organizers.clone() } else { empty() },
            "members": self.members.values().collect::<Vec<_>>(),
            "cards": cards,
        })
    }
}

// Organizer actions ---------------------------------------------------------------------------

/// The relay's grid, as the website's board lays it out (`crates/fleet-command-relay/src/hub.rs`).
const GRID_COLUMNS: i64 = 24;
const MAX_ROWS: i64 = 400;
const MAX_GROUP_ROWS: i64 = 60;
const MAX_GROUP_NAME: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cell {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Cell {
    fn of(g: &Value) -> Self {
        let n = |k: &str| g[k].as_i64().unwrap_or(0);
        Self {
            x: n("x"),
            y: n("y"),
            w: n("w"),
            h: n("h"),
        }
    }
    fn overlaps(self, o: Self) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
    fn clamp(self, b: Self) -> Self {
        let w = self.w.clamp(1, b.w.max(1));
        let h = self.h.clamp(1, b.h.clamp(1, MAX_GROUP_ROWS));
        Self {
            x: self.x.clamp(b.x, b.x + b.w - w),
            y: self.y.clamp(b.y, b.y + b.h - h),
            w,
            h,
        }
    }
}

const WHOLE: Cell = Cell {
    x: 0,
    y: 0,
    w: GRID_COLUMNS,
    h: MAX_ROWS,
};

/// The first spot at or below `want` that overlaps none of `others`, as the website does it.
fn free_spot(want: Cell, others: &[Cell], bounds: Cell) -> Cell {
    let mut b = want.clamp(bounds);
    while b.y <= bounds.y + bounds.h - b.h {
        match others.iter().find(|o| b.overlaps(**o)) {
            None => return b,
            Some(hit) => b.y = hit.y + hit.h,
        }
    }
    want.clamp(bounds)
}

fn id_of(v: &Value) -> Result<String, &'static str> {
    match v.as_str() {
        Some(s) if !s.is_empty() && s.len() <= 64 => Ok(s.to_owned()),
        _ => Err("missing or bad id"),
    }
}

impl Board {
    /// One organizer action from the Fleet tab, as the relay messages to send (more than one
    /// only when a group's subgroups move with it). Only these shapes, rebuilt here; the relay
    /// decides whether the player may.
    pub fn action(&self, req: &Value) -> Result<Vec<Value>, &'static str> {
        if req["type"] == "placeGroup" {
            return self.place(req);
        }
        self.single(req).map(|m| vec![m])
    }

    /// Moving or resizing a group on the grid, as the website's board does it: kept inside its
    /// parent (subgroups) or the grid; a move slides down to the first free spot; a resize onto
    /// another group is not done; a top-level group's subgroups move with it.
    fn place(&self, req: &Value) -> Result<Vec<Value>, &'static str> {
        let groups = self.groups.as_array().cloned().unwrap_or_default();
        let id = id_of(&req["id"])?;
        let g = groups
            .iter()
            .find(|g| g["id"] == id.as_str())
            .ok_or("no such group")?;
        let n = |k: &str| {
            req[k]
                .as_i64()
                .filter(|v| (0..=i64::from(u16::MAX)).contains(v))
        };
        let (Some(x), Some(y), Some(w), Some(h)) = (n("x"), n("y"), n("w"), n("h")) else {
            return Err("missing or bad position");
        };
        let resize = match req["mode"].as_str() {
            Some("move") => false,
            Some("resize") => true,
            _ => return Err("missing or bad mode"),
        };
        let old = Cell::of(g);
        let parent = g["parent"].as_str();
        let bounds = match parent {
            Some(pid) => {
                let p = Cell::of(
                    groups
                        .iter()
                        .find(|p| p["id"] == pid)
                        .ok_or("no such group")?,
                );
                Cell {
                    x: p.x,
                    y: p.y + 1,
                    w: p.w,
                    h: (p.h - 1).max(1),
                }
            }
            None => WHOLE,
        };
        let siblings: Vec<Cell> = groups
            .iter()
            .filter(|o| o["id"] != id.as_str() && o["parent"].as_str() == parent)
            .map(Cell::of)
            .collect();
        let want = if resize {
            Cell {
                x: old.x,
                y: old.y,
                w: w.max(3),
                h: h.max(3),
            }
        } else {
            Cell {
                x,
                y,
                w: old.w,
                h: old.h,
            }
        };
        let cell = if resize {
            let c = want.clamp(bounds);
            if siblings.iter().any(|o| c.overlaps(*o)) {
                return Err("that would cover another group");
            }
            c
        } else {
            free_spot(want, &siblings, bounds)
        };
        if cell == old {
            return Ok(Vec::new());
        }
        let mut out = vec![json!({ "type": "updateGroup", "id": id,
            "x": cell.x, "y": cell.y, "w": cell.w, "h": cell.h })];
        if !resize && parent.is_none() {
            for c in groups.iter().filter(|c| c["parent"] == id.as_str()) {
                let cc = Cell::of(c);
                let moved = Cell {
                    x: cc.x + cell.x - old.x,
                    y: cc.y + cell.y - old.y,
                    ..cc
                }
                .clamp(WHOLE);
                out.push(
                    json!({ "type": "updateGroup", "id": c["id"], "x": moved.x, "y": moved.y }),
                );
            }
        }
        Ok(out)
    }

    fn single(&self, req: &Value) -> Result<Value, &'static str> {
        let groups = self.groups.as_array().cloned().unwrap_or_default();
        match req["type"].as_str() {
            Some("addGroup") => {
                let parent = req["parent"].as_str().map(str::to_owned);
                let name = req["name"].as_str().unwrap_or("").trim().to_owned();
                if name.chars().count() > MAX_GROUP_NAME || name.chars().any(char::is_control) {
                    return Err("group names are 1 to 40 characters");
                }
                let (cell, name) = if let Some(pid) = &parent {
                    let p = groups
                        .iter()
                        .find(|g| g["id"] == pid.as_str())
                        .ok_or("no such group")?;
                    let pc = Cell::of(p);
                    let siblings: Vec<Cell> = groups
                        .iter()
                        .filter(|g| g["parent"] == pid.as_str())
                        .map(Cell::of)
                        .collect();
                    let inner = Cell {
                        x: pc.x,
                        y: pc.y + 1,
                        w: pc.w,
                        h: (pc.h - 1).max(1),
                    };
                    let (w, h) = ((pc.w / 2).max(3), inner.h.min(5));
                    let want = Cell {
                        x: pc.x,
                        y: pc.y + pc.h - h,
                        w,
                        h,
                    };
                    let name = if name.is_empty() {
                        let base: String = p["name"]
                            .as_str()
                            .unwrap_or("Group")
                            .chars()
                            .take(MAX_GROUP_NAME - 4)
                            .collect();
                        format!("{base} {}", siblings.len() + 1)
                    } else {
                        name
                    };
                    (free_spot(want, &siblings, inner), name)
                } else {
                    let top: Vec<Cell> = groups
                        .iter()
                        .filter(|g| g["parent"].is_null())
                        .map(Cell::of)
                        .collect();
                    let name = if name.is_empty() {
                        format!("Group {}", top.len() + 1)
                    } else {
                        name
                    };
                    let want = Cell {
                        x: 0,
                        y: 0,
                        w: 8,
                        h: 8,
                    };
                    (free_spot(want, &top, WHOLE), name)
                };
                let mut msg = json!({ "type": "addGroup", "name": name,
                    "x": cell.x, "y": cell.y, "w": cell.w, "h": cell.h });
                if let Some(p) = parent {
                    msg["parent"] = json!(p);
                }
                Ok(msg)
            }
            Some("renameGroup") => {
                let name = req["name"].as_str().unwrap_or("").trim();
                if name.is_empty() || name.chars().count() > MAX_GROUP_NAME {
                    return Err("group names are 1 to 40 characters");
                }
                Ok(json!({ "type": "updateGroup", "id": id_of(&req["id"])?, "name": name }))
            }
            Some("removeGroup") => Ok(json!({ "type": "removeGroup", "id": id_of(&req["id"])? })),
            Some("assign") => {
                let member = id_of(&req["member"])?;
                Ok(match req["group"].as_str() {
                    Some(g) if !g.is_empty() => {
                        json!({ "type": "assign", "member": member, "group": id_of(&json!(g))? })
                    }
                    _ => json!({ "type": "assign", "member": member }),
                })
            }
            Some("promote") => Ok(json!({ "type": "promote", "member": id_of(&req["member"])? })),
            Some("endSession") => Ok(json!({ "type": "endSession" })),
            _ => Err("unknown action"),
        }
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

    #[test]
    fn organizer_actions_become_relay_messages() {
        let mut b = Board::default();
        b.apply(&json!({ "type": "snapshot",
            "layout": { "groups": [{ "id": "g1", "name": "Alpha", "x": 0, "y": 0, "w": 8, "h": 8 }],
                "assignments": {}, "organizers": [] },
            "members": [], "cards": [] }));
        // A new top-level group goes below the existing one, as on the website.
        let m = b
            .single(&json!({ "type": "addGroup", "name": " Bravo " }))
            .unwrap();
        assert_eq!(
            m,
            json!({ "type": "addGroup", "name": "Bravo", "x": 0, "y": 8, "w": 8, "h": 8 })
        );
        // A subgroup sits inside its parent, named after it when no name is given.
        let m = b
            .single(&json!({ "type": "addGroup", "parent": "g1" }))
            .unwrap();
        assert_eq!(m["name"], "Alpha 1");
        assert_eq!(
            (
                m["x"].as_i64(),
                m["y"].as_i64(),
                m["w"].as_i64(),
                m["h"].as_i64()
            ),
            (Some(0), Some(3), Some(4), Some(5))
        );
        assert_eq!(
            b.action(&json!({ "type": "assign", "member": "2", "group": "g1" }))
                .unwrap(),
            vec![json!({ "type": "assign", "member": "2", "group": "g1" })]
        );
        assert_eq!(
            b.single(&json!({ "type": "assign", "member": "2", "group": null }))
                .unwrap(),
            json!({ "type": "assign", "member": "2" })
        );
        assert_eq!(
            b.single(&json!({ "type": "renameGroup", "id": "g1", "name": "A" }))
                .unwrap(),
            json!({ "type": "updateGroup", "id": "g1", "name": "A" })
        );
        // Anything else is not passed on.
        assert!(b.action(&json!({ "type": "card", "card": {} })).is_err());
        assert!(b.action(&json!({ "type": "auth", "token": "x" })).is_err());
        assert!(b.action(&json!({ "type": "removeGroup" })).is_err());
        // The relay's refusal is shown until the next layout.
        b.apply(&json!({ "type": "refused", "reason": "only organizers can change the layout" }));
        assert_eq!(
            b.view(None)["notice"],
            "only organizers can change the layout"
        );
    }

    #[test]
    fn groups_move_and_resize_as_on_the_website() {
        let mut b = Board::default();
        b.apply(&json!({ "type": "snapshot",
            "layout": { "groups": [
                { "id": "a", "name": "Alpha", "x": 0, "y": 0, "w": 8, "h": 8 },
                { "id": "a1", "name": "Alpha 1", "parent": "a", "x": 0, "y": 3, "w": 4, "h": 5 },
                { "id": "b", "name": "Bravo", "x": 8, "y": 0, "w": 8, "h": 8 }],
                "assignments": {}, "organizers": [] },
            "members": [], "cards": [] }));
        let place = |id: &str, mode: &str, x: i64, y: i64, w: i64, h: i64| {
            b.action(&json!({ "type": "placeGroup", "id": id, "mode": mode, "x": x, "y": y, "w": w, "h": h }))
        };
        // Moving Alpha right takes its subgroup along.
        assert_eq!(
            place("a", "move", 16, 2, 0, 0).unwrap(),
            vec![
                json!({ "type": "updateGroup", "id": "a", "x": 16, "y": 2, "w": 8, "h": 8 }),
                json!({ "type": "updateGroup", "id": "a1", "x": 16, "y": 5 }),
            ]
        );
        // Dropped onto Bravo, it slides down below it.
        assert_eq!(place("a", "move", 10, 0, 0, 0).unwrap()[0]["y"], 8);
        // Off the grid's edge, it is kept on the grid.
        assert_eq!(place("a", "move", 30, 0, 0, 0).unwrap()[0]["x"], 16);
        // A subgroup stays inside its parent.
        let m = place("a1", "move", 20, 50, 0, 0).unwrap();
        assert_eq!(
            (m.len(), m[0]["x"].as_i64(), m[0]["y"].as_i64()),
            (1, Some(4), Some(3))
        );
        // Resizing onto Bravo is not done; resizing into free space is.
        assert!(place("a", "resize", 0, 0, 12, 8).is_err());
        assert_eq!(place("a", "resize", 0, 0, 8, 12).unwrap()[0]["h"], 12);
        // No change, nothing sent; bad requests are refused.
        assert!(place("a", "move", 0, 0, 0, 0).unwrap().is_empty());
        assert!(place("zz", "move", 0, 0, 0, 0).is_err());
        assert!(place("a", "spin", 0, 0, 0, 0).is_err());
        assert!(b.action(&json!({ "type": "placeGroup", "id": "a", "mode": "move", "x": -1, "y": 0, "w": 1, "h": 1 })).is_err());
    }
}
