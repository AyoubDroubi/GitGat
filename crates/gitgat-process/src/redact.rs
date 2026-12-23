//! Secret redaction for process output. Ported from v1 `sanitize` and extended
//! with authorization headers and bearer tokens.

const MASK: &str = "***";
const TOKEN_PREFIXES: [&str; 6] = ["ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_"];

/// Masks credentials that git, git-lfs or credential helpers may echo:
/// GitHub tokens, `user:secret@` URL credentials, `Authorization:` header
/// values and `Bearer` tokens.
pub fn redact(text: &str) -> String {
    let out = redact_prefixed_tokens(text);
    let out = redact_url_credentials(&out);
    let out = redact_authorization_headers(&out);
    redact_bearer_tokens(&out)
}

fn is_token_end(c: char) -> bool {
    c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ')' | ']')
}

fn redact_prefixed_tokens(text: &str) -> String {
    let mut out = text.to_owned();
    for prefix in TOKEN_PREFIXES {
        let mut cursor = 0;
        while let Some(relative) = out[cursor..].find(prefix) {
            let start = cursor + relative;
            let end = out[start..]
                .find(is_token_end)
                .map_or(out.len(), |offset| start + offset);
            out.replace_range(start..end, MASK);
            cursor = start + MASK.len();
        }
    }
    out
}

fn redact_url_credentials(text: &str) -> String {
    let mut out = text.to_owned();
    for scheme in ["https://", "http://"] {
        let mut cursor = 0;
        while let Some(relative) = out[cursor..].find(scheme) {
            let start = cursor + relative + scheme.len();
            let rest = &out[start..];
            let Some(at) = rest.find('@') else {
                break;
            };
            let credential = &rest[..at];
            let is_credential = credential.contains(':')
                && !credential.contains('/')
                && !credential.contains(char::is_whitespace);
            if is_credential {
                out.replace_range(start..start + at, MASK);
                cursor = start + MASK.len() + 1;
            } else {
                cursor = start;
            }
        }
    }
    out
}

fn redact_authorization_headers(text: &str) -> String {
    const HEADER: &str = "authorization:";
    let mut out = text.to_owned();
    let mut cursor = 0;
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(relative) = lower[cursor..].find(HEADER) else {
            break;
        };
        let after_colon = cursor + relative + HEADER.len();
        let value_start = after_colon
            + out[after_colon..]
                .find(|c: char| c != ' ' && c != '\t')
                .unwrap_or(out.len() - after_colon);
        let line_end = out[value_start..]
            .find(['\r', '\n'])
            .map_or(out.len(), |offset| value_start + offset);
        let value = &out[value_start..line_end];
        // Keep a leading auth scheme word ("Bearer", "Basic", ...) for context.
        let secret_start = match value.split_once(' ') {
            Some((scheme, _)) if scheme.chars().all(|c| c.is_ascii_alphabetic()) => {
                value_start + scheme.len() + 1
            }
            _ => value_start,
        };
        if secret_start < line_end {
            out.replace_range(secret_start..line_end, MASK);
        }
        cursor = secret_start + MASK.len();
        if cursor >= out.len() {
            break;
        }
    }
    out
}

fn redact_bearer_tokens(text: &str) -> String {
    const MARKER: &str = "bearer ";
    let mut out = text.to_owned();
    let mut cursor = 0;
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(relative) = lower[cursor..].find(MARKER) else {
            break;
        };
        let start = cursor + relative + MARKER.len();
        let end = out[start..]
            .find(is_token_end)
            .map_or(out.len(), |offset| start + offset);
        if start < end && &out[start..end] != MASK {
            out.replace_range(start..end, MASK);
        }
        cursor = start + MASK.len().min(out.len() - start);
        if cursor >= out.len() {
            break;
        }
    }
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
    fn handles_multibyte_text() {
        let clean = redact("خطأ ghp_abc123 مستوى");
        assert_eq!(clean, "خطأ *** مستوى");
    }
}
