# Barrage Gate

A light Git client for Windows, for teams whose files cannot be merged: Unreal Engine assets (`.uasset`, `.umap`), `.psd`, `.blend`, `.fbx`.

> **Preview. File locking does not work yet.** Gate shows which files are protected, but nobody can lock one, and nothing stops two people from changing the same asset. Agree with your team first.

## Install

You need Windows 10 or 11 (64-bit) and [Git for Windows](https://git-scm.com/download/win) 2.45 or newer. Its installer also offers Git LFS; leave that ticked.

1. Download `Barrage-Gate-<version>-preview-x64-setup.exe` from [Releases](https://github.com/AyoubDroubi/GitGat/releases).
2. Run it. It installs for your user only and needs no administrator rights.
3. It is not signed, so Windows may warn: choose **More info**, then **Run anyway**.

To update, close Gate and run the newer installer. When it says that an older version is installed, choose **Do not uninstall**. Your repositories are never part of the installation.

## The first five minutes

1. Open Barrage Gate and choose **Open repository**. Pick a folder that is already a Git repository, or choose **Clone…** under Repositories to get one from a server.
2. **Changes** lists what you changed. Click a file to see its diff. For an asset you see its old and new size.
3. Choose **Stage file** on the files that belong together, write a message, and commit.
4. **Pull** gets the work of others, **Push** sends yours. Gate never forces a push and never merges by itself: when both sides have new commits, it shows what combining them would do, and combines them only when you say so. Files that both sides changed are still for a person to merge with Git.
   Gate also asks the server for new commits by itself: when a repository opens, when you come back to its window after 5 minutes, and every 10 minutes while the window is in front. It runs `git fetch --prune origin`: your files and branches stay as they are, and `origin/…` names of branches that are gone on the server are removed here. It never asks you to sign in, ends when you start something else that needs the server, and stops after two failures until a fetch works. While it runs, `barrage pull` in a terminal can answer `busy_elsewhere` for a moment. Turn it off in **Settings**: **Check the server for new commits**.
5. **Assets** lists the protected files with their kind and size. **History** and **Branches** show the rest.

## What it does not do yet

- Lock a file, or stop anybody from changing an asset that somebody else is working on.
- Sign in, or show pull requests. Git asks for your sign-in itself, as it does without Gate.
- Know every token. An address for **Clone…** that holds a password, or a token of GitHub or GitLab, is refused, because Git would keep it in the folder as plain text. Other tokens in place of the name look like a name and are not recognised.
- Merge two versions of one file, or fetch one side for you. Settle the file in its own program or with Git, then mark it as resolved in Gate.
- Update itself. The installer is not signed.
- It was tried with made-up repositories on Windows 11. A real Unreal project, Azure DevOps and Windows 10 were not tried.

## Remove it

Uninstall **Barrage Gate** in Windows Settings, under Apps. Your files and commits stay as they are. Two things stay behind: the folder `%LOCALAPPDATA%\work.aldroubi.barrage.gate`, with the list of recent repositories and commit messages you had begun, and the setting `lfs.setlockablereadonly=false` in the repositories you opened. If you installed the skill for Claude Code, run `barrage skill --remove` first.

## Command line

`barrage` does the same without a window, for people, scripts and AI agents. Download `barrage-cli-<version>-preview-windows-x64.zip` from [Releases](https://github.com/AyoubDroubi/GitGat/releases) and unzip it; the installer of the window does not contain it. Keep `barrage.exe` and `barrage-guard.exe` in the same folder: without the second one, programs that git leaves running end with each command.

```
barrage status | assets | diff | log | show | branches | rules   read only
barrage tags | tag create | tag push | tag delete                lists tags, makes one here, sends it, deletes one that is only here
barrage compare                                                  opens two versions of a .uasset in Unreal Editor, which runs the project's own code; with --json writes both to files
barrage why | try-rule                                           which rule hides a file, what a rule would hide
barrage files                                                    lists files such as .gitignore, writes a missing one with --write
barrage stage | unstage | commit | switch | branch               local changes
barrage undo-commit | revert | resolve                           take back a commit, choose a version in a conflict
barrage fetch | pull | push                                      network
barrage combine                                                  joins both sides in one commit: shows it first, does it with --write
barrage doctor                                                   checks git, git-lfs, the remote and the rules
barrage describe [command]                                       every command, argument and error code, as JSON
barrage skill --install | --remove                               teaches Claude Code to use it
```

- `--json` prints exactly one document on stdout: `{"ok":true,"data":...}` or `{"ok":false,"error":{"code","message","hint"}}`. An error about certain files also lists all of them in `files`.
- Exit codes: 0 done, 1 failed, 2 wrong usage, 3 refused by a safety rule, 4 network or service unavailable. `doctor` exits 0 whenever it could look; read `healthy`.
- It never prompts. Pull is fast-forward only, nothing is ever forced, and there is no `discard`.
- Killing `barrage` also stops the git it started (Windows, Linux). A stopped write can leave an `index.lock`: the next write says `index_locked` (or `ref_locked` for the lock of a branch or tag, with its file), and after a stopped `switch` or `pull` `status` names it too.
- After a stopped `switch` or `pull`, `status` lists the leftover files. `unknown` ones may be half written: look at them first. Unstage a staged leftover before you restore or delete it. `commit` refuses leftovers, also when it cannot tell whether there are any, unless you pass `--with-left-over`.
- A switch or pull that stops half way (a file is open in another program, an LFS download fails) leaves files that look like your changes. The error is `files_in_use` or `partly_updated`, and `status` lists them under `unfinished` until they are restored or deleted. Never commit them.
- `stage` and `commit` list staged files that look as if they hold a password under `suspects`, with the line and never the password. It is a hint: it stops nothing and misses some.
- `commit` answers `"detached": true` when no branch holds the new commit. `switch` refuses to leave such a commit behind.
- Paths start at the root of the repository, wherever the command runs. `--repo <path>` selects the repository.
- Lists stop at `--limit` (0 means all) and then say `"truncated": true`. In `assets`, compare the length of `unlisted` with `unlistedTotal`.

Claude Code learns it with `barrage skill --install`; run that again after an update. Another AI agent needs one instruction, "run `barrage describe` first", and then works like this:

```
barrage status --json
barrage assets --kind blueprint --search hero --json
barrage stage Content/BP_Hero.uasset --json
barrage commit -m "Raise the hero's jump height" --json
barrage push --json        # exit 3, "rejected_non_fast_forward": pull first
```

## Develop

This repository holds the engine and command line (`crates/barrage-*`), the desktop app (`apps/desktop`) and **Barrage Keeper** (`services/keeper`), the service that will keep the locks. Keeper is not connected to Gate yet. Start with [docs/HANDOVER.md](docs/HANDOVER.md). Design: `docs/superpowers/specs/2026-12-23-gitgat-rebuild-design.md`.

`cargo build --release -p barrage-cli` builds the command line; the program is `target/release/barrage`.

```
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Desktop app (Tauri + Svelte), from `apps/desktop` (the Tauri CLI must run in the folder that contains `src-tauri`):

Windows PowerShell (5.1 has no `&&`; use `;`):

```powershell
cd apps/desktop; npm --prefix ui install
npx --prefix ui tauri dev            # starts `npm run dev:tauri` (Vite on 1420) and the app
npm --prefix ui test                 # vitest
npm --prefix ui run check            # svelte-check
```

Git Bash / macOS / Linux:

```
cd apps/desktop
npm --prefix ui install
./ui/node_modules/.bin/tauri dev     # same as `npx --prefix ui tauri dev`
npm --prefix ui test                 # vitest
npm --prefix ui run check            # svelte-check
```

`npx --prefix ui tauri` runs the Tauri CLI installed in `ui/node_modules` while staying in `apps/desktop`, the folder the CLI searches for `src-tauri`.

`dev:tauri` passes `--bypass-lock`, so a browser preview of the same UI on another port does not stop the app from starting. Port 1420 must be free.

Requires Rust 1.98.1 (pinned by `rust-toolchain.toml`) and Git 2.45 or newer. There are no GitHub Actions; verify locally.
