//! Routes: the JSON API (`/api/…`), live events (SSE), files, uploads and the web client.
//!
//! Every route but the web client's pages and assets needs LoginProxy's identity; writing
//! needs a handle too. State changes are never on `GET` (LoginProxy's CSRF rule, D11).

use std::convert::Infallible;
use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Path, Query, RawQuery, State};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::routing::{get, post, put};
use axum::{Json, Router, middleware};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_stream::wrappers::BroadcastStream;

use crate::app::{ApiError, ApiResult, Shared};
use crate::identity::Caller;
use crate::participants::Member;
use crate::{
    branding, channels, documents, files, flags, names, participants, posts, push, scratchpad,
    search, tiles, uploads, web, wiki,
};

pub fn router(app: Shared) -> Router {
    let api = Router::new()
        .route("/api/status", get(status))
        .route("/api/app", get(get_app).put(set_app_name))
        .route(
            "/api/app/icon",
            put(set_app_icon)
                .layer(DefaultBodyLimit::max(branding::ICON_MAX))
                .delete(remove_app_icon),
        )
        .route("/api/me", get(me))
        .route("/api/me/handle", post(choose_handle))
        .route("/api/me/settings", put(set_settings))
        .route("/api/me/channel-layout", put(set_layout))
        .route("/api/me/read", post(mark_read))
        .route("/api/me/flags", post(set_flag))
        .route(
            "/api/me/push",
            get(get_push).put(put_push).delete(delete_push),
        )
        .route("/api/me/push/muted", put(mute_push))
        .route("/api/flags", get(list_flags))
        .route("/api/participants", get(list_participants))
        .route("/api/participants/{handle}", get(get_participant))
        .route("/api/channels", get(list_channels).post(create_channel))
        .route("/api/channels/{ch}", get(get_channel).patch(change_channel))
        .route("/api/channels/{ch}/posts", get(list_posts).post(publish))
        .route("/api/channels/{ch}/drafts", post(new_draft))
        .route(
            "/api/channels/{ch}/scratchpad",
            get(get_scratchpad).put(put_entry).delete(delete_entry),
        )
        .route("/api/scratchpads", get(all_scratchpads))
        .route("/api/channels/{ch}/wiki", get(wiki_list))
        .route(
            "/api/channels/{ch}/wiki/{page}",
            get(wiki_get).put(wiki_put).delete(wiki_delete),
        )
        .route("/api/channels/{ch}/wiki/{page}/retitle", post(wiki_retitle))
        .route("/api/channels/{ch}/wiki/{page}/versions", get(wiki_history))
        .route(
            "/api/channels/{ch}/wiki/{page}/versions/{n}",
            get(wiki_version),
        )
        .route("/api/channels/{ch}/wiki/{page}/links", get(wiki_links))
        .route(
            "/api/channels/{ch}/scratchpad/removed/{id}",
            axum::routing::delete(erase_removed_entry),
        )
        .route("/api/drafts/{id}", get(get_draft).delete(discard_draft))
        // A file's body is streamed and checked against 4 GiB by the handler.
        .route(
            "/api/drafts/{id}/files/{name}",
            put(uploads::put_file)
                .layer(DefaultBodyLimit::disable())
                .delete(delete_draft_file),
        )
        .route("/api/posts", get(recent_posts))
        .route(
            "/api/posts/{id}",
            get(get_post).patch(edit_post).delete(delete_post),
        )
        .route("/api/posts/{id}/versions", get(post_versions))
        .route("/api/posts/{id}/conversation", get(post_conversation))
        .route("/api/posts/{id}/move", post(move_post))
        .route(
            "/api/posts/{id}/attachments",
            axum::routing::delete(remove_attachment),
        )
        .route("/api/documents", get(list_documents))
        .route("/api/documents/{*path}", get(get_document))
        .route("/api/notes/{*path}", get(get_note))
        .route("/api/search", get(search))
        .route("/api/render", post(render))
        .route("/api/events", get(events))
        .layer(DefaultBodyLimit::max(48 << 20))
        .layer(middleware::map_response(no_store));
    Router::new()
        .merge(api)
        .route("/files/{*path}", get(files::get_file).head(files::get_file))
        .route("/tiles/{z}/{x}/{y}", get(tiles::get_tile))
        .route(
            "/uploads",
            post(uploads::tus_create)
                .options(uploads::tus_options)
                .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/uploads/{id}",
            get(uploads::tus_item)
                .head(uploads::tus_item)
                .patch(uploads::tus_item)
                .delete(uploads::tus_item)
                .layer(DefaultBodyLimit::disable()),
        )
        .route_service("/mcp", crate::mcp::service(app.clone()))
        .route("/", get(web::index))
        .route("/login", get(web::index).post(web::login))
        .route("/logout", post(web::logout))
        .route("/c/{*rest}", get(web::index))
        .route("/p/{id}", get(web::index))
        .route("/recent", get(web::index))
        .route("/search", get(web::index))
        .route("/vault/{*rest}", get(web::index))
        .route("/assets/sideband.webmanifest", get(branding::manifest))
        .route("/assets/app-icon.png", get(branding::icon))
        .route("/assets/{*name}", get(web::asset))
        .with_state(app)
}

async fn no_store(mut r: Response) -> Response {
    r.headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    r.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    r
}

async fn status(State(app): State<Shared>, _c: Caller) -> Json<Value> {
    Json(json!({
        "sideband": env!("CARGO_PKG_VERSION"),
        "vaultdb": app.db.version,
        "channels": app.channels.read().unwrap().names(),
    }))
}

async fn get_app(State(app): State<Shared>, _c: Caller) -> Json<Value> {
    Json(app.branding.read().unwrap().to_value())
}

async fn set_app_name(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<branding::NameInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(branding::set_name(&app, &m, i).await?))
}

async fn set_app_icon(
    State(app): State<Shared>,
    m: Member,
    png: axum::body::Bytes,
) -> ApiResult<Json<Value>> {
    Ok(Json(branding::set_icon(&app, &m, png).await?))
}

async fn remove_app_icon(State(app): State<Shared>, m: Member) -> ApiResult<Json<Value>> {
    Ok(Json(branding::remove_icon(&app, &m).await?))
}

async fn me(State(app): State<Shared>, c: Caller) -> Json<Value> {
    let p = app.people.read().unwrap().by_user(&c.user_id).cloned();
    Json(json!({
        "user_id": c.user_id,
        "session_id": c.session_id,
        "kind": c.kind.as_str(),
        "admin": app.cfg.is_admin(&c),
        "handle": p.as_ref().map(|p| p.handle.clone()),
        "joined": p.as_ref().map(|p| p.joined.clone()),
        "settings": p.as_ref().map(|p| p.settings()),
        "channel_layout": p.as_ref().map(|p| p.channel_layout.to_value()),
        "flags": p.map(|p| p.flags),
    }))
}

async fn set_flag(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<flags::FlagInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(flags::set(&app, &m, i).await?))
}

async fn get_push(State(app): State<Shared>, m: Member) -> ApiResult<Json<Value>> {
    Ok(Json(push::settings(&app, &m)?))
}

async fn put_push(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<push::DeviceInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(push::save_device(&app, &m, i)?))
}

async fn delete_push(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<push::EndpointInput>,
) -> ApiResult<Json<Value>> {
    app.st
        .drop_push_device(&i.endpoint, Some(&m.caller.user_id))?;
    Ok(Json(json!({ "ok": true })))
}

async fn mute_push(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<push::MuteInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(push::mute(&app, &m, i)?))
}

async fn list_flags(
    State(app): State<Shared>,
    _c: Caller,
    Query(q): Query<flags::ListQuery>,
) -> ApiResult<Json<Value>> {
    let mut v = flags::list(&app, q).await?;
    if let Some(ls) = v["participants"].as_array_mut() {
        let mut ps: Vec<&mut Value> = vec![];
        for l in ls.iter_mut() {
            if let Some(a) = l["posts"].as_array_mut() {
                ps.extend(a.iter_mut());
            }
        }
        posts::add_reply_counts(&app, ps).await?;
    }
    Ok(Json(v))
}

async fn set_settings(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<participants::SettingsInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(participants::set_settings(&app, &m, i).await?))
}

async fn set_layout(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<participants::LayoutInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(participants::set_layout(&app, &m, i).await?))
}

#[derive(Deserialize)]
struct HandleInput {
    handle: String,
}

async fn choose_handle(
    State(app): State<Shared>,
    c: Caller,
    Json(i): Json<HandleInput>,
) -> ApiResult<Json<Value>> {
    let p = participants::choose_handle(&app, &c, i.handle.trim()).await?;
    Ok(Json(json!({ "handle": p.handle, "joined": p.joined })))
}

async fn list_participants(State(app): State<Shared>, _c: Caller) -> Json<Value> {
    let all = app.people.read().unwrap().all();
    let list: Vec<Value> = all
        .into_iter()
        .map(|p| json!({ "handle": p.handle, "kind": p.kind, "joined": p.joined }))
        .collect();
    Json(json!({ "participants": list }))
}

async fn get_participant(
    State(app): State<Shared>,
    _c: Caller,
    Path(h): Path<String>,
) -> ApiResult<Json<Value>> {
    let p = app
        .people
        .read()
        .unwrap()
        .by_handle(&h)
        .cloned()
        .ok_or_else(|| ApiError::not_found("no such participant"))?;
    let note = app.db.read_note(&p.path).await?.unwrap_or(Value::Null);
    let body = note["content"]
        .as_str()
        .map(strip_frontmatter)
        .unwrap_or_default();
    Ok(Json(json!({
        "handle": p.handle, "kind": p.kind, "joined": p.joined, "path": p.path,
        "profile": body, "profile_html": app.render(&body, participants::FOLDER),
    })))
}

fn strip_frontmatter(s: &str) -> String {
    if let Some(rest) = s.strip_prefix("---\n")
        && let Some(i) = rest.find("\n---\n")
    {
        return rest[i + 5..].trim().to_string();
    }
    s.trim().to_string()
}

async fn list_channels(
    State(app): State<Shared>,
    c: Caller,
    RawQuery(q): RawQuery,
) -> ApiResult<Json<Value>> {
    let search = channels::Search::parse(q.as_deref());
    let mut out = channels::list(&app, &search)?;
    out["read"] = channels::read_marks(&app, &c.user_id)?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct ReadInput {
    channels: serde_json::Map<String, Value>,
}

/// How far you have read (D27): marks move forward only. Answers with all your marks.
async fn mark_read(
    State(app): State<Shared>,
    c: Caller,
    Json(i): Json<ReadInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(
        json!({ "read": channels::mark_read(&app, &c.user_id, &i.channels)? }),
    ))
}

async fn get_channel(
    State(app): State<Shared>,
    _c: Caller,
    Path(ch): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(channels::get(&app, &ch)?))
}

async fn create_channel(
    State(app): State<Shared>,
    m: Member,
    Json(i): Json<channels::NewChannel>,
) -> ApiResult<Json<Value>> {
    Ok(Json(channels::create(&app, &m, i).await?))
}

async fn change_channel(
    State(app): State<Shared>,
    m: Member,
    Path(ch): Path<String>,
    Json(i): Json<channels::ChannelChange>,
) -> ApiResult<Json<Value>> {
    Ok(Json(channels::change(&app, &m, &ch, i).await?))
}

async fn move_post(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
    Json(i): Json<crate::moves::MoveInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(crate::moves::move_post(&app, &m, &id, i).await?))
}

async fn remove_attachment(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
    Json(i): Json<crate::removals::RemoveInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(crate::removals::remove(&app, &m, &id, i).await?))
}

async fn delete_post(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
    Json(i): Json<crate::deletions::DeleteInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(crate::deletions::delete(&app, &m, &id, i).await?))
}

async fn edit_post(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
    Json(i): Json<crate::edits::EditInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(crate::edits::edit(&app, &m, &id, i).await?))
}

async fn post_versions(
    State(app): State<Shared>,
    _c: Caller,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(crate::edits::versions(&app, &id).await?))
}

async fn recent_posts(
    State(app): State<Shared>,
    _c: Caller,
    Query(q): Query<posts::RecentQuery>,
) -> ApiResult<Json<Value>> {
    let mut v = posts::recent(&app, q).await?;
    if let Some(ps) = v["posts"].as_array_mut() {
        posts::add_reply_counts(&app, ps.iter_mut()).await?;
    }
    Ok(Json(v))
}

async fn list_posts(
    State(app): State<Shared>,
    _c: Caller,
    Path(ch): Path<String>,
    Query(q): Query<posts::ListQuery>,
) -> ApiResult<Json<Value>> {
    let mut v = posts::list(&app, &ch, q).await?;
    if let Some(ps) = v["posts"].as_array_mut() {
        posts::add_reply_counts(&app, ps.iter_mut()).await?;
    }
    Ok(Json(v))
}

async fn publish(
    State(app): State<Shared>,
    m: Member,
    Path(ch): Path<String>,
    Json(input): Json<posts::PostInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(posts::publish(&app, &m, &ch, input).await?))
}

async fn new_draft(
    State(app): State<Shared>,
    m: Member,
    Path(ch): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(posts::new_draft(&app, &m, &ch)?))
}

async fn get_draft(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(uploads::get_draft(&app, &m, &id).await?))
}

async fn discard_draft(
    State(app): State<Shared>,
    m: Member,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    posts::own_draft(&app, &m, &id)?;
    let n = uploads::discard(&app, &id, "discarded").await?;
    Ok(Json(
        json!({ "id": id, "discarded": true, "files_deleted": n }),
    ))
}

async fn delete_draft_file(
    State(app): State<Shared>,
    m: Member,
    Path((id, name)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    uploads::delete_file(&app, &m, &id, &name).await?;
    Ok(Json(json!({ "deleted": name })))
}

async fn get_post(
    State(app): State<Shared>,
    _c: Caller,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let mut v = posts::get(&app, &id).await?;
    posts::add_reply_counts(&app, std::iter::once(&mut v)).await?;
    Ok(Json(v))
}

/// A post's conversation, as an outline (the web client's side pane).
async fn post_conversation(
    State(app): State<Shared>,
    _c: Caller,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(posts::conversation(&app, &id).await?))
}

/// Any note in the vault, rendered: every member may read the whole vault (D2).
async fn get_note(
    State(app): State<Shared>,
    _c: Caller,
    Path(path): Path<String>,
) -> ApiResult<Json<Value>> {
    if !names::safe_vault_path(&path) || !path.to_ascii_lowercase().ends_with(".md") {
        return Err(ApiError::not_found("no such note"));
    }
    let n = app
        .db
        .read_note(&path)
        .await?
        .ok_or_else(|| ApiError::not_found("no such note"))?;
    let body = n["content"]
        .as_str()
        .map(strip_frontmatter)
        .unwrap_or_default();
    let dir = path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    Ok(Json(json!({
        "path": path, "revision": n["revision"], "properties": n["properties"],
        "body": body, "html": app.render(&body, dir),
    })))
}

#[derive(Deserialize)]
struct RenderInput {
    markdown: String,
    /// The folder links are relative to (a channel's posts by default).
    channel: Option<String>,
    /// Relative to the channel's wiki instead (D26): a page's preview.
    #[serde(default)]
    wiki: bool,
}

/// The composer's preview, rendered as published posts are (D12).
async fn list_documents(
    State(app): State<Shared>,
    _c: Caller,
    Query(q): Query<documents::ListQuery>,
) -> ApiResult<Json<Value>> {
    Ok(Json(documents::list(&app, q).await?))
}

async fn search(
    State(app): State<Shared>,
    _c: Caller,
    Query(q): Query<search::SearchQuery>,
) -> ApiResult<Json<Value>> {
    Ok(Json(search::search(&app, q).await?))
}

async fn get_document(
    State(app): State<Shared>,
    _c: Caller,
    Path(path): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(documents::get(&app, &path)?))
}

async fn render(
    State(app): State<Shared>,
    _c: Caller,
    Json(i): Json<RenderInput>,
) -> ApiResult<Json<Value>> {
    if i.markdown.len() > app.cfg.limits.max_body_bytes {
        return Err(ApiError::new(413, "too_large", "too long to preview"));
    }
    let dir = match i.channel {
        Some(c) if app.has_channel(&c) && i.wiki => wiki::wiki_dir(&c),
        Some(c) if app.has_channel(&c) => format!("{}/Posts", posts::channel_dir(&c)),
        _ => String::new(),
    };
    Ok(Json(json!({ "html": app.render(&i.markdown, &dir) })))
}

async fn all_scratchpads(State(app): State<Shared>, _c: Caller) -> ApiResult<Json<Value>> {
    Ok(Json(scratchpad::list_all(&app).await?))
}

async fn get_scratchpad(
    State(app): State<Shared>,
    _c: Caller,
    Path(ch): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(scratchpad::list(&app, &ch).await?))
}

async fn put_entry(
    State(app): State<Shared>,
    m: Member,
    Path(ch): Path<String>,
    Json(i): Json<scratchpad::EntryInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(scratchpad::put(&app, &m, &ch, i).await?))
}

async fn delete_entry(
    State(app): State<Shared>,
    m: Member,
    Path(ch): Path<String>,
    Json(i): Json<scratchpad::DeleteInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(scratchpad::delete(&app, &m, &ch, i).await?))
}

async fn erase_removed_entry(
    State(app): State<Shared>,
    m: Member,
    Path((ch, id)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(scratchpad::erase_removed(&app, &m, &ch, &id).await?))
}

async fn wiki_list(
    State(app): State<Shared>,
    _c: Caller,
    Path(ch): Path<String>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::list(&app, &ch).await?))
}

async fn wiki_get(
    State(app): State<Shared>,
    _c: Caller,
    Path((ch, page)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::get(&app, &ch, &page).await?))
}

async fn wiki_put(
    State(app): State<Shared>,
    m: Member,
    Path((ch, page)): Path<(String, String)>,
    Json(i): Json<wiki::PageInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::put(&app, &m, &ch, &page, i).await?))
}

async fn wiki_delete(
    State(app): State<Shared>,
    m: Member,
    Path((ch, page)): Path<(String, String)>,
    Json(i): Json<wiki::DeleteInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::delete(&app, &m, &ch, &page, i).await?))
}

async fn wiki_retitle(
    State(app): State<Shared>,
    m: Member,
    Path((ch, page)): Path<(String, String)>,
    Json(i): Json<wiki::RetitleInput>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::retitle(&app, &m, &ch, &page, i).await?))
}

async fn wiki_history(
    State(app): State<Shared>,
    _c: Caller,
    Path((ch, page)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::history(&app, &ch, &page).await?))
}

async fn wiki_version(
    State(app): State<Shared>,
    _c: Caller,
    Path((ch, page, n)): Path<(String, String, u32)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::version(&app, &ch, &page, n).await?))
}

async fn wiki_links(
    State(app): State<Shared>,
    _c: Caller,
    Path((ch, page)): Path<(String, String)>,
) -> ApiResult<Json<Value>> {
    Ok(Json(wiki::links(&app, &ch, &page).await?))
}

/// Live events (SSE). The first event, `ready`, gives each channel's last seq; after a
/// `lagged` event, or a reconnect, clients catch up with `?after=<seq>`.
async fn events(
    State(app): State<Shared>,
    _c: Caller,
) -> ApiResult<Sse<impl Stream<Item = Result<SseEvent, Infallible>>>> {
    let rx = app.events.subscribe();
    let mut last = serde_json::Map::new();
    let names = app.channels.read().unwrap().names();
    for c in names {
        let seq = app.st.last_seq(&c)?;
        last.insert(c, json!(seq));
    }
    let ready = SseEvent::default()
        .event("ready")
        .data(json!({ "last_seq": last }).to_string());
    let rest = BroadcastStream::new(rx).map(|r| {
        Ok(match r {
            Ok(e) => {
                let v = serde_json::to_value(&e).unwrap_or_default();
                let ty = v["type"].as_str().unwrap_or("event").to_string();
                SseEvent::default().event(ty).data(v.to_string())
            }
            Err(tokio_stream::wrappers::errors::BroadcastStreamRecvError::Lagged(n)) => {
                SseEvent::default().event("lagged").data(n.to_string())
            }
        })
    });
    let stream = futures_util::stream::once(async { Ok(ready) }).chain(rest);
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(20))))
}
