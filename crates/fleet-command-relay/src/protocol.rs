// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The relay's WebSocket messages: one JSON object per text frame, tagged by `type`.
//!
//! The first message on a connection must be `auth` with a token. Until it checks out, the relay
//! sends nothing at all and closes on anything else (design, section 8, rule 5).

use std::collections::{BTreeMap, BTreeSet};

use fleet_proto::Card;
use serde::{Deserialize, Serialize};

use crate::store::Group;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ClientMsg {
    /// The first message: a website-issued token.
    Auth {
        token: String,
    },
    /// A fresh token before the current one expires: same user, server, session and client.
    Renew {
        token: String,
    },
    /// The app's own card. Its `member` and `handle` are replaced with the token's.
    Card {
        card: Card,
    },
    /// Organizers, from the website's board or the app.
    AddGroup {
        name: String,
        #[serde(default)]
        parent: Option<String>,
        x: u16,
        y: u16,
        w: u16,
        h: u16,
    },
    /// Organizers: any of name and position; `parent` is left as it is.
    UpdateGroup {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        x: Option<u16>,
        #[serde(default)]
        y: Option<u16>,
        #[serde(default)]
        w: Option<u16>,
        #[serde(default)]
        h: Option<u16>,
    },
    /// Organizers: removes the group and any groups inside it; their people become Unassigned.
    RemoveGroup {
        id: String,
    },
    /// Organizers: puts a person in a group, or back in Unassigned with no group.
    Assign {
        member: String,
        #[serde(default)]
        group: Option<String>,
    },
    /// Organizers: makes another member an organizer of this session.
    Promote {
        member: String,
    },
    /// Organizers: ends the session for everyone.
    EndSession,
    Bye,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct You {
    pub member: String,
    pub organizer: bool,
}

/// The shared layout: groups, who is in which, and who organizes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub groups: Vec<Group>,
    pub assignments: BTreeMap<String, String>,
    pub organizers: BTreeSet<String>,
}

/// A person known to the session: connected now, or assigned to a group.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemberView {
    pub member: String,
    pub name: String,
    /// Their app is connected and sending a card.
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMsg {
    Welcome {
        session: SessionInfo,
        you: You,
        expires: i64,
    },
    /// Everything at once, right after `welcome`.
    Snapshot {
        layout: Layout,
        members: Vec<MemberView>,
        cards: Vec<Card>,
    },
    Card {
        card: Card,
    },
    Presence {
        member: MemberView,
    },
    /// The whole layout again, after any change.
    Layout {
        layout: Layout,
        you: You,
    },
    Renewed {
        expires: i64,
    },
    /// An action was not allowed; the connection stays open.
    Refused {
        reason: String,
    },
    /// The session ended; the relay closes the connection.
    Ended,
}
