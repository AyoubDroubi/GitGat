//! Joins the current branch with its upstream when both have new commits.
//!
//! git's own merge writes conflicts into the files and stops in the middle.
//! Here the merged commit is made first, without touching a file, and only
//! when no file was changed on both sides. The branch then moves to it like in
//! a pull, so a combine that cannot be done leaves everything as it was.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use barrage_process::run;
use tokio_util::sync::CancellationToken;

use crate::{
    CommitSummary, GitCli, GitError, GitErrorKind, history, merging::Side, tree::names_in,
    update::name_files,
};

/// An index beside the real one, for a tree with chosen versions.
const OWN_INDEX: &str = "barrage-combine-index";

/// Most commits of the server a preview lists; it counts them all.
const LISTED_COMMITS: usize = 50;
/// Most files changed on both sides whose last author is looked up.
const LISTED_BOTH: usize = 10;

/// What a combine will do. Nothing has changed yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combine {
    pub branch: String,
    /// `origin/main`
    pub upstream: String,
    /// The commit of the branch this is about.
    pub ours: String,
    /// The commit of the upstream this is about.
    pub theirs: String,
    pub ours_count: usize,
    pub theirs_count: usize,
    /// The newest commits that come from the upstream.
    pub commits: Vec<CommitSummary>,
    /// The files that change in the folder.
    pub files: Vec<String>,
    /// Changed on both sides: each needs a chosen version, if there can be one.
    pub both: Vec<ChangedOnBoth>,
    /// [`GitCli::combine_choosing`] can do it with a choice for all of `both`.
    pub choosable: bool,
    /// Files with open changes that would have to change as well.
    pub in_the_way: Vec<ChangedOnBoth>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedOnBoth {
    pub path: String,
    /// Not the same file for git, only for Windows: how it is written here.
    pub yours: Option<String>,
    /// Who changed it last on the upstream; empty when that is not known.
    pub author_name: String,
    /// Unix seconds; 0 when that is not known.
    pub time: i64,
}

/// A preview, and the merged files if they can be merged.
struct Plan {
    combine: Combine,
    tree: Option<String>,
}

/// The folders that `path` is in.
fn folders(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(end, _)| &path[..end])
}

impl GitCli {
    /// What [`Self::combine`] will do. Asks nothing of the server: it is about
    /// what the last fetch or pull brought. With new commits only on the server
    /// it tells what stands in the way of a pull; there is nothing to combine.
    pub async fn combine_preview(&self, cancel: &CancellationToken) -> Result<Combine, GitError> {
        let plan = self.plan_combine(None, &BTreeMap::new(), cancel).await?;
        Ok(plan.combine)
    }

    /// What [`Self::update_from`] will do.
    pub async fn update_preview(
        &self,
        from: &str,
        cancel: &CancellationToken,
    ) -> Result<Combine, GitError> {
        let plan = self
            .plan_combine(Some(from), &BTreeMap::new(), cancel)
            .await?;
        Ok(plan.combine)
    }

    /// The same with a chosen version for each file that was changed on both
    /// sides: which files would change then. `from` is `None` for the upstream.
    pub async fn preview_choosing(
        &self,
        from: Option<&str>,
        choices: &BTreeMap<String, Side>,
        cancel: &CancellationToken,
    ) -> Result<Combine, GitError> {
        Ok(self.plan_combine(from, choices, cancel).await?.combine)
    }

    /// Brings the new commits of another branch, `main` or `origin/main`, into
    /// the one that is checked out: like a combine, or without a new commit when
    /// the branch has none of its own.
    pub async fn update_from(
        &self,
        from: &str,
        ours: &str,
        theirs: &str,
        choices: &BTreeMap<String, Side>,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let work = self.combine_impl(Some(from), ours, theirs, choices, cancel);
        self.interruptible("combine", work).await
    }

    /// Makes one commit that joins the branch and its upstream, and returns its
    /// id. `ours` and `theirs` are those of the preview somebody agreed to; if
    /// a side has moved since, nothing is done.
    pub async fn combine(
        &self,
        ours: &str,
        theirs: &str,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.combine_choosing(ours, theirs, &BTreeMap::new(), cancel)
            .await
    }

    /// [`Self::combine`] with the version that stays for each file that was
    /// changed on both sides. The other one stays in the history.
    pub async fn combine_choosing(
        &self,
        ours: &str,
        theirs: &str,
        choices: &BTreeMap<String, Side>,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let work = self.combine_impl(None, ours, theirs, choices, cancel);
        self.interruptible("combine", work).await
    }

    async fn combine_impl(
        &self,
        from: Option<&str>,
        ours: &str,
        theirs: &str,
        choices: &BTreeMap<String, Side>,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        self.start_file_watcher(cancel).await?;
        let before = self.ready_for_update(cancel).await?;
        let Plan { combine, tree } = self.plan_combine(from, choices, cancel).await?;
        if combine.ours_count == 0 && from.is_none() {
            return Err(GitError::InvalidInput(format!(
                "only `{}` has new commits: a pull brings them",
                combine.upstream
            )));
        }
        if combine.ours != ours || combine.theirs != theirs {
            return Err(GitError::InvalidInput(
                "there are newer commits than the ones shown; look at them first".to_owned(),
            ));
        }
        let Some(tree) = tree else {
            let paths: Vec<&str> = combine.both.iter().map(|f| f.path.as_str()).collect();
            return Err(GitError::specific(
                GitErrorKind::Conflicts,
                format!("changed here and on the server: {}", name_files(&paths)),
            ));
        };
        if !combine.in_the_way.is_empty() {
            return Err(GitError::specific(
                GitErrorKind::WouldOverwrite,
                format!(
                    "the combine would overwrite changes that are not committed: {}",
                    name_files(
                        &combine
                            .in_the_way
                            .iter()
                            .map(|f| f.path.as_str())
                            .collect::<Vec<_>>()
                    )
                ),
            ));
        }
        let commit = if combine.ours_count == 0 {
            combine.theirs.clone()
        } else {
            self.merge_commit(&combine, &tree, from, cancel).await?
        };
        self.fast_forward("combine", &combine.branch, &commit, &before, cancel)
            .await?;
        Ok(commit)
    }

    /// Writes the commit; no branch has it yet.
    async fn merge_commit(
        &self,
        combine: &Combine,
        tree: &str,
        from: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        let is_local = match from {
            Some(name) => self.ref_names(cancel).await?.local(name)?,
            None => false,
        };
        let kind = if is_local {
            "branch"
        } else {
            "remote-tracking branch"
        };
        let message = format!(
            "Merge {kind} '{}' into {}\n",
            combine.upstream, combine.branch
        );
        let parents = [combine.ours.as_str(), &combine.theirs];
        self.make_commit(tree, &parents, message, cancel).await
    }

    /// Writes a commit; no branch has it yet.
    pub(crate) async fn make_commit(
        &self,
        tree: &str,
        parents: &[&str],
        message: String,
        cancel: &CancellationToken,
    ) -> Result<String, GitError> {
        // Unlike `git commit`, `git commit-tree` does not look at this setting.
        let sign = run(
            self.command()
                .args(["config", "--type=bool", "--get", "commit.gpgsign"]),
            cancel,
        )
        .await?;
        let mut spec = self.writing_command().arg("commit-tree");
        if String::from_utf8_lossy(&sign.stdout).trim() == "true" {
            spec = spec.arg("-S");
        }
        for parent in parents {
            spec = spec.args(["-p", *parent]);
        }
        let spec = spec
            .args(["-F", "-", tree])
            .stdin(message.into_bytes())
            .timeout(self.read_limit);
        // Named after what the person knows: the same reasons make both fail.
        let made = self.run_ok(spec, "git commit", cancel).await?;
        Ok(String::from_utf8_lossy(&made.stdout).trim().to_owned())
    }

    /// With the upstream, or with the branch `from`.
    async fn plan_combine(
        &self,
        from: Option<&str>,
        choices: &BTreeMap<String, Side>,
        cancel: &CancellationToken,
    ) -> Result<Plan, GitError> {
        let head = run(self.command().args(["symbolic-ref", "-q", "HEAD"]), cancel).await?;
        let head = String::from_utf8_lossy(&head.stdout).trim().to_owned();
        let Some(branch) = head.strip_prefix("refs/heads/") else {
            return Err(GitError::specific(
                GitErrorKind::DetachedHead,
                "HEAD is detached: no branch is checked out",
            ));
        };
        let (upstream, theirs) = match from {
            Some(name) => (
                name.to_owned(),
                self.other_branch(name, branch, cancel).await?,
            ),
            None => {
                let upstream = self
                    .run_ok(
                        self.command()
                            .args(["for-each-ref", "--format=%(upstream:short)"])
                            .arg(&head),
                        "git for-each-ref",
                        cancel,
                    )
                    .await?;
                let upstream = String::from_utf8_lossy(&upstream.stdout).trim().to_owned();
                (upstream, self.commit_of("@{upstream}", cancel).await?)
            }
        };
        let sides = (self.commit_of("HEAD", cancel).await?, theirs);
        let (Some(ours), Some(theirs)) = sides else {
            return Err(GitError::specific(
                GitErrorKind::NoUpstream,
                format!("`{branch}` has no upstream to combine with"),
            ));
        };
        let counts = self
            .run_ok(
                self.command()
                    .args(["rev-list", "--left-right", "--count"])
                    .arg(format!("{ours}...{theirs}")),
                "git rev-list",
                cancel,
            )
            .await?;
        let counts = String::from_utf8_lossy(&counts.stdout).into_owned();
        let mut counts = counts.split_whitespace().map(str::parse::<usize>);
        let (Some(Ok(ours_count)), Some(Ok(theirs_count))) = (counts.next(), counts.next()) else {
            return Err(GitError::Parse("cannot count the new commits".to_owned()));
        };
        if theirs_count == 0 {
            return Err(GitError::InvalidInput(format!(
                "`{upstream}` has no new commits: nothing to combine"
            )));
        }
        let base = run(self.command().args(["merge-base", &ours, &theirs]), cancel).await?;
        let base = String::from_utf8_lossy(&base.stdout).trim().to_owned();
        if base.is_empty() {
            return Err(GitError::InvalidInput(format!(
                "`{branch}` and `{upstream}` have no commit in common"
            )));
        }

        // Without renames: a file that was moved here and edited there counts
        // as changed on both sides.
        let mine = self.changed_between(&base, &ours, cancel).await?;
        let server = self.changed_between(&base, &theirs, cancel).await?;
        let differ = self.changed_between(&ours, &theirs, cancel).await?;
        let mut both: BTreeSet<String> = mine
            .intersection(&server)
            .filter(|path| differ.contains(*path))
            .cloned()
            .collect();
        let mut choosable = !both.is_empty();
        let mut tree = None;
        if choosable && both.iter().all(|path| choices.contains_key(path)) {
            let coming = differ
                .intersection(&server)
                .filter(|path| choices.get(*path) != Some(&Side::Mine))
                .cloned()
                .collect();
            match self.chosen_tree(&ours, &theirs, &coming, cancel).await? {
                Ok(id) => {
                    tree = Some(id);
                    both.clear();
                }
                Err(paths) => {
                    choosable = false;
                    both = paths;
                }
            }
        } else if both.is_empty() {
            // Finds what is left: a file where the other side has a folder.
            match self.merged_tree(&ours, &theirs, cancel).await? {
                Ok(id) => tree = Some(id),
                Err(paths) => both = paths,
            }
        }
        let mut files = BTreeSet::new();
        let mut other_spelling = BTreeMap::new();
        if let Some(id) = &tree {
            files = self.changed_between(&ours, id, cancel).await?;
            other_spelling = self.same_on_windows(id, &files, cancel).await?;
        }
        if !other_spelling.is_empty() {
            both = other_spelling.keys().cloned().collect();
            files.clear();
            tree = None;
            choosable = false;
        }
        // Windows takes `A.txt` and `a.txt` for one file.
        let coming: HashSet<String> = files.iter().map(|f| f.to_lowercase()).collect();
        let open: BTreeSet<String> = self
            .status(cancel)
            .await?
            .iter()
            .map(|c| c.path.as_str())
            .filter(|path| coming.contains(&path.to_lowercase()))
            .map(str::to_owned)
            .collect();

        let range = format!("{ours}..{theirs}");
        let root = self.root().to_path_buf();
        let ids = self
            .run_ok(
                self.command()
                    .args(["rev-list", "--topo-order"])
                    .arg(format!("--max-count={LISTED_COMMITS}"))
                    .arg(&range),
                "git rev-list",
                cancel,
            )
            .await?;
        let ids: Vec<String> = String::from_utf8_lossy(&ids.stdout)
            .lines()
            .map(str::to_owned)
            .collect();
        let commits = tokio::task::spawn_blocking(move || history::commit_summaries(&root, &ids))
            .await
            .map_err(|e| GitError::Parse(format!("reading the new commits failed: {e}")))??;
        let mut both = self.with_authors(&range, both, cancel).await?;
        for file in &mut both {
            file.yours = other_spelling.remove(&file.path);
        }
        let in_the_way = self.with_authors(&range, open, cancel).await?;
        Ok(Plan {
            combine: Combine {
                branch: branch.to_owned(),
                upstream,
                ours,
                theirs,
                ours_count,
                theirs_count,
                commits,
                files: files.into_iter().collect(),
                choosable: choosable && !both.is_empty(),
                both,
                in_the_way,
            },
            tree,
        })
    }

    /// The last commit of `name`, which is another branch than `current`.
    async fn other_branch(
        &self,
        name: &str,
        current: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitError> {
        self.validate_branch_name(name, cancel).await?;
        if name != current {
            for place in ["refs/heads", "refs/remotes"] {
                let tip = self.commit_of(&format!("{place}/{name}"), cancel).await?;
                if tip.is_some() {
                    return Ok(tip);
                }
            }
        }
        Err(GitError::InvalidInput(format!(
            "`{name}` is not another branch"
        )))
    }

    /// The files of `ours`, with `coming` as they are in `theirs`. Or the paths
    /// that would be lost by that: a file where the other side has a folder.
    async fn chosen_tree(
        &self,
        ours: &str,
        theirs: &str,
        coming: &BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<Result<String, BTreeSet<String>>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-z", "--full-tree", theirs]),
                "git ls-tree",
                cancel,
            )
            .await?;
        let text = String::from_utf8_lossy(&out.stdout);
        // A file that is missing in the list would be deleted in the merge.
        if out.truncated || !(text.is_empty() || text.ends_with('\0')) {
            return Err(GitError::Parse("truncated ls-tree output".to_owned()));
        }
        // `<mode> <type> <id>\t<path>`
        let there: HashMap<&str, (&str, &str)> = text
            .split_terminator('\0')
            .filter_map(|line| {
                let (entry, path) = line.split_once('\t')?;
                let mut parts = entry.split(' ');
                Some((path, (parts.next()?, parts.nth(1)?)))
            })
            .collect();
        // What goes comes first: a new folder may need the name.
        let (mut lines, mut new) = (String::new(), String::new());
        for path in coming {
            match there.get(path.as_str()) {
                Some((mode, id)) => new.push_str(&format!("{mode} {id}\t{path}\0")),
                None => lines.push_str(&format!("0 {}\t{path}\0", "0".repeat(40))),
            }
        }
        lines.push_str(&new);

        let index = self.git_dir().join(OWN_INDEX);
        let forget = || {
            for left in [index.clone(), index.with_extension("lock")] {
                let _ = std::fs::remove_file(left);
            }
        };
        forget();
        let command = || self.writing_command().env("GIT_INDEX_FILE", &index);
        let made = async {
            self.run_ok(command().args(["read-tree", ours]), "git read-tree", cancel)
                .await?;
            let update = command()
                .args(["update-index", "-z", "--index-info"])
                .stdin(lines.into_bytes());
            self.run_ok(update, "git update-index", cancel).await?;
            self.run_ok(command().arg("write-tree"), "git write-tree", cancel)
                .await
        }
        .await;
        forget();
        let tree = String::from_utf8_lossy(&made?.stdout).trim().to_owned();
        let lost: BTreeSet<String> = self
            .changed_between(ours, &tree, cancel)
            .await?
            .difference(coming)
            .cloned()
            .collect();
        Ok(if lost.is_empty() { Ok(tree) } else { Err(lost) })
    }

    /// Files that come although one of here has that name in another case: git
    /// keeps both, but a folder on Windows holds only one. Each with the name
    /// of here. `files` is what changes from here to `tree`.
    async fn same_on_windows(
        &self,
        tree: &str,
        files: &BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<BTreeMap<String, String>, GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["ls-tree", "-r", "-z", "--name-only", "--full-tree", tree]),
                "git ls-tree",
                cancel,
            )
            .await?;
        let all = names_in(&out, "ls-tree")?;
        // Also a file that goes: removing it would take the other one along.
        let changing: HashMap<String, &String> =
            files.iter().map(|f| (f.to_lowercase(), f)).collect();
        let mut arriving = HashMap::new();
        let mut arriving_folders = HashMap::new();
        for file in files.intersection(&all) {
            let name = file.to_lowercase();
            for folder in folders(&name) {
                arriving_folders.insert(folder.to_owned(), file);
            }
            arriving.insert(name, file);
        }
        let mut found = BTreeMap::new();
        for own in all.difference(files) {
            let name = own.to_lowercase();
            let other = changing
                .get(&name)
                .or_else(|| arriving_folders.get(&name))
                .or_else(|| folders(&name).find_map(|folder| arriving.get(folder)));
            if let Some(other) = other {
                found.insert((*other).clone(), own.clone());
            }
        }
        Ok(found)
    }

    /// Paths that differ between two commits or trees.
    pub(crate) async fn changed_between(
        &self,
        from: &str,
        to: &str,
        cancel: &CancellationToken,
    ) -> Result<BTreeSet<String>, GitError> {
        let out = self
            .run_ok(
                self.command().args([
                    "diff-tree",
                    "-r",
                    "-z",
                    "--name-only",
                    "--no-renames",
                    from,
                    to,
                ]),
                "git diff-tree",
                cancel,
            )
            .await?;
        names_in(&out, "diff-tree")
    }

    /// The merged files as a tree, or the paths that cannot be merged. Writes
    /// git objects only: no file, no index, no branch.
    async fn merged_tree(
        &self,
        ours: &str,
        theirs: &str,
        cancel: &CancellationToken,
    ) -> Result<Result<String, BTreeSet<String>>, GitError> {
        let spec = self
            .command()
            .args([
                "merge-tree",
                "--write-tree",
                "-z",
                "--name-only",
                "--no-messages",
                "-Xno-renames",
                ours,
                theirs,
            ])
            .timeout(self.read_limit);
        let out = run(spec, cancel).await?;
        if out.truncated {
            return Err(GitError::Parse(
                "truncated git merge-tree output".to_owned(),
            ));
        }
        if out.code == 1 {
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let paths: BTreeSet<String> = text
                .split('\0')
                .skip(1) // the tree, with conflicts in it
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect();
            if !paths.is_empty() {
                return Ok(Err(paths));
            }
        }
        let out = out.ensure_success("git merge-tree")?;
        let tree = String::from_utf8_lossy(&out.stdout);
        Ok(Ok(tree.trim_end_matches(['\0', '\n']).to_owned()))
    }

    /// `paths` with who changed them last in `range`.
    pub(crate) async fn with_authors(
        &self,
        range: &str,
        paths: BTreeSet<String>,
        cancel: &CancellationToken,
    ) -> Result<Vec<ChangedOnBoth>, GitError> {
        let mut out = Vec::with_capacity(paths.len());
        for path in paths {
            let (author_name, time) = if out.len() < LISTED_BOTH {
                self.last_change(range, &path, cancel).await?
            } else {
                (String::new(), 0)
            };
            out.push(ChangedOnBoth {
                path,
                yours: None,
                author_name,
                time,
            });
        }
        Ok(out)
    }

    /// Who changed `path` last in `range`, and when.
    pub(crate) async fn last_change(
        &self,
        range: &str,
        path: &str,
        cancel: &CancellationToken,
    ) -> Result<(String, i64), GitError> {
        let out = self
            .run_ok(
                self.command()
                    .args(["--literal-pathspecs", "log", "-1", "--format=%an%x00%ct"])
                    .args([range, "--", path]),
                "git log",
                cancel,
            )
            .await?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (name, time) = text.trim_end().split_once('\0').unwrap_or_default();
        Ok((name.to_owned(), time.parse().unwrap_or(0)))
    }
}
