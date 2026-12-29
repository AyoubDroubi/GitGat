//! Pictures in the diff.

use barrage_core::RepoPath;
use barrage_git::{OperationSlot::Network, Picture, PictureAt};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde::Serialize;

use crate::{error::ApiError, state::AppState};

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum PictureView {
    /// This version has no such file.
    None,
    /// `data` is a `data:` address.
    Here {
        data: String,
        size: u64,
    },
    NotHere {
        size: u64,
    },
    TooLarge {
        size: u64,
    },
    Other {
        size: u64,
    },
}

impl From<Picture> for PictureView {
    fn from(picture: Picture) -> Self {
        match picture {
            Picture::None => Self::None,
            Picture::Here { kind, bytes } => Self::Here {
                size: bytes.len() as u64,
                data: format!("data:{kind};base64,{}", BASE64_STANDARD.encode(bytes)),
            },
            Picture::NotHere(size) => Self::NotHere { size },
            Picture::TooLarge(size) => Self::TooLarge { size },
            Picture::Other(size) => Self::Other { size },
        }
    }
}

fn parse(path: &str) -> Result<RepoPath, ApiError> {
    RepoPath::parse(path).map_err(|e| ApiError::new("invalid_input", e.to_string()))
}

pub async fn read(
    state: &AppState,
    repo: u64,
    path: &str,
    at: &str,
) -> Result<PictureView, ApiError> {
    let (path, at) = (parse(path)?, PictureAt::parse(at)?);
    let repo = state.repo(repo).await?;
    Ok(repo.git.picture(&path, &at, &repo.cancel).await?.into())
}

/// Downloads a version that is not here.
pub async fn fetch(state: &AppState, repo: u64, path: &str, at: &str) -> Result<(), ApiError> {
    let (path, at) = (parse(path)?, PictureAt::parse(at)?);
    let (repo, _busy) = state.operate(repo, Network, "network").await?;
    Ok(repo.git.fetch_picture(&path, &at, &repo.cancel).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_goes_to_the_window_as_an_address() {
        let view = PictureView::from(Picture::Here {
            kind: "image/png",
            bytes: b"abc".to_vec(),
        });
        let text = serde_json::to_value(view).unwrap();
        let wanted =
            serde_json::json!({ "state": "here", "data": "data:image/png;base64,YWJj", "size": 3 });
        assert_eq!(text, wanted);
        let text = serde_json::to_value(PictureView::NotHere { size: 5 }).unwrap();
        assert_eq!(text, serde_json::json!({ "state": "notHere", "size": 5 }));
    }
}
