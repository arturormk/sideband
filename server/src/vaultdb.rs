//! Thin client for the VaultDB JSON API (docs/VaultDB-API.md, version 1.x).
//!
//! The only place that knows VaultDB's wire format. Values always travel as
//! JSON arguments (and query values as `params`), never spliced into SQL.

use std::path::PathBuf;
use std::time::Duration;

use reqwest::{Body, StatusCode, Url, header};
use serde_json::{Value, json};
use tokio::sync::RwLock;

/// Where the vault's bearer token comes from (PLAN.md §2.4, D5).
#[derive(Debug, Clone)]
pub enum TokenSource {
    /// `<vault>/.vaultdb/server.token`, when Sideband runs as the vault's owner.
    File(PathBuf),
    /// A shell command that prints the token (whatever the deployment provides).
    Command(String),
}

impl TokenSource {
    pub async fn read(&self) -> Result<String, Error> {
        let raw = match self {
            TokenSource::File(p) => tokio::fs::read_to_string(p)
                .await
                .map_err(|e| Error::Token(format!("{}: {e}", p.display())))?,
            TokenSource::Command(c) => {
                let out = tokio::process::Command::new("sh")
                    .arg("-c")
                    .arg(c)
                    .output()
                    .await
                    .map_err(|e| Error::Token(format!("{c}: {e}")))?;
                if !out.status.success() {
                    return Err(Error::Token(format!("{c}: exit {}", out.status)));
                }
                String::from_utf8_lossy(&out.stdout).into_owned()
            }
        };
        let t = raw.trim().to_string();
        if t.is_empty() {
            return Err(Error::Token("empty token".into()));
        }
        Ok(t)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// VaultDB answered with an error object (or a plain-text pre-operation error).
    #[error("vaultdb {status} {kind}: {message}")]
    Api {
        status: u16,
        kind: String,
        message: String,
        /// Versions VaultDB kept aside while failing (`yours` or `other`): tell the person.
        conflict_copies: Vec<Value>,
    },
    /// The request never reached VaultDB (connection refused, DNS, …): nothing was applied.
    #[error("vaultdb unreachable: {0}")]
    Unsent(String),
    /// Sent, but no answer or an unreadable one: the outcome of a write is UNKNOWN.
    #[error("vaultdb answer lost: {0}")]
    Transport(String),
    #[error("vaultdb token: {0}")]
    Token(String),
    #[error("vaultdb version {0} is not supported: Sideband needs 1.x, at least {MIN_VERSION}")]
    Version(String),
}

impl Error {
    pub fn kind(&self) -> &str {
        match self {
            Error::Api { kind, .. } => kind,
            Error::Unsent(_) => "unsent",
            Error::Transport(_) => "transport",
            Error::Token(_) => "token",
            Error::Version(_) => "version",
        }
    }
    /// Conflict copies a failed write made (`error.conflict_copies`, VaultDB D36).
    pub fn conflict_copies(&self) -> &[Value] {
        match self {
            Error::Api {
                conflict_copies, ..
            } => conflict_copies,
            _ => &[],
        }
    }

    /// True when VaultDB definitely did not apply the request (C14: an error changed nothing).
    pub fn definitely_not_applied(&self) -> bool {
        matches!(
            self,
            Error::Api { .. } | Error::Unsent(_) | Error::Token(_) | Error::Version(_)
        )
    }
}

/// The oldest VaultDB Sideband works with: relative wikilinks (VaultDB D40), which the
/// wiki writes (D26), and text deleted for good scrubbed from the index (VaultDB D41),
/// which D19–D21 promise. Earlier builds report `1.0.0-rc1`, or `1.0.0` from before
/// VaultDB D39 (VaultDB D42).
pub const MIN_VERSION: &str = "1.1.0-rc1";

/// True for a 1.x VaultDB at least [`MIN_VERSION`]; prereleases count (semver order).
pub fn supported_version(v: &str) -> bool {
    let min = semver::Version::parse(MIN_VERSION).unwrap();
    semver::Version::parse(v).is_ok_and(|v| v.major == 1 && v >= min)
}

/// VaultDB's hard upload limit (`MAX_UPLOAD`, 4 GiB), which is also Sideband's (D7).
/// Checked before sending; a 413 from VaultDB is final and never retried.
pub const MAX_UPLOAD: u64 = 4 << 30;

pub struct VaultDb {
    base: Url,
    http: reqwest::Client,
    source: TokenSource,
    token: RwLock<String>,
    pub version: String,
}

impl VaultDb {
    /// Read the token, then check `GET /api` reports a supported server ([`MIN_VERSION`]).
    pub async fn connect(base: &str, source: TokenSource) -> Result<Self, Error> {
        let base = Url::parse(base.trim_end_matches('/'))
            .and_then(|u| u.join("/"))
            .map_err(|e| Error::Transport(format!("bad url {base}: {e}")))?;
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .pool_max_idle_per_host(32)
            .build()
            .map_err(|e| Error::Transport(e.to_string()))?;
        let token = source.read().await?;
        let mut db = VaultDb {
            base,
            http,
            source,
            token: RwLock::new(token),
            version: String::new(),
        };
        let info = db.get_api().await?;
        let v = info["version"].as_str().unwrap_or("").to_string();
        if !supported_version(&v) {
            return Err(Error::Version(v));
        }
        db.version = v;
        Ok(db)
    }

    /// A URL under VaultDB's base, such as `uploads/<id>`.
    pub fn url(&self, rel: &str) -> Url {
        self.base.join(rel).unwrap()
    }

    pub fn http(&self) -> &reqwest::Client {
        &self.http
    }

    /// The current token, for a request whose streamed body can't be rebuilt.
    /// After a 401 on such a request, call `refresh_token` and let the client retry.
    pub async fn token(&self) -> String {
        self.token.read().await.clone()
    }

    pub async fn refresh_token(&self) -> Result<(), Error> {
        *self.token.write().await = self.source.read().await?;
        Ok(())
    }

    async fn get_api(&self) -> Result<Value, Error> {
        let url = self.base.join("api").unwrap();
        let resp = self
            .send_authed(|t| self.http.get(url.clone()).bearer_auth(t))
            .await?;
        decode(resp).await
    }

    /// Send with the current token; on 401 re-read the token once and retry
    /// (`--rotate-token` replaces it). Only for requests whose body can be rebuilt.
    pub async fn send_authed(
        &self,
        build: impl Fn(&str) -> reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, Error> {
        let t = self.token.read().await.clone();
        let resp = build(&t).send().await.map_err(send_err)?;
        if resp.status() != StatusCode::UNAUTHORIZED {
            return Ok(resp);
        }
        let fresh = self.source.read().await?;
        *self.token.write().await = fresh.clone();
        build(&fresh).send().await.map_err(send_err)
    }

    /// `POST /api/<op>`.
    pub async fn call(&self, op: &str, args: Value) -> Result<Value, Error> {
        let url = self.base.join(&format!("api/{op}")).unwrap();
        let resp = self
            .send_authed(|t| self.http.post(url.clone()).bearer_auth(t).json(&args))
            .await?;
        decode(resp).await
    }

    /// A write, retried a bounded number of times on `503 busy` only (PLAN.md §2.1).
    pub async fn write(&self, op: &str, args: Value) -> Result<Value, Error> {
        let mut delay = Duration::from_millis(200);
        for attempt in 0..3 {
            match self.call(op, args.clone()).await {
                Err(e) if e.kind() == "busy" && attempt < 2 => {
                    tokio::time::sleep(delay).await;
                    delay *= 4;
                }
                r => return r,
            }
        }
        unreachable!()
    }

    pub async fn query(&self, sql: &str, params: Value) -> Result<Value, Error> {
        self.call(
            "query",
            json!({ "sql": sql, "params": params, "limit": 1000 }),
        )
        .await
    }

    pub async fn changes(&self, since: Option<&str>, wait: f64) -> Result<Value, Error> {
        let mut args = json!({ "wait": wait, "limit": 500 });
        if let Some(s) = since {
            args["since"] = json!(s);
        }
        self.call("changes", args).await
    }

    /// `/files/<path>`, each segment percent-encoded.
    pub fn file_url(&self, path: &str) -> Url {
        let mut u = self.base.join("files/").unwrap();
        u.path_segments_mut()
            .unwrap()
            .pop_if_empty()
            .extend(path.split('/'));
        u
    }

    /// `PUT /files/<path>` with `If-None-Match: *`: create, never replace, from a stream
    /// of `len` bytes. A streamed body can't be sent twice: after a 401 the token is read
    /// again and the error says so, for the client to retry.
    pub async fn put_new_stream(&self, path: &str, len: u64, body: Body) -> Result<Value, Error> {
        if len > MAX_UPLOAD {
            return Err(Error::Api {
                status: 413,
                kind: "too_large".into(),
                message: format!("{len} bytes is over the 4 GiB limit (D7); not sent"),
                conflict_copies: vec![],
            });
        }
        let t = self.token.read().await.clone();
        let resp = self
            .http
            .put(self.file_url(path))
            .bearer_auth(&t)
            .header(header::IF_NONE_MATCH, "*")
            .header(header::CONTENT_LENGTH, len)
            .body(body)
            .send()
            .await
            .map_err(send_err)?;
        if resp.status() == StatusCode::UNAUTHORIZED {
            self.refresh_token().await?;
            return Err(Error::Api {
                status: 503,
                kind: "busy".into(),
                message: "VaultDB's token changed; send the file again".into(),
                conflict_copies: vec![],
            });
        }
        decode(resp).await
    }

    /// `read_note`; `Ok(None)` when there is no such file.
    pub async fn read_note(&self, path: &str) -> Result<Option<Value>, Error> {
        match self.call("read_note", json!({ "path": path })).await {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == "not_found" => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `read_notes` (properties and `body`) for any number of paths, 20 at a time, in
    /// order. Missing ones are left out.
    pub async fn read_many(&self, paths: &[String]) -> Result<Vec<Value>, Error> {
        let mut out = Vec::with_capacity(paths.len());
        for chunk in paths.chunks(20) {
            let r = self
                .call("read_notes", json!({ "paths": chunk, "part": "body" }))
                .await?;
            out.extend(r["notes"].as_array().cloned().unwrap_or_default());
        }
        Ok(out)
    }

    /// Every row of a query, paging on its first column (which must be unique and in
    /// `ORDER BY`): `sql` ends in `WHERE … AND <key> > :after ORDER BY <key>`.
    pub async fn query_all(&self, sql: &str, mut params: Value) -> Result<Vec<Value>, Error> {
        let mut rows = vec![];
        params["after"] = json!("");
        loop {
            let r = self.query(sql, params.clone()).await?;
            let page = r["rows"].as_array().cloned().unwrap_or_default();
            let Some(last) = page.last().map(|row| row[0].clone()) else {
                break;
            };
            rows.extend(page);
            if r["truncated"].as_bool() != Some(true) {
                break;
            }
            params["after"] = last;
        }
        Ok(rows)
    }
}

async fn decode(resp: reqwest::Response) -> Result<Value, Error> {
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| Error::Transport(e.to_string()))?;
    if status.is_success() {
        return serde_json::from_str(&text)
            .map_err(|e| Error::Transport(format!("{status}: unreadable body: {e}")));
    }
    // Operation errors are JSON; pre-operation errors (400 bad JSON, 401, 403, 415) are text.
    let (kind, message, conflict_copies) = match serde_json::from_str::<Value>(&text) {
        Ok(v) if v["error"].is_object() => (
            v["error"]["kind"].as_str().unwrap_or("unknown").to_string(),
            v["error"]["message"].as_str().unwrap_or("").to_string(),
            v["error"]["conflict_copies"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        ),
        _ => (format!("http_{}", status.as_u16()), text, vec![]),
    };
    Err(Error::Api {
        status: status.as_u16(),
        kind,
        message,
        conflict_copies,
    })
}

/// A connect failure means the request was never sent; anything else after sending is unknown.
fn send_err(e: reqwest::Error) -> Error {
    if e.is_connect() || e.is_builder() {
        Error::Unsent(e.to_string())
    } else {
        Error::Transport(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::supported_version;

    #[test]
    fn versions_before_relative_links_are_refused() {
        for v in ["1.1.0-rc1", "1.1.0", "1.1.1", "1.2.0-rc1", "1.9.3"] {
            assert!(supported_version(v), "{v}");
        }
        // 1.0.0-rc1: D39 to D41; 1.0.0: builds from before D39; others: not 1.x or not semver.
        for v in ["1.0.0-rc1", "1.0.0", "1.0.9", "0.1.0", "2.0.0", "", "1.1"] {
            assert!(!supported_version(v), "{v}");
        }
    }
}
