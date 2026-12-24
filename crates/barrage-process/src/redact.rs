//! Secret redaction for process output. Ported from v1 `sanitize` and extended
//! with URL userinfo, authorization headers, bearer tokens and bare JWTs.
//!
//! Every pass builds a new string from slices of its input, so offsets always
//! refer to the original text and stay on UTF-8 boundaries.

use std::sync::{PoisonError, RwLock};

const MASK: &str = "***";
const TOKEN_PREFIXES: [&str; 6] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// Addresses known to hold a secret, as they are and as they are shown.
static KNOWN: RwLock<Vec<(String, String)>> = RwLock::new(Vec::new());

/// Remembers the credentials in `url`, an address from the configuration, so
/// that [`redact`] masks them wherever they turn up. The rules below look at
/// text without knowing what it is, and some passwords look like a port or a
/// path. Everything up to the last `@` counts, for `http(s)` also without a
/// colon.
pub fn mask_address(url: &str) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return;
    };
    let is_http = ["http", "https"]
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s));
    let Some((userinfo, _)) = rest.rsplit_once('@') else {
        return;
    };
    if userinfo.is_empty() || !(is_http || userinfo.contains(':')) {
        return;
    }
    let secret = format!("{userinfo}@");
    let mut known = KNOWN.write().unwrap_or_else(PoisonError::into_inner);
    if !known.iter().any(|(s, _)| *s == secret) {
        known.push((secret, format!("{MASK}@")));
        // A longer one may contain a shorter one.
        known.sort_by_key(|(s, _)| std::cmp::Reverse(s.len()));
    }
}

fn redact_known(text: &str) -> String {
    let known = KNOWN.read().unwrap_or_else(PoisonError::into_inner);
    known.iter().fold(text.to_owned(), |text, (secret, shown)| {
        text.replace(secret, shown)
    })
}

/// Masks credentials that git, git-lfs or credential helpers may echo:
/// GitHub tokens, userinfo, query strings and fragments of addresses, `Authorization:` header values, `Bearer`
/// tokens and bare JWTs.
pub fn redact(text: &str) -> String {
    let out = redact_known(text);
    let out = redact_prefixed_tokens(&out);
    let out = redact_url_userinfo(&out);
    let out = redact_scp_userinfo(&out);
    let out = redact_url_query(&out);
    let out = redact_authorization_headers(&out);
    let out = redact_bearer_tokens(&out);
    redact_jwts(&out)
}

fn is_token_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | ']')
}

fn redact_prefixed_tokens(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in TOKEN_PREFIXES {
        let mut next = String::with_capacity(out.len());
        let mut pos = 0;
        while let Some(relative) = out[pos..].find(prefix) {
            let start = pos + relative;
            let end = out[start..]
                .find(is_token_end)
                .map_or(out.len(), |offset| start + offset);
            next.push_str(&out[pos..start]);
            next.push_str(MASK);
            pos = end;
        }
        next.push_str(&out[pos..]);
        out = next;
    }
    out
}

/// Masks the part before `@` in every `scheme://` address. For `http(s)` a
/// bare token (no colon) is common for PATs, so the colon is optional there;
/// elsewhere only `user:secret@` is one (a bare `git@` is not secret).
///
/// A password may hold a raw `/`, although it should not. Then the address
/// has a colon but no `@` before the first `/`, and what follows the colon is
/// not a port. Not recognised: such a password that starts like a port
/// (`user:80/x@host`) and a bare token with a `/`; both look like a path.
fn redact_url_userinfo(text: &str) -> String {
    const MARKER: &str = "://";
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(relative) = text[pos..].find(MARKER) {
        let marker = pos + relative;
        let start = marker + MARKER.len();
        let is_scheme = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
        let scheme = text[pos..marker].rsplit(|c| !is_scheme(c)).next();
        let is_http = scheme.is_some_and(|s| {
            // Text may stick to it: `=https://`, but also `xhttps://`.
            let s = s.to_ascii_lowercase();
            s.ends_with("http") || s.ends_with("https")
        });
        let rest = &text[start..];
        let word = &rest[..rest.find(char::is_whitespace).unwrap_or(rest.len())];
        let authority = word.split('/').next().unwrap_or(word);
        // The last `@`: a password may contain a raw one.
        let userinfo = match authority.rfind('@') {
            Some(end) => (is_http || authority[..end].contains(':')).then_some(end),
            None => match authority.split_once(':') {
                Some((user, port))
                    if !user.starts_with('[')
                        && !port.is_empty()
                        && !port.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    word.rfind('@')
                }
                _ => None,
            },
        };
        out.push_str(&text[pos..start]);
        pos = start;
        if let Some(end) = userinfo.filter(|end| *end > 0) {
            out.push_str(MASK);
            pos = start + end;
        }
    }
    out.push_str(&text[pos..]);
    out
}

/// Masks `user:secret` in the short form `user:secret@host:path`.
fn redact_scp_userinfo(text: &str) -> String {
    let is_end =
        |c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '<' | '>' | '(' | '=');
    let is_name = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    };
    let mut out = String::with_capacity(text.len());
    for word in text.split_inclusive(is_end) {
        let secret_end = word.rfind('@').filter(|at| {
            let (user, secret) = word[..*at].split_once(':').unwrap_or_default();
            let (host, path) = word[at + 1..].split_once(':').unwrap_or_default();
            is_name(user)
                && !secret.is_empty()
                // `C:/folder/a@b` is a path, `ssh://` has been looked at.
                && !secret.starts_with(['/', '\\'])
                && is_name(host)
                && path.starts_with(|c| !is_end(c))
        });
        match secret_end {
            Some(at) => {
                out.push_str(MASK);
                out.push_str(&word[at..]);
            }
            None => out.push_str(word),
        }
    }
    out
}

/// Masks the query of an `http(s)://` URL (any case), and a fragment that holds
/// a `name=value`: signed addresses and sign-in answers carry secrets there.
fn redact_url_query(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(relative) = lower[pos..].find("http") {
        let start = pos + relative;
        let is_url = ["http://", "https://"]
            .iter()
            .any(|scheme| lower[start..].starts_with(scheme));
        let end = text[start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .map_or(text.len(), |offset| start + offset);
        let url = &text[start..end];
        let secret = url.find('?').or_else(|| {
            let hash = url.find('#')?;
            url[hash..].contains('=').then_some(hash)
        });
        match secret {
            Some(query) if is_url && start + query + 1 < end => {
                out.push_str(&text[pos..=start + query]);
                out.push_str(MASK);
                pos = end;
            }
            _ => {
                let next = start + "http".len();
                out.push_str(&text[pos..next]);
                pos = next;
            }
        }
    }
    out.push_str(&text[pos..]);
    out
}

fn redact_authorization_headers(text: &str) -> String {
    const HEADER: &str = "authorization:";
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(relative) = lower[pos..].find(HEADER) {
        let after_colon = pos + relative + HEADER.len();
        let value_start = after_colon
            + (text[after_colon..].len()
                - text[after_colon..].trim_start_matches([' ', '\t']).len());
        let line_end = text[value_start..]
            .find(['\r', '\n'])
            .map_or(text.len(), |offset| value_start + offset);
        let value = &text[value_start..line_end];
        // Keep a leading auth scheme word ("Bearer", "Basic", ...) for context.
        let secret_start = match value.split_once(' ') {
            Some((scheme, _)) if scheme.chars().all(|c| c.is_ascii_alphabetic()) => {
                value_start + scheme.len() + 1
            }
            _ => value_start,
        };
        out.push_str(&text[pos..secret_start]);
        if secret_start < line_end {
            out.push_str(MASK);
        }
        pos = line_end;
    }
    out.push_str(&text[pos..]);
    out
}

fn redact_bearer_tokens(text: &str) -> String {
    const MARKER: &str = "bearer ";
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(relative) = lower[pos..].find(MARKER) {
        let start = pos + relative + MARKER.len();
        let end = text[start..]
            .find(is_token_end)
            .map_or(text.len(), |offset| start + offset);
        out.push_str(&text[pos..start]);
        out.push_str(if start < end { MASK } else { "" });
        pos = end;
    }
    out.push_str(&text[pos..]);
    out
}

/// Masks `eyJ<b64url>.<b64url>.<b64url>` (header.payload.signature).
fn redact_jwts(text: &str) -> String {
    const START: &str = "eyJ";
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    while let Some(relative) = text[pos..].find(START) {
        let start = pos + relative;
        let run_len = text[start..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
            .unwrap_or(text.len() - start);
        let parts: Vec<&str> = text[start..start + run_len].split('.').collect();
        let is_jwt = parts.len() == 3 && parts[0].len() > START.len() && !parts[1].is_empty();
        out.push_str(&text[pos..start]);
        if is_jwt {
            out.push_str(MASK);
            pos = start + run_len;
        } else {
            out.push_str(START);
            pos = start + START.len();
        }
    }
    out.push_str(&text[pos..]);
    out
}

#[cfg(test)]
mod tests {
    use super::{mask_address, redact};

    #[test]
    fn the_known_address_is_masked_whatever_it_looks_like() {
        for (url, shown) in [
            (
                "https://user:80/x1y2@known.example/r",
                "https://***@known.example/r",
            ),
            (
                "https://x3/y4@known.example/r",
                "https://***@known.example/r",
            ),
        ] {
            assert_eq!(redact(url), url, "the rules alone cannot tell");
            mask_address(url);
            assert_eq!(
                redact(&format!("at '{url}/': no")),
                format!("at '{shown}/': no")
            );
        }
        for plain in ["ssh://git@plain.example/r", "git@plain.example:r", "C:/a@b"] {
            mask_address(plain);
            assert_eq!(redact(plain), plain);
        }
    }

    #[test]
    fn redacts_github_tokens_and_url_credentials() {
        let clean = redact("ghp_secret https://user:pass@example.com github_pat_abc");
        for secret in ["ghp_secret", "user:pass", "github_pat_abc"] {
            assert!(!clean.contains(secret), "{clean}");
        }
        assert!(clean.contains("***"));
        assert!(clean.contains("@example.com"));
    }

    #[test]
    fn redacts_bearer_and_authorization_values() {
        let clean = redact("Authorization: Bearer eyJhbGciOi.payload.sig");
        assert_eq!(clean, "Authorization: Bearer ***");
        let clean = redact("sent header bearer abc123, retrying");
        assert_eq!(clean, "sent header bearer ***, retrying");
        let clean = redact("Authorization: Basic dXNlcjpwYXNz\nnext line");
        assert_eq!(clean, "Authorization: Basic ***\nnext line");
    }

    #[test]
    fn leaves_plain_text_and_non_credential_at_signs() {
        let text = "fatal: https://host:80 contact me@example.com basic usage";
        assert_eq!(redact(text), text);
        let text = "From https://github.com/org/repo.git";
        assert_eq!(redact(text), text);
    }

    #[test]
    fn does_not_panic_on_multibyte_after_empty_values() {
        for text in [
            "Authorization: 
خطأ",
            "Bearer 
خطأ",
            "bearer ,,é tail",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn redacts_token_only_url_userinfo() {
        let clean = redact("remote: https://abcdef0123456789pat@dev.azure.com/org/proj/_git/repo");
        assert_eq!(
            clean,
            "remote: https://***@dev.azure.com/org/proj/_git/repo"
        );
    }

    #[test]
    fn a_password_with_a_raw_at_sign_is_masked_whole() {
        assert_eq!(
            redact("https://user:p@ss@host/x and https://host/a@b"),
            "https://***@host/x and https://host/a@b"
        );
    }

    #[test]
    fn url_queries_are_masked() {
        assert_eq!(
            redact("fatal: 'HTTPS://host/r.git?sig=abc&x=1/': no; is http up? yes, at http://h/?"),
            "fatal: 'HTTPS://host/r.git?***': no; is http up? yes, at http://h/?"
        );
        assert_eq!(redact("خطأ https://h/a?ش=1 تم"), "خطأ https://h/a?*** تم");
    }

    #[test]
    fn url_scheme_is_case_insensitive_and_ssh_password_is_masked() {
        assert_eq!(redact("HTTPS://user:pw@Host/x"), "HTTPS://***@Host/x");
        assert_eq!(redact("ssh://user:pw@host/x"), "ssh://***@host/x");
        assert_eq!(redact("SSH://git@host/x"), "SSH://git@host/x");
    }

    #[test]
    fn a_password_with_a_raw_slash_is_masked_whole() {
        for (text, expected) in [
            ("https://user:pa/ss123@host/r", "https://***@host/r"),
            (
                "'http://u:a/b@c/d@host:80/r': no",
                "'http://***@host:80/r': no",
            ),
            ("ssh://git:a/b@host/r", "ssh://***@host/r"),
        ] {
            assert_eq!(redact(text), expected);
        }
    }

    #[test]
    fn other_forms_of_an_address_with_a_password_are_masked() {
        for (text, expected) in [
            ("ftp://u:pw@host/x", "ftp://***@host/x"),
            ("socks5h://u:pw@proxy:1080", "socks5h://***@proxy:1080"),
            (
                "to 'user:pw@host:path/r.git' failed",
                "to '***@host:path/r.git' failed",
            ),
            (
                "https://host/cb#access_token=abc&x=1 next",
                "https://host/cb#*** next",
            ),
        ] {
            assert_eq!(redact(text), expected);
        }
    }

    #[test]
    fn ordinary_text_and_paths_are_kept() {
        for text in [
            "git@github.com:org/repo.git",
            "ftp://user@host/x",
            "https://host:8080/a@b/c",
            "https://[::1]:80/a@b",
            "https://host/page#section-2",
            "https://host/a:b@c",
            "C:/games/x@2x:y.png and C:\\a@b:c",
            "error:Content/a@b.uasset: bad",
            "contact:me@example.com: hello",
            "10:20:30 me@example.com wrote",
            "Content/مستوى:1@2/ملف",
        ] {
            assert_eq!(redact(text), text);
        }
    }

    #[test]
    fn redacts_bare_jwt() {
        let jwt = "eyJ0eXAiOiJKV1QifQ.eyJhdWQiOiJ4In0.c2lnLW5hdHVyZV8x";
        assert_eq!(redact(&format!("token {jwt} end")), "token *** end");
        assert_eq!(redact("eyJ alone and eyJ.x"), "eyJ alone and eyJ.x");
    }

    #[test]
    fn handles_multibyte_text() {
        let clean = redact("خطأ ghp_abc123 مستوى");
        assert_eq!(clean, "خطأ *** مستوى");
    }
}
