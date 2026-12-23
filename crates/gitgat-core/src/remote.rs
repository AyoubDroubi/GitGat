//! Remote URL classification (Azure DevOps, GitHub, other).
//!
//! Pure string parsing, no I/O. Azure DevOps repositories need HTTPS for Git
//! LFS, so callers also ask `lfs_capable_transport`.

use percent_encoding::percent_decode_str;

/// Identity of an Azure DevOps repository.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AzureRepoId {
    pub organization: String,
    pub project: String,
    pub repository: String,
}

/// What kind of host a remote URL points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Remote {
    AzureDevOps(AzureRepoId),
    GitHub { owner: String, repo: String },
    Other,
}

/// Classify a remote URL. Anything unrecognised or malformed is `Other`.
pub fn parse_remote(url: &str) -> Remote {
    let url = url.trim();
    let url = url.split(['?', '#']).next().unwrap_or(url);
    let url = url.trim_end_matches('/');
    let url = url.strip_suffix(".git").unwrap_or(url);
    let url = url.trim_end_matches('/');

    if let Some(azure) = parse_azure(url) {
        return Remote::AzureDevOps(azure);
    }
    if let Some((owner, repo)) = parse_github(url) {
        return Remote::GitHub { owner, repo };
    }
    Remote::Other
}

impl Remote {
    /// Whether Git LFS can authenticate over this remote's transport.
    /// Azure DevOps LFS requires HTTPS, so any Azure SSH URL returns `false`,
    /// even one whose path segments fail to parse.
    pub fn lfs_capable_transport(&self, url: &str) -> bool {
        if let Some((host, _)) = ssh_parts(url.trim())
            && is_azure_ssh_host(&host)
        {
            return false;
        }
        match self {
            Remote::AzureDevOps(_) => {
                let lower = url.trim().to_ascii_lowercase();
                lower.starts_with("https://") || lower.starts_with("http://")
            }
            Remote::GitHub { .. } | Remote::Other => true,
        }
    }
}

/// Strictly percent-decode one path segment. `None` for invalid UTF-8 or a
/// segment that would be empty, `.`/`..`, or contain `/`, `\`, NUL or control
/// characters once decoded.
fn decode(segment: &str) -> Option<String> {
    let decoded = percent_decode_str(segment).decode_utf8().ok()?.into_owned();
    if decoded.is_empty()
        || decoded == "."
        || decoded == ".."
        || decoded
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
    {
        return None;
    }
    Some(decoded)
}

fn is_azure_ssh_host(host: &str) -> bool {
    host == "ssh.dev.azure.com" || host == "vs-ssh.visualstudio.com"
}

/// Split an SSH-style URL into `(lower-cased host without port, path)`:
/// `ssh://[user@]host[:port]/path` or scp-style `[user@]host:path`.
fn ssh_parts(url: &str) -> Option<(String, &str)> {
    let (authority, path) = if url
        .get(..6)
        .is_some_and(|p| p.eq_ignore_ascii_case("ssh://"))
    {
        url[6..].split_once('/')?
    } else if url.contains("://") {
        return None;
    } else {
        url.split_once(':')?
    };
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    let host = if url.contains("://") {
        host_port.split(':').next().unwrap_or(host_port)
    } else {
        host_port
    };
    Some((host.to_ascii_lowercase(), path))
}

/// Split `scheme://[user@]host/path` into `(host, path)`; scheme must be http(s).
fn split_http(url: &str) -> Option<(&str, &str)> {
    let lower = url.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &url["https://".len()..]
    } else if lower.starts_with("http://") {
        &url["http://".len()..]
    } else {
        return None;
    };
    let (authority, path) = rest.split_once('/')?;
    let host = authority.rsplit('@').next().unwrap_or(authority);
    Some((host, path))
}

fn parse_azure(url: &str) -> Option<AzureRepoId> {
    if let Some((host, path)) = ssh_parts(url) {
        if !is_azure_ssh_host(&host) {
            return None;
        }
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let ["v3", organization, project, repository] = parts.as_slice() else {
            return None;
        };
        return Some(AzureRepoId {
            organization: decode(organization)?,
            project: decode(project)?,
            repository: decode(repository)?,
        });
    }

    let (host, path) = split_http(url)?;
    let host = host.to_ascii_lowercase();
    let parts: Vec<&str> = path.split('/').collect();

    if host == "dev.azure.com" {
        let [organization, project, "_git", repository] = parts.as_slice() else {
            return None;
        };
        return Some(AzureRepoId {
            organization: decode(organization)?,
            project: decode(project)?,
            repository: decode(repository)?,
        });
    }

    if let Some(organization) = host.strip_suffix(".visualstudio.com") {
        if organization.is_empty() {
            return None;
        }
        let parts: &[&str] = match parts.as_slice() {
            [first, rest @ ..] if first.eq_ignore_ascii_case("DefaultCollection") => rest,
            all => all,
        };
        let [project, "_git", repository] = parts else {
            return None;
        };
        return Some(AzureRepoId {
            organization: organization.to_owned(),
            project: decode(project)?,
            repository: decode(repository)?,
        });
    }

    None
}

fn parse_github(url: &str) -> Option<(String, String)> {
    let rest = if let Some(rest) = url.strip_prefix("git@github.com:") {
        rest
    } else if let Some(rest) = url.strip_prefix("ssh://git@github.com/") {
        rest
    } else {
        let (host, path) = split_http(url)?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    };
    let parts: Vec<&str> = rest.split('/').collect();
    let [owner, repo] = parts.as_slice() else {
        return None;
    };
    if parts.iter().any(|s| s.is_empty()) {
        return None;
    }
    Some(((*owner).to_owned(), (*repo).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn azure(org: &str, project: &str, repo: &str) -> Remote {
        Remote::AzureDevOps(AzureRepoId {
            organization: org.into(),
            project: project.into(),
            repository: repo.into(),
        })
    }

    fn github(owner: &str, repo: &str) -> Remote {
        Remote::GitHub {
            owner: owner.into(),
            repo: repo.into(),
        }
    }

    #[test]
    fn azure_https_plain() {
        assert_eq!(
            parse_remote("https://dev.azure.com/InfiniteTek/MEP/_git/Collection"),
            azure("InfiniteTek", "MEP", "Collection")
        );
    }

    #[test]
    fn azure_https_percent_decodes_project_and_repo() {
        assert_eq!(
            parse_remote("https://dev.azure.com/shafaq/Game%20Project/_git/Hero%20Repo"),
            azure("shafaq", "Game Project", "Hero Repo")
        );
    }

    #[test]
    fn azure_https_strips_user() {
        assert_eq!(
            parse_remote("https://user@dev.azure.com/shafaq/Proj/_git/Repo"),
            azure("shafaq", "Proj", "Repo")
        );
    }

    #[test]
    fn azure_trailing_slash_and_git_suffix_are_stripped() {
        assert_eq!(
            parse_remote("https://dev.azure.com/shafaq/Proj/_git/Repo/"),
            azure("shafaq", "Proj", "Repo")
        );
        assert_eq!(
            parse_remote("https://dev.azure.com/shafaq/Proj/_git/Repo.git"),
            azure("shafaq", "Proj", "Repo")
        );
    }

    #[test]
    fn azure_visualstudio_com_with_and_without_default_collection() {
        let expected = azure("shafaq", "Proj", "Repo");
        assert_eq!(
            parse_remote("https://shafaq.visualstudio.com/Proj/_git/Repo"),
            expected
        );
        assert_eq!(
            parse_remote("https://shafaq.visualstudio.com/DefaultCollection/Proj/_git/Repo"),
            expected
        );
    }

    #[test]
    fn azure_ssh() {
        let url = "git@ssh.dev.azure.com:v3/shafaq/Proj/Repo";
        let remote = parse_remote(url);
        assert_eq!(remote, azure("shafaq", "Proj", "Repo"));
        assert!(!remote.lfs_capable_transport(url));
    }

    #[test]
    fn azure_https_is_lfs_capable() {
        let url = "https://dev.azure.com/shafaq/Proj/_git/Repo";
        assert!(parse_remote(url).lfs_capable_transport(url));
    }

    #[test]
    fn github_formats() {
        for url in [
            "https://github.com/owner/repo.git",
            "https://github.com/owner/repo",
            "git@github.com:owner/repo.git",
            "ssh://git@github.com/owner/repo",
        ] {
            let remote = parse_remote(url);
            assert_eq!(remote, github("owner", "repo"), "{url}");
            assert!(remote.lfs_capable_transport(url), "{url}");
        }
    }

    #[test]
    fn other_and_malformed_remotes() {
        for url in [
            "https://gitlab.com/a/b",
            "https://github.com/only-owner",
            "https://dev.azure.com/org/project/nope/repo",
            "https://dev.azure.com/org/project/_git/",
            "",
            "/local/path",
        ] {
            let remote = parse_remote(url);
            assert_eq!(remote, Remote::Other, "{url}");
            assert!(remote.lfs_capable_transport(url), "{url}");
        }
    }

    #[test]
    fn azure_ssh_variants() {
        let expected = azure("o", "p", "r");
        for url in [
            "ssh://git@ssh.dev.azure.com/v3/o/p/r",
            "ssh://git@ssh.dev.azure.com:22/v3/o/p/r",
            "ssh://git@SSH.Dev.Azure.com/v3/o/p/r",
            "git@SSH.DEV.AZURE.COM:v3/o/p/r",
            "o@vs-ssh.visualstudio.com:v3/o/p/r",
            "ssh://o@vs-ssh.visualstudio.com/v3/o/p/r",
        ] {
            let remote = parse_remote(url);
            assert_eq!(remote, expected, "{url}");
            assert!(!remote.lfs_capable_transport(url), "{url}");
        }
    }

    #[test]
    fn malformed_azure_ssh_is_still_not_lfs_capable() {
        for url in [
            "git@ssh.dev.azure.com:v3/o/p",
            "ssh://git@ssh.dev.azure.com/oops",
            "o@vs-ssh.visualstudio.com:v3/o",
        ] {
            let remote = parse_remote(url);
            assert_eq!(remote, Remote::Other, "{url}");
            assert!(!remote.lfs_capable_transport(url), "{url}");
        }
    }

    #[test]
    fn invalid_or_dangerous_percent_decoding_is_other() {
        for url in [
            "https://dev.azure.com/o/p/_git/Repo%FF",
            "https://dev.azure.com/o/p/_git/Repo%FE",
            "https://dev.azure.com/o/p/_git/a%2Fb",
            "https://dev.azure.com/o/p/_git/a%5Cb",
            "https://dev.azure.com/o/p/_git/%2e%2e",
            "https://dev.azure.com/o/p/_git/%2e",
            "https://dev.azure.com/o/p/_git/a%00b",
            "https://dev.azure.com/o/p/_git/a%0Ab",
            "https://dev.azure.com/o/%2e%2e/_git/r",
        ] {
            assert_eq!(parse_remote(url), Remote::Other, "{url}");
        }
    }

    #[test]
    fn query_and_fragment_are_stripped() {
        assert_eq!(
            parse_remote("https://dev.azure.com/o/p/_git/r?version=GBmain"),
            azure("o", "p", "r")
        );
        assert_eq!(
            parse_remote("https://github.com/o/r.git#readme"),
            github("o", "r")
        );
    }

    #[test]
    fn host_case_and_unsupported_hosts() {
        assert_eq!(
            parse_remote("https://Dev.Azure.com/o/p/_git/r"),
            azure("o", "p", "r")
        );
        assert_eq!(
            parse_remote("https://tfs.corp/tfs/DefaultCollection/P/_git/R"),
            Remote::Other
        );
        assert_eq!(
            parse_remote("https://github.mycorp.com/owner/repo.git"),
            Remote::Other
        );
    }

    #[test]
    fn non_ascii_local_paths_do_not_panic() {
        for url in ["/tmp/é", "demo/ü", "ü", "D:/مشاريع/game", ""] {
            let remote = parse_remote(url);
            assert_eq!(remote, Remote::Other, "{url}");
            assert!(remote.lfs_capable_transport(url), "{url}");
        }
    }
}
