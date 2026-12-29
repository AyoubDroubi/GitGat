//! Taking a commit back: the last one as if it had not been made, while nobody
//! else has it, and any other one with a new commit that undoes it.

use std::collections::BTreeSet;

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{
    ChangedOnBoth, CommitSummary, GitCli, GitError, GitErrorKind, history, update::name_files,
};

/// The commit that [`GitCli::undo_commit`] took back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    /// Its whole message, for the next try.
    pub message: String,
}

/// What [`GitCli::revert`] will do. Nothing has changed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevertPlan {
    pub commit: CommitSummary,
    /// The commit of the branch this is about.
    pub head: String,
    /// The files that change in the folder.
    pub files: Vec<String>,
    /// Changed again after the commit: Gate does not revert then.
    pub since: Vec<ChangedOnBoth>,
    /// Files with open changes that would have to change as well.
    pub in_the_way: Vec<String>,
}

fn refused(why: impl Into<String>) -> GitError {
    GitError::InvalidInput(why.into())
}

impl GitCli {
    async fn summary_of(&self, id: &str) -> Result<CommitSummary, GitError> {
        let (root, id) = (self.root().to_path_buf(), id.to_owned());
        tokio::task::spawn_blocking(move || history::commit_summary(&root, &id))
            .await
            .map_err(|e| GitError::Parse(format!("reading the commit failed: {e}")))?
    }

    fn refuse_while_open(&self) -> Result<(), GitError> {
        match self.running() {
            None => Ok(()),
            Some(_) => Err(refused("finish or abort what is open here first")),
        }
    }

    /// Whether the last commit, `id`, can be taken back: no server has it, and
    /// it has one parent.
    pub async fn can_undo_commit(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<(), GitError> {
        self.refuse_while_open()?;
        if self.commit_of("HEAD", cancel).await?.as_deref() != Some(id) {
            return Err(refused("this is not the last commit any more"));
        }
        if self.summary_of(id).await?.parents.len() != 1 {
            return Err(refused(
                "the first commit and a merge can't be taken back this way",
            ));
        }
        let only_here = self
            .run_ok(
                self.command()
                    .args(["rev-list", "--max-count=1", id, "--not", "--remotes"]),
                "git rev-list",
                cancel,
            )
            .await?;
        if only_here.stdout.is_empty() {
            return Err(refused("this commit is on the server: revert it instead"));
        }
        Ok(())
    }

    /// Takes the last commit back. Its changes are staged again, and no file in
    /// the folder is touched.
    pub async fn undo_commit(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<Undone, GitError> {
        self.can_undo_commit(id, cancel).await?;
        let commit = self.summary_of(id).await?;
        let (root, of) = (self.root().to_path_buf(), id.to_owned());
        let body = tokio::task::spawn_blocking(move || history::commit_body(&root, &of))
            .await
            .map_err(|e| GitError::Parse(format!("reading the commit failed: {e}")))??;
        // What `git reset --soft` does, but only if the branch is still at `id`.
        let spec = self
            .writing_command()
            .args(["update-ref", "-m", "barrage: undo the last commit"])
            .args(["HEAD", &commit.parents[0], id]);
        let kept = self
            .remember(crate::get_back::Gone::Commit, id, cancel)
            .await?;
        let undone = self
            .interruptible("undo", self.run_ok(spec, "git update-ref", cancel))
            .await;
        if let Err(e) = undone {
            self.forget_if_still_there(&kept, "HEAD", id).await;
            return Err(e);
        }
        let message = format!("{}\n\n{body}", commit.summary);
        Ok(Undone {
            message: message.trim_end().to_owned(),
        })
    }

    /// What [`Self::revert`] will do with commit `id`.
    pub async fn revert_plan(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<RevertPlan, GitError> {
        Ok(self.plan_revert(id, cancel).await?.0)
    }

    /// The plan, and the files after it unless one was changed since.
    async fn plan_revert(
        &self,
        id: &str,
        cancel: &CancellationToken,
    ) -> Result<(RevertPlan, Option<String>), GitError> {
        self.refuse_while_open()?;
        let head = self
            .commit_of("HEAD", cancel)
            .await?
            .ok_or_else(|| refused("there is no commit yet"))?;
        let commit = self.summary_of(id).await?;
        let [parent] = commit.parents.as_slice() else {
            return Err(refused(
                "the first commit and a merge can't be reverted here",
            ));
        };
        // A merge of what was before the commit, seen from the commit itself.
        let spec = self
            .command()
            .args(["merge-tree", "--write-tree", "-z", "--name-only"])
            .args(["--no-messages", "-Xno-renames"])
            .arg(format!("--merge-base={}", commit.id))
            .args([&head, parent])
            .timeout(self.read_limit);
        let out = run(spec, cancel).await?;
        let mut lines = Vec::new();
        if out.code == 1 {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            lines = text.split('\0').skip(1).map(str::to_owned).collect();
        }
        let since: BTreeSet<String> = lines.into_iter().filter(|p| !p.is_empty()).collect();
        let mut tree = None;
        let mut files = BTreeSet::new();
        if since.is_empty() {
            let out = out.ensure_success("git merge-tree")?;
            let id = String::from_utf8_lossy(&out.stdout);
            let id = id.trim_end_matches(['\0', '\n']).to_owned();
            files = self.changed_between(&head, &id, cancel).await?;
            tree = Some(id);
        }
        let range = format!("{}..{head}", commit.id);
        let since = self.with_authors(&range, since, cancel).await?;
        let coming: BTreeSet<String> = files.iter().map(|f| f.to_lowercase()).collect();
        let in_the_way = self
            .status(cancel)
            .await?
            .iter()
            .map(|c| c.path.as_str().to_owned())
            .filter(|path| coming.contains(&path.to_lowercase()))
            .collect();
        let plan = RevertPlan {
            commit,
            head,
            files: files.into_iter().collect(),
            since,
            in_the_way,
        };
        Ok((plan, tree))
    }

    /// Makes a new commit that undoes commit `id`, and returns its id. `head`
    /// is that of the plan somebody agreed to. The old commit stays; nothing is
    /// pushed. A revert that cannot be done leaves everything as it was.
    pub async fn revert(
        &self,
        id: &str,
        head: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.interruptible("revert", self.revert_impl(id, head, cancel))
            .await
    }

    async fn revert_impl(
        &self,
        id: &str,
        head: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.start_file_watcher(cancel).await?;
        let before = self.ready_for_update(cancel).await?;
        let named = run(
            self.command()
                .args(["symbolic-ref", "--short", "-q", "HEAD"]),
            cancel,
        )
        .await?;
        let branch = String::from_utf8_lossy(&named.stdout).trim().to_owned();
        if named.code != 0 || branch.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::DetachedHead,
                "HEAD is detached: no branch is checked out",
            ));
        }
        let (plan, tree) = self.plan_revert(id, cancel).await?;
        if plan.head != head {
            return Err(refused(
                "there are newer commits than the ones shown; look at them first",
            ));
        }
        let Some(tree) = tree else {
            let paths: Vec<&str> = plan.since.iter().map(|f| f.path.as_str()).collect();
            return Err(GitError::specific(
                GitErrorKind::Conflicts,
                format!("changed again after this commit: {}", name_files(&paths)),
            ));
        };
        if plan.files.is_empty() {
            return Err(refused("nothing of this commit is left to undo"));
        }
        if !plan.in_the_way.is_empty() {
            let paths: Vec<&str> = plan.in_the_way.iter().map(String::as_str).collect();
            return Err(GitError::specific(
                GitErrorKind::WouldOverwrite,
                format!(
                    "the revert would overwrite changes that are not committed: {}",
                    name_files(&paths)
                ),
            ));
        }
        let message = format!(
            "Revert \"{}\"\n\nThis reverts commit {}.\n",
            plan.commit.summary, plan.commit.id
        );
        let commit = self.make_commit(&tree, &[head], message, cancel).await?;
        self.fast_forward("revert", &branch, &commit, &before, cancel)
            .await?;
        Ok(commit)
    }
}
