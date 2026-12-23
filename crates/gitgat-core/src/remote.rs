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
    /// Azure DevOps LFS requires HTTPS, so Azure SSH URLs return `false`.
    pub fn lfs_capable_transport(&self, url: &str) -> bool {
        match self {
            Remote::AzureDevOps(_) => {
                let lower = url.trim().to_ascii_lowercase();
                lower.starts_with("https://") || lower.starts_with("http://")
            }
            Remote::GitHub { .. } | Remote::Other => true,
        }
    }
}

fn decode(segment: &str) -> String {
    percent_decode_str(segment).decode_utf8_lossy().into_owned()
}

fn non_empty(segments: &[&str]) -> bool {
    segments.iter().all(|s| !s.is_empty())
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
    if let Some(rest) = url.strip_prefix("git@ssh.dev.azure.com:v3/") {
        let parts: Vec<&str> = rest.split('/').collect();
        let [organization, project, repository] = parts.as_slice() else {
            return None;
        };
        if !non_empty(&parts) {
            return None;
        }
        return Some(AzureRepoId {
            organization: decode(organization),
            project: decode(project),
            repository: decode(repository),
        });
    }

    let (host, path) = split_http(url)?;
    let host = host.to_ascii_lowercase();
    let parts: Vec<&str> = path.split('/').collect();

    if host == "dev.azure.com" {
        let [organization, project, "_git", repository] = parts.as_slice() else {
            return None;
        };
        if !non_empty(&parts) {
            return None;
        }
        return Some(AzureRepoId {
            organization: decode(organization),
            project: decode(project),
            repository: decode(repository),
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
        if !non_empty(parts) {
            return None;
        }
        return Some(AzureRepoId {
            organization: organization.to_owned(),
            project: decode(project),
            repository: decode(repository),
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
    if !non_empty(&parts) {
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
            "git@ssh.dev.azure.com:v3/org/project",
            "",
            "/local/path",
        ] {
            let remote = parse_remote(url);
            assert_eq!(remote, Remote::Other, "{url}");
            assert!(remote.lfs_capable_transport(url), "{url}");
        }
    }
}
