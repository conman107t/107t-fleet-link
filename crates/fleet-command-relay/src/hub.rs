// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The live sessions: who is connected, the latest card of each member, and the shared layout.
//!
//! Cards are kept in memory only and dropped when nobody is left connected to the session. Every
//! layout change is checked here against the session's organizers before it is saved and sent
//! (design, section 8, rule 4).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use fleet_proto::Card;
use tokio::sync::{mpsc, oneshot};

use crate::protocol::{ClientMsg, Layout, MemberView, ServerMsg, SessionInfo, You};
use crate::sim::Sim;
use crate::store::{Group, SessionData, SessionKey, Store};
use crate::token::{Claims, ClientKind, is_snowflake};

/// Columns on the board's grid.
pub const GRID_COLUMNS: u16 = 24;
pub const MAX_ROWS: u16 = 400;
pub const MAX_GROUP_ROWS: u16 = 60;
pub const MAX_GROUPS: usize = 40;
pub const MAX_GROUP_NAME: usize = 40;
/// Messages queued for one connection before it counts as too slow and is dropped.
pub const QUEUE: usize = 256;

#[derive(Debug)]
pub enum Out {
    Msg(ServerMsg),
    Close,
}

struct Conn {
    user: String,
    kind: ClientKind,
    tx: mpsc::Sender<Out>,
}

struct Live {
    data: SessionData,
    conns: HashMap<u64, Conn>,
    /// Latest card per member, in memory only.
    cards: HashMap<String, Card>,
    /// Display names of everyone who connected.
    names: BTreeMap<String, String>,
    /// A TEST session's simulated players, while it is live.
    sim: Option<Sim>,
}

impl Live {
    fn layout(&self) -> Layout {
        Layout {
            groups: self.data.groups.clone(),
            assignments: self.data.assignments.clone(),
            organizers: self.data.organizers.clone(),
        }
    }

    fn you(&self, user: &str) -> You {
        You {
            member: user.to_owned(),
            organizer: self.data.organizers.contains(user),
        }
    }

    fn app_connected(&self, user: &str) -> bool {
        self.sim.as_ref().is_some_and(|s| s.has(user))
            || self
                .conns
                .values()
                .any(|c| c.user == user && c.kind == ClientKind::App)
    }

    fn member_view(&self, user: &str) -> MemberView {
        MemberView {
            member: user.to_owned(),
            name: self
                .names
                .get(user)
                .cloned()
                .unwrap_or_else(|| user.to_owned()),
            connected: self.app_connected(user),
        }
    }

    fn members(&self) -> Vec<MemberView> {
        let mut users: Vec<&String> = self
            .names
            .keys()
            .chain(self.data.assignments.keys())
            .collect();
        users.sort();
        users.dedup();
        users.into_iter().map(|u| self.member_view(u)).collect()
    }

    /// Sends to every connection; one that cannot keep up is dropped.
    fn broadcast(&mut self, make: impl Fn(&Conn) -> ServerMsg) {
        let mut slow = Vec::new();
        for (id, conn) in &self.conns {
            if conn.tx.try_send(Out::Msg(make(conn))).is_err() {
                slow.push(*id);
            }
        }
        for id in slow {
            self.conns.remove(&id);
        }
    }
}

pub struct Joined {
    pub conn: u64,
    pub rx: mpsc::Receiver<Out>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum JoinRefused {
    /// No such session for this server: the relay says nothing and closes.
    Unknown,
    /// The session has ended.
    Ended,
}

/// What the connection does after a message.
#[derive(Debug, PartialEq, Eq)]
pub enum After {
    Continue,
    Close,
}

/// A write for the store, done in order by one background task so the live state never waits on
/// the database.
enum Write {
    Save(Box<SessionData>),
    Delete(SessionKey),
    Flush(oneshot::Sender<()>),
}

type LiveMap = Mutex<HashMap<SessionKey, Live>>;

pub struct Hub {
    store: Arc<dyn Store>,
    live: Arc<LiveMap>,
    next_conn: AtomicU64,
    writes: mpsc::UnboundedSender<Write>,
}

/// Runs the store's writes in the order they were queued. A failed write is tried once more.
async fn writer(store: Arc<dyn Store>, mut rx: mpsc::UnboundedReceiver<Write>) {
    while let Some(write) = rx.recv().await {
        for attempt in 0..2 {
            let result = match &write {
                Write::Save(data) => store.save(data).await,
                Write::Delete(key) => store.delete(key).await,
                Write::Flush(_) => Ok(()),
            };
            match result {
                Ok(()) => break,
                Err(e) if attempt == 0 => {
                    tracing::warn!(error = %e, "store write failed, trying again");
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                }
                Err(e) => tracing::error!(error = %e, "store write failed"),
            }
        }
        if let Write::Flush(done) = write {
            let _ = done.send(());
        }
    }
}

/// Plays every live TEST session's simulated players, once a second, until the hub is gone.
async fn play_sims(live: Weak<LiveMap>) {
    let mut every = tokio::time::interval(Duration::from_secs(1));
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        every.tick().await;
        let Some(live) = live.upgrade() else {
            return;
        };
        let mut live = live.lock().unwrap_or_else(PoisonError::into_inner);
        for session in live.values_mut() {
            let Some(sim) = session.sim.as_mut() else {
                continue;
            };
            for card in sim.step() {
                session.cards.insert(card.member.clone(), card.clone());
                session.broadcast(|_| ServerMsg::Card { card: card.clone() });
            }
        }
    }
}

impl Hub {
    /// Needs a Tokio runtime: it starts the store's writer task and the simulated players.
    pub fn new(store: Arc<dyn Store>) -> Self {
        let (writes, rx) = mpsc::unbounded_channel();
        tokio::spawn(writer(Arc::clone(&store), rx));
        let live = Arc::new(Mutex::new(HashMap::new()));
        tokio::spawn(play_sims(Arc::downgrade(&live)));
        Self {
            store,
            live,
            next_conn: AtomicU64::new(1),
            writes,
        }
    }

    fn save(&self, data: &SessionData) {
        let _ = self.writes.send(Write::Save(Box::new(data.clone())));
    }

    /// Waits until every write queued so far is done.
    pub async fn flush(&self) {
        let (done, wait) = oneshot::channel();
        if self.writes.send(Write::Flush(done)).is_ok() {
            let _ = wait.await;
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<SessionKey, Live>> {
        self.live.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a connection whose token checked out. Sends `welcome` and `snapshot` to it.
    pub async fn join(&self, claims: &Claims) -> Result<Joined, JoinRefused> {
        let key = SessionKey::new(&claims.guild, &claims.session);
        let loaded = if self.lock().contains_key(&key) {
            None
        } else {
            // Not live: read it from the store, after any writes still queued for it.
            self.flush().await;
            match self.store.load(&key).await {
                Ok(Some(data)) => Some(data),
                Ok(None) => return Err(JoinRefused::Unknown),
                Err(e) => {
                    tracing::warn!(error = %e, "could not load a session");
                    return Err(JoinRefused::Unknown);
                }
            }
        };
        let mut live = self.lock();
        let session = match live.entry(key.clone()) {
            std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::hash_map::Entry::Vacant(e) => {
                // Someone else may have brought it live while this one loaded; theirs wins.
                let Some(data) = loaded else {
                    return Err(JoinRefused::Unknown);
                };
                let sim = (data.test_players > 0).then(|| {
                    let seed = self.next_conn.load(Ordering::Relaxed) ^ 0x5eed_107f;
                    Sim::new(data.test_players, seed)
                });
                let names = sim
                    .iter()
                    .flat_map(Sim::members)
                    .map(|(id, name)| (id.to_owned(), name.to_owned()))
                    .collect();
                e.insert(Live {
                    data,
                    conns: HashMap::new(),
                    cards: HashMap::new(),
                    names,
                    sim,
                })
            }
        };
        if session.data.ended {
            if session.conns.is_empty() {
                live.remove(&key);
            }
            return Err(JoinRefused::Ended);
        }
        let (tx, rx) = mpsc::channel(QUEUE);
        let conn = self.next_conn.fetch_add(1, Ordering::Relaxed);
        session
            .names
            .insert(claims.sub.clone(), claims.name.clone());
        let welcome = ServerMsg::Welcome {
            session: SessionInfo {
                id: session.data.id.clone(),
                name: session.data.name.clone(),
            },
            you: session.you(&claims.sub),
            expires: claims.exp,
        };
        let mut cards: Vec<Card> = session.cards.values().cloned().collect();
        cards.sort_by(|a, b| a.member.cmp(&b.member));
        let snapshot = ServerMsg::Snapshot {
            layout: session.layout(),
            members: session.members(),
            cards,
        };
        // The queue is new and empty, so these fit.
        let _ = tx.try_send(Out::Msg(welcome));
        let _ = tx.try_send(Out::Msg(snapshot));
        session.conns.insert(
            conn,
            Conn {
                user: claims.sub.clone(),
                kind: claims.client,
                tx,
            },
        );
        if claims.client == ClientKind::App {
            let view = session.member_view(&claims.sub);
            session.broadcast(|_| ServerMsg::Presence {
                member: view.clone(),
            });
        }
        Ok(Joined { conn, rx })
    }

    /// Removes a connection. The last one out drops the session's cards from memory.
    pub fn leave(&self, claims: &Claims, conn: u64) {
        let key = SessionKey::new(&claims.guild, &claims.session);
        let mut live = self.lock();
        let Some(session) = live.get_mut(&key) else {
            return;
        };
        if session.conns.remove(&conn).is_none() {
            return;
        }
        if session.conns.is_empty() {
            live.remove(&key);
            return;
        }
        if claims.client == ClientKind::App && !session.app_connected(&claims.sub) {
            let view = session.member_view(&claims.sub);
            session.broadcast(|_| ServerMsg::Presence {
                member: view.clone(),
            });
        }
    }

    /// Handles one message from a joined connection (not `auth` or `renew`, which the connection
    /// handles itself).
    pub fn handle(&self, claims: &Claims, conn: u64, msg: ClientMsg) -> After {
        let key = SessionKey::new(&claims.guild, &claims.session);
        let mut live = self.lock();
        let Some(session) = live.get_mut(&key) else {
            return After::Close;
        };
        let Some(me) = session.conns.get(&conn) else {
            return After::Close;
        };
        let reply = me.tx.clone();
        let refuse = |reason: &str| {
            let _ = reply.try_send(Out::Msg(ServerMsg::Refused {
                reason: reason.to_owned(),
            }));
            After::Continue
        };
        let user = claims.sub.as_str();
        match msg {
            ClientMsg::Auth { .. } | ClientMsg::Renew { .. } => After::Close,
            ClientMsg::Bye => After::Close,
            ClientMsg::Card { mut card } => {
                if claims.client != ClientKind::App {
                    return refuse("only the app sends cards");
                }
                if card.ship_unit().is_some() {
                    return refuse("ship cards are not accepted");
                }
                card.member = claims.sub.clone();
                card.handle = claims.name.clone();
                if card.check().is_err() {
                    return refuse("card does not check out");
                }
                session.cards.insert(claims.sub.clone(), card.clone());
                let from = conn;
                session.broadcast_except(from, &card);
                After::Continue
            }
            // Organizers may arrange the session from the website's
            // board or from the app (it has its own Fleet tab); the organizer check is the same.
            layout_change => {
                if !session.data.organizers.contains(user) {
                    return refuse("only organizers can change the layout");
                }
                if let ClientMsg::EndSession = layout_change {
                    session.data.ended = true;
                    self.save(&session.data);
                    for conn in session.conns.values() {
                        let _ = conn.tx.try_send(Out::Msg(ServerMsg::Ended));
                        let _ = conn.tx.try_send(Out::Close);
                    }
                    live.remove(&key);
                    return After::Close;
                }
                match apply(&mut session.data, layout_change) {
                    Ok(()) => {
                        self.save(&session.data);
                        let layout = session.layout();
                        let organizers = session.data.organizers.clone();
                        session.broadcast(|c| ServerMsg::Layout {
                            layout: layout.clone(),
                            you: You {
                                member: c.user.clone(),
                                organizer: organizers.contains(&c.user),
                            },
                        });
                        After::Continue
                    }
                    Err(reason) => refuse(reason),
                }
            }
        }
    }

    /// The nightly clear: every session with nobody connected is deleted (design, section 4).
    /// Returns how many were deleted.
    pub async fn nightly_clear(&self) -> usize {
        self.flush().await;
        let keys = match self.store.list().await {
            Ok(keys) => keys,
            Err(e) => {
                tracing::error!(error = %e, "nightly clear could not list sessions");
                return 0;
            }
        };
        let mut cleared = 0;
        {
            let mut live = self.lock();
            for key in keys {
                let busy = live.get(&key).is_some_and(|s| !s.conns.is_empty());
                if !busy {
                    live.remove(&key);
                    let _ = self.writes.send(Write::Delete(key));
                    cleared += 1;
                }
            }
        }
        self.flush().await;
        cleared
    }

    /// Queues one message for one connection.
    pub fn send_to(&self, claims: &Claims, conn: u64, msg: ServerMsg) {
        let key = SessionKey::new(&claims.guild, &claims.session);
        if let Some(c) = self.lock().get(&key).and_then(|s| s.conns.get(&conn)) {
            let _ = c.tx.try_send(Out::Msg(msg));
        }
    }

    /// How many connections a session has, for tests and health checks.
    pub fn connections(&self, key: &SessionKey) -> usize {
        self.lock().get(key).map_or(0, |s| s.conns.len())
    }
}

impl Live {
    fn broadcast_except(&mut self, from: u64, card: &Card) {
        let mut slow = Vec::new();
        for (id, conn) in &self.conns {
            if *id != from
                && conn
                    .tx
                    .try_send(Out::Msg(ServerMsg::Card { card: card.clone() }))
                    .is_err()
            {
                slow.push(*id);
            }
        }
        for id in slow {
            self.conns.remove(&id);
        }
    }
}

fn check_name(name: &str) -> Result<String, &'static str> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_GROUP_NAME
        || name.chars().any(char::is_control)
    {
        return Err("group names are 1 to 40 characters");
    }
    Ok(name.to_owned())
}

fn check_box(x: u16, y: u16, w: u16, h: u16) -> Result<(), &'static str> {
    if w == 0
        || h == 0
        || h > MAX_GROUP_ROWS
        || u32::from(x) + u32::from(w) > u32::from(GRID_COLUMNS)
        || y >= MAX_ROWS
    {
        return Err("the group does not fit the grid");
    }
    Ok(())
}

/// Applies an organizer's layout change, or says why not.
fn apply(data: &mut SessionData, change: ClientMsg) -> Result<(), &'static str> {
    match change {
        ClientMsg::AddGroup {
            name,
            parent,
            x,
            y,
            w,
            h,
        } => {
            if data.groups.len() >= MAX_GROUPS {
                return Err("too many groups");
            }
            let name = check_name(&name)?;
            check_box(x, y, w, h)?;
            if let Some(parent) = &parent {
                let p = data
                    .groups
                    .iter()
                    .find(|g| &g.id == parent)
                    .ok_or("no such parent group")?;
                if p.parent.is_some() {
                    return Err("groups go one level deep");
                }
            }
            let id = format!("g{}", data.next_group);
            data.next_group += 1;
            data.groups.push(Group {
                id,
                name,
                parent,
                x,
                y,
                w,
                h,
            });
            Ok(())
        }
        ClientMsg::UpdateGroup {
            id,
            name,
            x,
            y,
            w,
            h,
        } => {
            let name = name.as_deref().map(check_name).transpose()?;
            let g = data
                .groups
                .iter_mut()
                .find(|g| g.id == id)
                .ok_or("no such group")?;
            let (nx, ny, nw, nh) = (
                x.unwrap_or(g.x),
                y.unwrap_or(g.y),
                w.unwrap_or(g.w),
                h.unwrap_or(g.h),
            );
            check_box(nx, ny, nw, nh)?;
            (g.x, g.y, g.w, g.h) = (nx, ny, nw, nh);
            if let Some(name) = name {
                g.name = name;
            }
            Ok(())
        }
        ClientMsg::RemoveGroup { id } => {
            if !data.groups.iter().any(|g| g.id == id) {
                return Err("no such group");
            }
            let gone: Vec<String> = data
                .groups
                .iter()
                .filter(|g| g.id == id || g.parent.as_deref() == Some(id.as_str()))
                .map(|g| g.id.clone())
                .collect();
            data.groups.retain(|g| !gone.contains(&g.id));
            data.assignments.retain(|_, g| !gone.contains(g));
            Ok(())
        }
        ClientMsg::Assign { member, group } => {
            if !is_snowflake(&member) {
                return Err("not a member id");
            }
            match group {
                None => {
                    data.assignments.remove(&member);
                }
                Some(group) => {
                    if !data.groups.iter().any(|g| g.id == group) {
                        return Err("no such group");
                    }
                    data.assignments.insert(member, group);
                }
            }
            Ok(())
        }
        ClientMsg::Promote { member } => {
            if !is_snowflake(&member) {
                return Err("not a member id");
            }
            data.organizers.insert(member);
            Ok(())
        }
        ClientMsg::Auth { .. }
        | ClientMsg::Renew { .. }
        | ClientMsg::Card { .. }
        | ClientMsg::EndSession
        | ClientMsg::Bye => Err("not a layout change"),
    }
}
