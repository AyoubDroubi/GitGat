//! Which addresses a token may be sent to.

use std::net::IpAddr;

use reqwest::Url;

use crate::LockError;

/// The root of a Keeper: `https`, or `http` on this computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeeperAddress(Url);

impl KeeperAddress {
    pub fn parse(raw: &str) -> Result<Self, LockError> {
        let url = Url::parse(raw.trim()).map_err(|_| LockError::Address)?;
        let private = url.scheme() == "https" || url.scheme() == "http" && is_loopback(&url);
        let bare = url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query().is_none()
            && url.fragment().is_none();
        if private && bare && url.has_host() {
            Ok(Self(url))
        } else {
            Err(LockError::Address)
        }
    }

    pub fn host(&self) -> &str {
        self.0.host_str().unwrap_or_default()
    }

    /// `path` is made of fixed text and GUIDs, so nothing needs quoting.
    pub(crate) fn join(&self, path: &str) -> String {
        format!("{}{path}", self.0)
    }

    pub(crate) fn is_encrypted(&self) -> bool {
        self.0.scheme() == "https"
    }
}

fn is_loopback(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    let ip = host.trim_start_matches('[').trim_end_matches(']');
    host == "localhost" || ip.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn https_and_this_computer_are_accepted() {
        for (raw, host) in [
            ("https://keeper.example.com", "keeper.example.com"),
            (" https://keeper.example.com:8443/ ", "keeper.example.com"),
            ("http://127.0.0.1:8080", "127.0.0.1"),
            ("http://[::1]:8080", "[::1]"),
            ("http://localhost:8080", "localhost"),
        ] {
            assert_eq!(KeeperAddress::parse(raw).unwrap().host(), host, "{raw}");
        }
    }

    #[test]
    fn everything_else_is_refused() {
        for raw in [
            "",
            "keeper.example.com",
            "http://keeper.example.com",
            "http://127.0.0.1.example.com",
            "http://localhost.example.com",
            "https://sara@keeper.example.com",
            "https://sara:secret@keeper.example.com",
            "https://keeper.example.com/other",
            "https://keeper.example.com/?a=b",
            "https://keeper.example.com/#a",
            "file:///x",
            "ftp://keeper.example.com",
        ] {
            let parsed = KeeperAddress::parse(raw);
            assert!(matches!(parsed, Err(LockError::Address)), "{raw}");
        }
    }
}
