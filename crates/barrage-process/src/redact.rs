//! Secret redaction for process output. Ported from v1 `sanitize` and extended
//! with URL userinfo, authorization headers, bearer tokens and bare JWTs.
//!
//! Every pass builds a new string from slices of its input, so offsets always
//! refer to the original text and stay on UTF-8 boundaries.

const MASK: &str = "***";
const TOKEN_PREFIXES: [&str; 6] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// Masks credentials that git, git-lfs or credential helpers may echo:
/// GitHub tokens, URL userinfo, `Authorization:` header values, `Bearer`
/// tokens and bare JWTs.
pub fn redact(text: &str) -> String {
    let out = redact_prefixed_tokens(text);
    let out = redact_url_userinfo(&out);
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

/// Masks everything between `http(s)://` (any case) and `@`; for `ssh://` only `user:secret@` (a bare `git@` is not secret) when it contains no `/` or
/// whitespace. A bare token (no colon) is common for PATs, so the colon is optional.
fn redact_url_userinfo(text: &str) -> String {
    let mut out = text.to_owned();
    for (scheme, colon_required) in [("https://", false), ("http://", false), ("ssh://", true)] {
        let lower = out.to_ascii_lowercase();
        let mut next = String::with_capacity(out.len());
        let mut pos = 0;
        while let Some(relative) = lower[pos..].find(scheme) {
            let start = pos + relative + scheme.len();
            let rest = &out[start..];
            let userinfo_end = rest.find(|c: char| c == '@' || c == '/' || c.is_whitespace());
            next.push_str(&out[pos..start]);
            pos = start;
            if let Some(end) = userinfo_end
                && end > 0
                && rest[end..].starts_with('@')
                && (!colon_required || rest[..end].contains(':'))
            {
                next.push_str(MASK);
                pos = start + end;
            }
        }
        next.push_str(&out[pos..]);
        out = next;
    }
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
    use super::redact;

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
    fn url_scheme_is_case_insensitive_and_ssh_password_is_masked() {
        assert_eq!(redact("HTTPS://user:pw@Host/x"), "HTTPS://***@Host/x");
        assert_eq!(redact("ssh://user:pw@host/x"), "ssh://***@host/x");
        assert_eq!(redact("SSH://git@host/x"), "SSH://git@host/x");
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
