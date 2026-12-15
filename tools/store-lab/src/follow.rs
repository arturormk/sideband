//! Follow the vault with VaultDB's `changes` (PLAN.md §2, external edits).
//!
//! Sideband's own writes are recognised by the (path, revision) each write returned,
//! never by `origin`. A change to a path whose write is still in flight is held and
//! looked at again once the write has returned.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::publish::Sideband;
use crate::state::Own;

const CURSOR: &str = "changes_cursor";

/// What Sideband would do with an external change (suggested defaults, PLAN.md §2).
fn policy(path: &str) -> &'static str {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["Channels", _, "Posts", ..] => "flag: post history changed outside Sideband",
        ["Channels", _, "Scratchpad", _] => "re-read and push to clients (scratchpad)",
        ["Channels", _, "_channel.md"] => "re-read channel description",
        ["Channels", _, "Documents", ..] => "flag: attachment changed outside Sideband",
        ["Participants", _] => "re-read and push to clients (profile)",
        _ => "ignore (outside Sideband's folders)",
    }
}

pub struct Event {
    pub at: Instant,
    pub json: Value,
}

/// Run for `duration`, printing one JSON line per classified change.
pub async fn follow(
    sb: &Sideband,
    duration: Duration,
    wait: f64,
    mut on_event: impl FnMut(Event),
) -> anyhow::Result<()> {
    let start = Instant::now();
    let mut cursor = match sb.st.get_meta(CURSOR)? {
        Some(c) => c,
        None => {
            // First run: start from now (state is read separately, PLAN.md §2).
            let r = sb.db.changes(None, 0.0).await?;
            let c = r["cursor"].as_str().unwrap_or_default().to_string();
            sb.st.set_meta(CURSOR, &c)?;
            c
        }
    };
    let mut held: Vec<(Value, Instant)> = vec![];
    while start.elapsed() < duration {
        // Re-examine held changes first: their writes may have returned by now.
        let mut still = vec![];
        for (ch, since) in held.drain(..) {
            match classify(sb, &ch)? {
                Some(ev) => on_event(Event {
                    at: Instant::now(),
                    json: with_held(ev, since),
                }),
                None if since.elapsed() > Duration::from_secs(30) => on_event(Event {
                    at: Instant::now(),
                    json: json!({"change": ch, "own": "in_flight_too_long", "action": "flag"}),
                }),
                None => still.push((ch, since)),
            }
        }
        held = still;

        let w = if held.is_empty() { wait } else { 0.2 };
        let r = sb.db.changes(Some(&cursor), w).await?;
        if r["reset"].as_bool() == Some(true) {
            on_event(Event {
                at: Instant::now(),
                json: json!({"reset": true, "action": "reconcile from a full query of Channels/ and Participants/"}),
            });
        }
        for ch in r["changes"].as_array().cloned().unwrap_or_default() {
            match classify(sb, &ch)? {
                Some(ev) => on_event(Event {
                    at: Instant::now(),
                    json: ev,
                }),
                None => held.push((ch, Instant::now())),
            }
        }
        cursor = r["cursor"].as_str().unwrap_or(&cursor).to_string();
        sb.st.set_meta(CURSOR, &cursor)?;
    }
    Ok(())
}

fn with_held(mut ev: Value, since: Instant) -> Value {
    ev["held_ms"] = json!(since.elapsed().as_millis() as u64);
    ev
}

/// `None` = in flight; hold it.
fn classify(sb: &Sideband, ch: &Value) -> anyhow::Result<Option<Value>> {
    let path = ch["path"].as_str().unwrap_or("");
    let kind = ch["kind"].as_str().unwrap_or("");
    let rev = ch["revision"].as_str();
    let own = sb.st.classify(path, rev)?;
    let summary = json!({
        "kind": kind, "path": path, "old_path": ch["old_path"], "origin": ch["origin"], "seq": ch["seq"],
    });
    Ok(match own {
        Own::Yes => Some(json!({"change": summary, "own": true})),
        Own::InFlight => None,
        Own::No => {
            // A move counts for both ends: a post moved out of its channel is still a post changed.
            let mut action = policy(path);
            if let Some(old) = ch["old_path"].as_str() {
                let from = policy(old);
                if action.starts_with("ignore") || from.starts_with("flag") {
                    action = from;
                }
            }
            Some(json!({"change": summary, "own": false, "action": action}))
        }
    })
}
