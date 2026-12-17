//! Channels (§8). The configured channels exist as `Channels/<name>/_channel.md`, whose
//! frontmatter holds the topic and whose body describes the channel. One channel is
//! enough at first (M2); creating channels from clients comes with use (M5).

use serde_json::{Value, json};

use crate::app::{ApiResult, App, now};
use crate::posts::channel_dir;

fn path_of(channel: &str) -> String {
    format!("{}/_channel.md", channel_dir(channel))
}

/// Create the description of each configured channel that has none.
pub async fn ensure(app: &App) -> anyhow::Result<()> {
    for c in &app.cfg.server.channels {
        let path = path_of(c);
        if app.db.read_note(&path).await?.is_some() {
            continue;
        }
        let props = json!({ "type": "sideband-channel", "name": c, "topic": "", "created": now() });
        app.st.write_in_flight(&path, &now())?;
        match app
            .db
            .write(
                "create_note",
                json!({ "path": path, "properties": props, "body": "" }),
            )
            .await
        {
            Ok(r) => {
                app.st
                    .write_done(&path, r["revision"].as_str().unwrap_or_default())?;
                tracing::info!("created channel {c}");
            }
            Err(e) => {
                if e.definitely_not_applied() {
                    app.st.write_abandoned(&path)?;
                }
                return Err(e.into());
            }
        }
    }
    Ok(())
}

pub async fn list(app: &App) -> ApiResult<Value> {
    let paths: Vec<String> = app.cfg.server.channels.iter().map(|c| path_of(c)).collect();
    let notes = app.db.read_many(&paths).await?;
    let mut out = vec![];
    for c in &app.cfg.server.channels {
        let n = notes
            .iter()
            .find(|n| n["path"].as_str() == Some(&path_of(c)));
        let topic = n
            .and_then(|n| n["properties"]["topic"].as_str())
            .unwrap_or("");
        let description = n.and_then(|n| n["body"].as_str()).unwrap_or("").trim();
        out.push(json!({
            "name": c,
            "topic": topic,
            "description": description,
            "description_html": app.render(description, &channel_dir(c)),
            "last_seq": app.st.last_seq(c)?,
        }));
    }
    Ok(json!({ "channels": out }))
}
