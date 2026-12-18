// 107T Fleet Link: new file, not part of the original Hardpoint.
//! Where sessions, groups and the layout are kept (design, section 7). Status cards are never
//! stored: they live in the relay's memory only.
//!
//! [`TursoStore`] is the bot's database, where the website creates sessions; [`MemoryStore`] is
//! for tests and local runs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

/// Everything stored about one session: the `data` column of `fleet_sessions`.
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
    /// A TEST session: this many simulated players, played by the relay (see `sim`). Only the
    /// website sets it, for the people allowed to make test sessions; 0 for a real session.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub test_players: u8,
}

fn is_zero(n: &u8) -> bool {
    *n == 0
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
            test_players: 0,
        }
    }

    pub fn key(&self) -> SessionKey {
        SessionKey::new(&self.guild, &self.id)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("store: {0}")]
pub struct StoreError(pub String);

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Store: Send + Sync + 'static {
    fn load<'a>(
        &'a self,
        key: &'a SessionKey,
    ) -> BoxFuture<'a, Result<Option<SessionData>, StoreError>>;
    /// Updates a session that exists. The website creates sessions; the relay never does.
    fn save<'a>(&'a self, data: &'a SessionData) -> BoxFuture<'a, Result<(), StoreError>>;
    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<(), StoreError>>;
    fn list(&self) -> BoxFuture<'_, Result<Vec<SessionKey>, StoreError>>;
}

// Memory ------------------------------------------------------------------------------------------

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

    /// Adds a session, as the website would.
    pub fn insert(&self, data: SessionData) {
        self.lock().insert(data.key(), data);
    }

    pub fn get(&self, key: &SessionKey) -> Option<SessionData> {
        self.lock().get(key).cloned()
    }
}

impl Store for MemoryStore {
    fn load<'a>(
        &'a self,
        key: &'a SessionKey,
    ) -> BoxFuture<'a, Result<Option<SessionData>, StoreError>> {
        Box::pin(async move { Ok(self.get(key)) })
    }

    fn save<'a>(&'a self, data: &'a SessionData) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            if let Some(slot) = self.lock().get_mut(&data.key()) {
                *slot = data.clone();
            }
            Ok(())
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            self.lock().remove(key);
            Ok(())
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<SessionKey>, StoreError>> {
        Box::pin(async move {
            let mut keys: Vec<_> = self.lock().keys().cloned().collect();
            keys.sort();
            Ok(keys)
        })
    }
}

// Turso -------------------------------------------------------------------------------------------

/// The bot's Turso (libSQL) database over its HTTP API (`/v2/pipeline`).
pub struct TursoStore {
    http: reqwest::Client,
    endpoint: String,
    token: String,
}

/// One SQL argument, as the pipeline API takes it.
fn text(value: &str) -> Value {
    json!({ "type": "text", "value": value })
}

fn integer(value: i64) -> Value {
    json!({ "type": "integer", "value": value.to_string() })
}

/// The pipeline request body for one statement.
pub fn pipeline_body(sql: &str, args: Vec<Value>) -> Value {
    json!({
        "requests": [
            { "type": "execute", "stmt": { "sql": sql, "args": args } },
            { "type": "close" },
        ]
    })
}

/// The rows of a pipeline response's first result, each a list of cell values as text (or
/// `None` for NULL).
pub fn pipeline_rows(response: &Value) -> Result<Vec<Vec<Option<String>>>, StoreError> {
    let first = &response["results"][0];
    if first["type"] != "ok" {
        let message = first["error"]["message"]
            .as_str()
            .unwrap_or("unknown error");
        return Err(StoreError(message.to_owned()));
    }
    let rows = first["response"]["result"]["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    Ok(rows
        .iter()
        .map(|row| {
            row.as_array()
                .map(|cells| {
                    cells
                        .iter()
                        .map(|c| match c["type"].as_str() {
                            Some("null") | None => None,
                            _ => c["value"]
                                .as_str()
                                .map(str::to_owned)
                                .or_else(|| Some(c["value"].to_string())),
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect())
}

impl TursoStore {
    /// `url` as the bot and website use it (`libsql://...` or `https://...`).
    pub fn new(url: &str, token: &str) -> Result<Self, StoreError> {
        let base = url.trim().replacen("libsql://", "https://", 1);
        if !base.starts_with("https://") {
            return Err(StoreError(
                "the database URL must be libsql:// or https://".into(),
            ));
        }
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| StoreError(e.to_string()))?;
        Ok(Self {
            http,
            endpoint: format!("{}/v2/pipeline", base.trim_end_matches('/')),
            token: token.trim().to_owned(),
        })
    }

    async fn execute(
        &self,
        sql: &str,
        args: Vec<Value>,
    ) -> Result<Vec<Vec<Option<String>>>, StoreError> {
        let response = self
            .http
            .post(&self.endpoint)
            .bearer_auth(&self.token)
            .header("content-type", "application/json")
            .body(pipeline_body(sql, args).to_string())
            .send()
            .await
            .map_err(|e| StoreError(format!("request failed: {}", e.without_url())))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|e| StoreError(e.without_url().to_string()))?;
        if !status.is_success() {
            return Err(StoreError(format!("HTTP {status}")));
        }
        let value: Value = serde_json::from_str(&body).map_err(|e| StoreError(e.to_string()))?;
        pipeline_rows(&value)
    }
}

impl Store for TursoStore {
    fn load<'a>(
        &'a self,
        key: &'a SessionKey,
    ) -> BoxFuture<'a, Result<Option<SessionData>, StoreError>> {
        Box::pin(async move {
            let rows = self
                .execute(
                    "SELECT data FROM fleet_sessions WHERE guild_id = ? AND id = ?",
                    vec![text(&key.guild), text(&key.id)],
                )
                .await?;
            let Some(Some(data)) = rows.into_iter().next().and_then(|r| r.into_iter().next())
            else {
                return Ok(None);
            };
            let data: SessionData =
                serde_json::from_str(&data).map_err(|e| StoreError(e.to_string()))?;
            // The row's key wins over whatever the JSON says.
            Ok(Some(SessionData {
                guild: key.guild.clone(),
                id: key.id.clone(),
                ..data
            }))
        })
    }

    fn save<'a>(&'a self, data: &'a SessionData) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            let json = serde_json::to_string(data).map_err(|e| StoreError(e.to_string()))?;
            self.execute(
                "UPDATE fleet_sessions SET data = ?, ended_at = CASE WHEN ? = 1 \
                 THEN COALESCE(ended_at, CAST(strftime('%s','now') AS INTEGER)) ELSE NULL END \
                 WHERE guild_id = ? AND id = ?",
                vec![
                    text(&json),
                    integer(i64::from(data.ended)),
                    text(&data.guild),
                    text(&data.id),
                ],
            )
            .await
            .map(|_| ())
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<(), StoreError>> {
        Box::pin(async move {
            self.execute(
                "DELETE FROM fleet_sessions WHERE guild_id = ? AND id = ?",
                vec![text(&key.guild), text(&key.id)],
            )
            .await
            .map(|_| ())
        })
    }

    fn list(&self) -> BoxFuture<'_, Result<Vec<SessionKey>, StoreError>> {
        Box::pin(async move {
            let rows = match self
                .execute("SELECT guild_id, id FROM fleet_sessions", vec![])
                .await
            {
                Ok(rows) => rows,
                // The website creates the table on first use; before that there is nothing to list.
                Err(StoreError(m)) if m.contains("no such table") => return Ok(Vec::new()),
                Err(e) => return Err(e),
            };
            Ok(rows
                .into_iter()
                .filter_map(|r| match r.as_slice() {
                    [Some(g), Some(id)] => Some(SessionKey::new(g, id)),
                    _ => None,
                })
                .collect())
        })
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

    #[test]
    fn builds_pipeline_requests() {
        let body = pipeline_body("SELECT 1 WHERE ? = ?", vec![text("a"), integer(1)]);
        assert_eq!(
            body,
            json!({ "requests": [
                { "type": "execute", "stmt": { "sql": "SELECT 1 WHERE ? = ?", "args": [
                    { "type": "text", "value": "a" }, { "type": "integer", "value": "1" } ] } },
                { "type": "close" },
            ] })
        );
    }

    #[test]
    fn reads_pipeline_rows_and_errors() {
        let ok = json!({ "results": [
            { "type": "ok", "response": { "type": "execute", "result": {
                "cols": [{ "name": "guild_id" }, { "name": "id" }],
                "rows": [[{ "type": "text", "value": "1" }, { "type": "null" }],
                         [{ "type": "integer", "value": "5" }, { "type": "text", "value": "s" }]] } } },
            { "type": "ok", "response": { "type": "close" } },
        ] });
        assert_eq!(
            pipeline_rows(&ok).unwrap(),
            vec![
                vec![Some("1".to_owned()), None],
                vec![Some("5".to_owned()), Some("s".to_owned())]
            ]
        );
        let err = json!({ "results": [ { "type": "error", "error": { "message": "no such table: fleet_sessions" } } ] });
        assert_eq!(
            pipeline_rows(&err).unwrap_err().0,
            "no such table: fleet_sessions"
        );
    }

    #[test]
    fn database_urls_become_the_pipeline_endpoint() {
        let s = TursoStore::new("libsql://db-org.turso.io", "t").unwrap();
        assert_eq!(s.endpoint, "https://db-org.turso.io/v2/pipeline");
        assert!(TursoStore::new("http://insecure", "t").is_err());
    }
}
