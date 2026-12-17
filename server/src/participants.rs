//! Participants and their handles (D11).
//!
//! A participant is LoginProxy's user UUID. It chooses a handle once; the handle names its
//! profile, `Participants/<handle>.md`, whose frontmatter records the UUID, so the mapping
//! is readable with Sideband stopped (C29). The vault is authoritative: the directory is
//! loaded from it at startup and kept current from `changes`.

use std::collections::HashMap;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use serde::Serialize;
use serde_json::{Value, json};

use crate::app::{ApiError, App, Event, Shared, now};
use crate::identity::{Caller, parse_uuid};
use crate::names::check_handle;

pub const FOLDER: &str = "Participants";

#[derive(Debug, Clone, Serialize)]
pub struct Person {
    pub handle: String,
    pub user_id: String,
    pub kind: String,
    pub joined: String,
    pub path: String,
}

#[derive(Default)]
pub struct Directory {
    by_user: HashMap<String, Person>,
    by_handle: HashMap<String, String>,
}

impl Directory {
    pub fn by_user(&self, user_id: &str) -> Option<&Person> {
        self.by_user.get(user_id)
    }
    pub fn by_handle(&self, handle: &str) -> Option<&Person> {
        self.by_user.get(self.by_handle.get(handle)?)
    }
    pub fn all(&self) -> Vec<Person> {
        let mut v: Vec<Person> = self.by_user.values().cloned().collect();
        v.sort_by(|a, b| a.handle.cmp(&b.handle));
        v
    }

    /// Add a profile; refused (false) when its handle or UUID is already someone else's.
    pub fn add(&mut self, p: Person) -> bool {
        if let Some(u) = self.by_handle.get(&p.handle)
            && *u != p.user_id
        {
            return false;
        }
        if let Some(q) = self.by_user.get(&p.user_id)
            && q.handle != p.handle
        {
            return false;
        }
        self.by_handle.insert(p.handle.clone(), p.user_id.clone());
        self.by_user.insert(p.user_id.clone(), p);
        true
    }

    /// Forget the profile at `path` (deleted or moved outside Sideband).
    pub fn remove_path(&mut self, path: &str) -> Option<Person> {
        let user = self
            .by_user
            .values()
            .find(|p| p.path == path)?
            .user_id
            .clone();
        let p = self.by_user.remove(&user)?;
        self.by_handle.remove(&p.handle);
        Some(p)
    }
}

/// A profile as VaultDB returns it (`read_note` properties, or a query row), checked.
pub fn person_from(path: &str, props: &Value) -> Option<Person> {
    let s = |k: &str| props[k].as_str().map(str::to_string);
    if props["type"].as_str() != Some("sideband-participant") {
        return None;
    }
    let handle = s("handle")?;
    let stem = path.strip_prefix("Participants/")?.strip_suffix(".md")?;
    if stem != handle || check_handle(&handle).is_err() {
        tracing::warn!("{path}: handle {handle:?} doesn't match the file name; ignored");
        return None;
    }
    let user_id = parse_uuid(&s("user_id")?).ok()?;
    Some(Person {
        handle,
        user_id,
        kind: s("kind").unwrap_or_else(|| "person".into()),
        joined: s("joined").unwrap_or_default(),
        path: path.to_string(),
    })
}

/// Load every profile from the vault.
pub async fn load(app: &App) -> anyhow::Result<usize> {
    let rows = app
        .db
        .query_all(
            "SELECT path, properties FROM documents
             WHERE folder = :folder AND type = 'sideband-participant' AND path > :after ORDER BY path",
            json!({ "folder": FOLDER }),
        )
        .await?;
    let mut dir = Directory::default();
    for r in rows {
        let path = r[0].as_str().unwrap_or_default();
        let props: Value = match &r[1] {
            Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            v => v.clone(),
        };
        if let Some(p) = person_from(path, &props)
            && !dir.add(p)
        {
            tracing::warn!("{path}: handle or user already taken by another profile; ignored");
        }
    }
    let n = dir.by_user.len();
    *app.people.write().unwrap() = dir;
    Ok(n)
}

/// Choose the caller's handle, once: create `Participants/<handle>.md`.
pub async fn choose_handle(app: &App, caller: &Caller, handle: &str) -> Result<Person, ApiError> {
    check_handle(handle).map_err(|e| ApiError::bad(e.to_string()))?;
    let _g = app.handle_lock.lock().await;
    {
        let dir = app.people.read().unwrap();
        if let Some(p) = dir.by_user(&caller.user_id) {
            return Err(ApiError::new(
                409,
                "has_handle",
                format!("your handle is already {}", p.handle),
            ));
        }
        if dir.by_handle(handle).is_some() {
            return Err(ApiError::new(409, "handle_taken", "that handle is taken"));
        }
    }
    let path = format!("{FOLDER}/{handle}.md");
    let joined = now();
    let props = json!({
        "type": "sideband-participant",
        "handle": handle,
        "user_id": caller.user_id,
        "kind": caller.kind.as_str(),
        "joined": joined,
    });
    app.st.write_in_flight(&path, &joined)?;
    let r = app
        .db
        .write(
            "create_note",
            json!({ "path": path, "properties": props, "body": "" }),
        )
        .await;
    let r = match r {
        Ok(r) => r,
        Err(e) => {
            if e.definitely_not_applied() {
                app.st.write_abandoned(&path)?;
            }
            if e.kind() == "bad_request" && e.to_string().contains("already exists") {
                return Err(ApiError::new(
                    409,
                    "handle_taken",
                    "that handle is taken (a file has its name)",
                ));
            }
            return Err(e.into());
        }
    };
    app.st
        .write_done(&path, r["revision"].as_str().unwrap_or_default())?;
    let p = Person {
        handle: handle.to_string(),
        user_id: caller.user_id.clone(),
        kind: caller.kind.as_str().into(),
        joined,
        path: path.clone(),
    };
    app.people.write().unwrap().add(p.clone());
    app.files.write().unwrap().insert(path);
    app.emit(Event::Participant {
        handle: handle.into(),
    });
    tracing::info!("participant {} chose the handle {handle}", caller.user_id);
    Ok(p)
}

// --- extractors ---------------------------------------------------------------

impl FromRequestParts<Shared> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Result<Caller, ApiError> {
        let c = Caller::from_headers(&parts.headers).ok_or_else(|| {
            ApiError::new(
                401,
                "unauthenticated",
                "no identity: Sideband is reached through LoginProxy",
            )
        })?;
        if app
            .st
            .saw(&c.user_id, c.kind.as_str(), &now())
            .unwrap_or(false)
        {
            tracing::info!("new participant {} ({})", c.user_id, c.kind.as_str());
        }
        Ok(c)
    }
}

/// A caller with a handle: allowed to write.
pub struct Member {
    pub caller: Caller,
    pub handle: String,
}

impl FromRequestParts<Shared> for Member {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, app: &Shared) -> Result<Member, ApiError> {
        let caller = Caller::from_request_parts(parts, app).await?;
        let handle = app
            .people
            .read()
            .unwrap()
            .by_user(&caller.user_id)
            .map(|p| p.handle.clone())
            .ok_or_else(|| ApiError::new(403, "no_handle", "choose a handle first"))?;
        Ok(Member { caller, handle })
    }
}
