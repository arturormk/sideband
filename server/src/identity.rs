//! Who is asking: LoginProxy's identity headers, believed as received (D3, D11, C38).
//!
//! Only LoginProxy can reach Sideband's socket, and it removes every `X-Auth-*` header a
//! client sends before setting its own. Identity never comes from a request body or post.

use anyhow::bail;
use axum::http::HeaderMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Person,
    Service,
}

impl Kind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Service => "service",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Caller {
    /// LoginProxy's user UUID, lowercase: the participant.
    pub user_id: String,
    /// LoginProxy's session or access-token UUID: one connection of the participant (§7).
    pub session_id: String,
    pub kind: Kind,
}

/// A UUID in its canonical text form, lowercased.
pub fn parse_uuid(s: &str) -> anyhow::Result<String> {
    let s = s.trim().to_ascii_lowercase();
    let ok = s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        });
    if !ok {
        bail!("not a UUID");
    }
    Ok(s)
}

fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

impl Caller {
    /// The caller from LoginProxy's headers; `None` for an anonymous or malformed request.
    pub fn from_headers(h: &HeaderMap) -> Option<Caller> {
        let user_id = parse_uuid(header(h, "x-auth-user-id")?).ok()?;
        let session_id = parse_uuid(header(h, "x-auth-session-id")?).ok()?;
        let kind = match header(h, "x-auth-user-kind")? {
            "person" => Kind::Person,
            "service" => Kind::Service,
            _ => return None,
        };
        Some(Caller {
            user_id,
            session_id,
            kind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_loginproxy_headers() {
        let mut h = HeaderMap::new();
        assert!(Caller::from_headers(&h).is_none());
        h.insert(
            "x-auth-user-id",
            "6F9619FF-8B86-D011-B42D-00C04FC964FF".parse().unwrap(),
        );
        h.insert(
            "x-auth-session-id",
            "1b4e28ba-2fa1-11d2-883f-0016d3cca427".parse().unwrap(),
        );
        h.insert("x-auth-user-kind", "service".parse().unwrap());
        let c = Caller::from_headers(&h).unwrap();
        assert_eq!(c.user_id, "6f9619ff-8b86-d011-b42d-00c04fc964ff");
        assert_eq!(c.kind, Kind::Service);
        h.insert("x-auth-user-id", "../../etc".parse().unwrap());
        assert!(Caller::from_headers(&h).is_none());
    }
}
