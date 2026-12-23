//! Moving a post to another channel (D14), with its replies in the same channel (and replies
//! to those). Any participant may move any post; the move is recorded in both places.
//!
//! A post's file names its channel and seq (D10), and each channel's seqs are gapless (D8). So
//! a move, under both channels' locks, is one VaultDB `batch`: for each post, a byte-for-byte
//! copy at the next seq of the new channel (`create_note` of the whole file, then
//! `update_properties` for `channel`, `seq` and `moved_*`), and its old file replaced by a
//! short note saying where it went (`type: sideband-moved-post`, its own id, the old seq). The
//! post keeps its id, so replies and links by id follow it; links to the old file reach the
//! note, which links on. Attachments and earlier versions are filed outside channels (D18), so
//! nothing else moves.
//!
//! The batch is the commit point. Before it, each old place is marked moving (state) and the
//! new seqs are allocated pending; nothing written → both undone; outcome unknown → settled
//! from the vault before the new channel's next publish, or at startup (`posts::settle`).

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::names;
use crate::participants::Member;
use crate::posts::{channel_dir, settle_channel};
use crate::state::LogEntry;

/// The note left where a post was.
pub const MOVED: &str = "sideband-moved-post";
/// The most posts one move takes (a post and its replies): two batch steps each.
const MAX_POSTS: usize = 200;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveInput {
    /// The channel to move the post to.
    pub to: String,
}

/// A JSON string is a valid YAML double-quoted scalar.
fn y(v: &str) -> String {
    json!(v).to_string()
}

/// The post's file name in its new place: the same month folder and time stamp (it was written
/// then), the new seq. `Channels/<ch>/Posts/<YYYY-MM>/<stamp>-<seq>-<author>.md` (D10).
fn new_path(old: &str, from: &str, to: &str, seq: i64, author: &str, published: &str) -> String {
    let dir = format!("{}/Posts", channel_dir(to));
    let parsed = old
        .strip_prefix(&format!("{}/Posts/", channel_dir(from)))
        .and_then(|rest| rest.split_once('/'))
        .and_then(|(month, file)| {
            let (stamp, rest) = file.split_once('-')?;
            let (_, tail) = rest.split_once('-')?;
            (!month.contains('/') && !tail.contains('/'))
                .then(|| format!("{dir}/{month}/{stamp}-{seq:06}-{tail}"))
        });
    parsed.unwrap_or_else(|| {
        let t = chrono::DateTime::parse_from_rfc3339(published)
            .map(|t| t.with_timezone(&chrono::Utc))
            .unwrap_or_else(|_| chrono::Utc::now());
        format!(
            "{dir}/{}/{}-{seq:06}-{author}.md",
            t.format("%Y-%m"),
            t.format("%Y%m%dT%H%M%SZ")
        )
    })
}

struct Plan {
    post: LogEntry,
    stub: String,
    content: String,
    revision: String,
    author: String,
    published: String,
    new_seq: i64,
    new_path: String,
}

pub async fn move_post(app: &App, m: &Member, id: &str, i: MoveInput) -> ApiResult<Value> {
    let found = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    let from = found.channel.clone();
    let to = i.to.trim().to_string();
    if from == to {
        return Err(ApiError::bad(format!("the post is already in {to}")));
    }
    app.open_channel(&from)?;
    app.open_channel(&to)?;
    app.allow(&m.handle, "move", app.cfg.limits.posts_per_minute)?;

    // Both channels' locks, always in the same order.
    let (first, second) = if from < to {
        (&from, &to)
    } else {
        (&to, &from)
    };
    let (l1, l2) = (app.channel_lock(first), app.channel_lock(second));
    let _g1 = l1.lock().await;
    let _g2 = l2.lock().await;
    settle_channel(app, &from).await?;
    settle_channel(app, &to).await?;

    let root = app
        .st
        .post_by_id(id)?
        .filter(|e| e.channel == from)
        .ok_or_else(|| ApiError::new(409, "moved", "the post was moved meanwhile"))?;

    // The thread: replies in the same channel, and replies to those.
    let mut posts = vec![root];
    let mut next = 0;
    while next < posts.len() {
        let rows = app
            .db
            .query_all(
                "SELECT path, id FROM documents
                 WHERE type = 'sideband-post' AND reply_to = :reply_to AND path > :after ORDER BY path",
                json!({ "reply_to": posts[next].id }),
            )
            .await?;
        for r in rows {
            let Some(rid) = r[1].as_str() else { continue };
            if posts.iter().any(|p| p.id == rid) {
                continue;
            }
            if let Some(e) = app.st.post_by_id(rid)?
                && e.channel == from
            {
                posts.push(e);
            }
        }
        next += 1;
        if posts.len() > MAX_POSTS {
            return Err(ApiError::bad(format!(
                "too many posts are about this one to move them at once (at most {MAX_POSTS} posts)"
            )));
        }
    }
    posts.sort_by_key(|p| p.seq);

    // Each file as it is on disk, frontmatter and all.
    let mut notes = vec![];
    for chunk in posts.chunks(20) {
        let paths: Vec<&str> = chunk.iter().map(|p| p.path.as_str()).collect();
        let r = app
            .db
            .call("read_notes", json!({ "paths": paths, "part": "all" }))
            .await?;
        notes.extend(r["notes"].as_array().cloned().unwrap_or_default());
    }
    let moved_at = now();
    let mut plans = vec![];
    for post in posts {
        let n = notes
            .iter()
            .find(|n| n["path"].as_str() == Some(post.path.as_str()))
            .ok_or_else(|| ApiError::new(409, "changed", format!("{} is missing", post.path)))?;
        let p = &n["properties"];
        if p["id"].as_str() != Some(post.id.as_str()) || p["type"].as_str() != Some("sideband-post")
        {
            return Err(ApiError::new(
                409,
                "changed",
                format!("{} was changed outside Sideband; not moved", post.path),
            ));
        }
        let author = p["author"].as_str().unwrap_or("").to_string();
        let published = p["published"]
            .as_str()
            .map(str::to_string)
            .or_else(|| post.published.clone())
            .unwrap_or_default();
        plans.push(Plan {
            stub: ulid::Ulid::new().to_string(),
            content: n["content"].as_str().unwrap_or("").to_string(),
            revision: n["revision"].as_str().unwrap_or("").to_string(),
            author,
            published,
            new_seq: 0,
            new_path: String::new(),
            post,
        });
    }

    // State first: old places marked moving, new seqs allocated (pending).
    let mut prepared = 0;
    let prepare = |pl: &mut Plan| -> anyhow::Result<()> {
        app.st
            .begin_move(&from, pl.post.seq, &pl.post.id, &pl.stub)?;
        let (seq, path) = app.st.alloc_seq(&to, &pl.post.id, |seq| {
            new_path(&pl.post.path, &from, &to, seq, &pl.author, &pl.published)
        })?;
        pl.new_seq = seq;
        pl.new_path = path;
        Ok(())
    };
    let mut failed = None;
    for pl in plans.iter_mut() {
        if let Err(e) = prepare(pl) {
            failed = Some(e);
            break;
        }
        prepared += 1;
    }
    let undo = |plans: &[Plan], n: usize| -> anyhow::Result<()> {
        for pl in plans[..n].iter().rev() {
            if pl.new_seq > 0 {
                app.st.release_seq(&to, pl.new_seq)?;
            }
            app.st.undo_move(&from, pl.post.seq, &pl.post.id)?;
        }
        Ok(())
    };
    if let Some(e) = failed {
        undo(&plans, prepared + 1)?;
        return Err(e.into());
    }

    let mut steps = vec![];
    for pl in &plans {
        let target = pl.new_path.trim_end_matches(".md");
        let stub = format!(
            "---\ntype: {MOVED}\nid: {}\nchannel: {}\nseq: {}\nauthor: {}\npublished: {}\n\
             moved_post: {}\nmoved_to_channel: {}\nmoved_by: {}\nmoved: {}\n---\n\
             Moved to [[{target}|{to}]] by {}.\n",
            y(&pl.stub),
            y(&from),
            pl.post.seq,
            y(&pl.author),
            y(&pl.published),
            y(&pl.post.id),
            y(&to),
            y(&m.handle),
            y(&moved_at),
            m.handle,
        );
        steps.push(json!({ "op": "create_note", "path": pl.new_path, "body": pl.content }));
        steps.push(
            json!({ "op": "update_properties", "path": pl.new_path, "set": {
            "channel": to, "seq": pl.new_seq,
            "moved_from": from, "moved_from_seq": pl.post.seq,
            "moved_by": m.handle, "moved": moved_at } }),
        );
        steps.push(json!({ "op": "replace_note", "path": pl.post.path,
                           "expected_revision": pl.revision, "content": stub }));
    }
    let paths: Vec<&str> = plans
        .iter()
        .flat_map(|pl| [pl.new_path.as_str(), pl.post.path.as_str()])
        .collect();
    for p in &paths {
        app.st.write_in_flight(p, &now())?;
    }
    let res = match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(v) => v,
        Err(e) if e.definitely_not_applied() => {
            for p in &paths {
                app.st.write_abandoned(p)?;
            }
            undo(&plans, plans.len())?;
            tracing::warn!("move {from} → {to}: nothing written: {e}");
            if matches!(e, crate::vaultdb::Error::Api { status: 409, .. }) {
                return Err(ApiError::new(
                    409,
                    "changed",
                    "a post of the thread was changed meanwhile; nothing was moved, try again",
                ));
            }
            return Err(e.into());
        }
        Err(e) => {
            tracing::warn!("move {from} → {to}: outcome unknown, left pending: {e}");
            return Err(e.into());
        }
    };
    let rev_of = |path: &str| {
        res["files"]
            .as_array()
            .and_then(|fs| fs.iter().find(|f| f["path"].as_str() == Some(path)))
            .and_then(|f| f["revision"].as_str())
            .unwrap_or("")
            .to_string()
    };
    for pl in &plans {
        let (new_rev, stub_rev) = (rev_of(&pl.new_path), rev_of(&pl.post.path));
        app.st.write_done(&pl.new_path, &new_rev)?;
        app.st.write_done(&pl.post.path, &stub_rev)?;
        app.st
            .mark_published(&to, pl.new_seq, &new_rev, &pl.published, None)?;
        app.st.finish_move(&from, pl.post.seq, &stub_rev)?;
    }
    {
        let mut idx = app.files.write().unwrap();
        for pl in &plans {
            idx.insert(pl.new_path.clone());
        }
    }
    for pl in &plans {
        app.emit(Event::Post {
            channel: to.clone(),
            seq: pl.new_seq,
            id: pl.post.id.clone(),
            author: pl.author.clone(),
        });
    }
    app.emit(Event::Moved {
        channel: from.clone(),
        to: to.clone(),
        ids: plans.iter().map(|pl| pl.post.id.clone()).collect(),
    });
    tracing::info!(
        "{} moved {} post(s) from {from} to {to}: {}",
        m.handle,
        plans.len(),
        plans
            .iter()
            .map(|pl| format!("{} → {}", pl.post.seq, pl.new_seq))
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(json!({
        "channel": to,
        "moved": plans.iter().map(|pl| json!({
            "id": pl.post.id, "from_seq": pl.post.seq, "seq": pl.new_seq, "path": pl.new_path,
        })).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_in_the_new_channel() {
        assert_eq!(
            new_path(
                "Channels/general/Posts/2026-12/20261218T130800Z-000003-arturo.md",
                "general",
                "ideas",
                7,
                "arturo",
                ""
            ),
            "Channels/ideas/Posts/2026-12/20261218T130800Z-000007-arturo.md"
        );
        // A name not in Sideband's form: one from the publication time.
        assert_eq!(
            new_path(
                "Channels/general/Posts/odd.md",
                "general",
                "ideas",
                2,
                "builder",
                "2026-11-02T08:00:00Z"
            ),
            "Channels/ideas/Posts/2026-11/20261102T080000Z-000002-builder.md"
        );
    }
}
