# Linking Gate and Keeper, the Assets screen, and the CLI

Extends `2026-12-23-gitgat-rebuild-design.md`. Where the two disagree on these topics, this one wins.

## Intent

The owner asked (2026-12-24) for four things:

1. Barrage Keeper running on Railway, as a project separate from Barrage Gate.
2. The best way to link the two, including whether a sign-in is needed.
3. A proper way to recognise and show the assets of a repository, so they can be locked.
4. A command line, so that AI agents and scripts can do what the app does.

New ideas beyond these are proposed to the owner first, not built.

## 1. Two products, one contract

- Keeper stays its own Cargo workspace, own deployment and own Railway project (`barrage-keeper`). Its only
  code dependency on Gate is `barrage-core` (path rules), so that both sides agree on what the same path is.
- Gate works fully as a Git client with no Keeper and no sign-in. Only locking needs both.
- Gate and the CLI talk to Keeper over the HTTP API and nothing else. Nobody but Keeper touches its database.

## 2. Sign-in

**Yes for locking, no for everything else. No Barrage account and no password of ours.**

A lock is only worth something if Keeper knows for certain who holds it, and that this person may use the
repository. The team already has that identity: the Microsoft Entra account they use for Azure DevOps.

| Option | Verdict |
|---|---|
| Microsoft Entra sign-in (chosen) | Same person as in Azure DevOps, so the pull request author can be matched to the lock owner. Leavers lose access at once. No passwords to store. |
| Own accounts with email and password | A second identity that must be mapped to Azure by hand. We would hold passwords. |
| One shared API key | Nobody knows who holds a lock. A leak opens everything. |
| No sign-in, trust `git user.name` | Anyone can claim to be anyone. |

- Gate opens the system browser (authorization code with PKCE). The CLI does the same, or `--device-code` on a
  machine without a browser.
- The refresh token is kept in the Windows Credential Manager. Access tokens stay in memory.
- Gate and the CLI share the sign-in.

## 3. Linking

A person sets one thing: Keeper's address.

1. Gate calls `GET /v1/info` on it. That endpoint is public and returns only what a sign-in needs: service name,
   API version, tenant id, audience and scope.
2. Gate signs the person in for that audience.
3. Gate reads the repository's Azure address from `origin` and learns its GUID from Azure DevOps.
4. Gate lists the locks and opens the event stream.

A team can commit the address in `.barrage.toml` on the default branch (`[keeper] url = "https://…"`), so that
colleagues need no setup. **An address that comes from a repository is only a suggestion:** Gate shows the host
and asks once before contacting it. Otherwise a hostile repository could make Gate send a real token to its own
server. Only `https` is accepted, except on loopback.

States shown in the app: not linked, sign-in needed, connected, offline (last known locks, marked as such, and
locking disabled), no access to this repository.

`/v1/info` is built now. The client side needs the two Entra app registrations.

## 4. Assets

**The problem today.** The Locks screen lists only protected files that the person has already changed. They
cannot find a file and lock it before working on it, which is the whole point of exclusive locking.

**What replaces it.** The screen becomes **Assets**: every protected file on the default branch, plus new ones in
the working tree.

- Protected means `lockable` on the default branch, exactly as in the main spec 9.1. The rules do not change.
- Each asset has a **kind**, for its icon, label and filter. It comes from the extension, and for `.uasset`
  from Unreal's common name prefixes. It is display only and never decides protection.

  | Kind | Recognised by |
  |---|---|
  | Level | `.umap` |
  | Level actor | a `.uasset` below `__ExternalActors__` or `__ExternalObjects__` |
  | Blueprint | `BP_`, `ABP_`, `BPI_`, `BPC_`, `GA_`, `GE_` |
  | Widget | `WBP_`, `UI_` |
  | Material | `M_`, `MI_`, `MF_`, `MPC_` |
  | Texture | `T_`, or `.png .tga .jpg .jpeg .exr .hdr .psd` |
  | Mesh | `SM_`, `SK_`, `SKM_`, or `.fbx .obj .blend` |
  | Animation | `A_`, `AM_`, `AS_`, `BS_` |
  | Effect | `NS_`, `NE_`, `FX_` |
  | Sound | `S_`, `SC_`, `SFX_`, `MS_`, or `.wav .ogg .mp3` |
  | Data | `DA_`, `DT_`, `E_`, `F_` |
  | Asset | any other `.uasset` |
  | File | anything else that is protected |

  Prefixes are compared with case, so that `a_file.uasset` is not an animation.
- Level actors have generated names. They are grouped under the level they belong to, with a count, and are not
  listed one by one unless opened.
- Filters: search, kind, folder, "changed by me", and once Keeper is linked, mine / teammates / free.
- A row shows kind, name, folder, size, local change and lock state. Until Keeper is linked the lock state says so
  once, at the top, and not on every row.
- The size is the real one. For an LFS file it is read from the pointer.
- If the rules cannot be read, the screen says so and shows no list. It never shows a file as unprotected because
  something failed.
- If the repository protects nothing, the screen explains it and shows the `.gitattributes` lines to add. It does
  not write them.

## 5. CLI

A second program, `barrage`, on the same engine crates. It is for people, scripts and AI agents.

```
barrage status | assets | diff | log | branches | rules          read only
barrage stage | unstage | commit | switch | branch               local changes
barrage fetch | pull | push                                      network
barrage doctor                                                   checks git, git-lfs, remote, rules, Keeper
barrage describe                                                 every command, argument and error code, as JSON
```

`barrage lock`, `unlock` and `locks` come with the client side of linking. Until then they are not present: a
command that cannot work is not offered.

- `--json` prints exactly one JSON document on stdout: `{"ok":true,"data":…}` or
  `{"ok":false,"error":{"code","message","hint"}}`. Anything else goes to stderr.
- Exit codes: 0 done, 1 failed, 2 wrong usage, 3 refused by a safety rule, 4 network or service unavailable.
- It never prompts. Something that needs a decision fails with a code and a hint.
- The safety rules of the app hold without exception: pull is fast-forward only, there is no force push, branch
  delete is `-d` only. `discard` is left out: an agent should not be able to throw away work in one call.
- `--repo <path>` selects the repository. The default is the current folder.
- Lists take `--limit`, and say when they were cut.

## 6. Keeper before it is reachable

Required before the first deployment, from the list in `services/keeper/README.md`:

- limits for slow, idle and stalled connections, and a cap on open connections;
- limits per caller on requests in flight and open streams, and a cap on the locks one person holds;
- `/healthz` says that Keeper is serving; `/readyz` reports the database, checked on a connection of its own, so that neither a busy service nor a database outage restarts it;
- `GET /v1/info`;
- a container image that runs as an unprivileged user.

Real repository permissions are **not** required for it, because without them Keeper refuses everyone. That is
the safe state to deploy in. They are required before the first repository is enrolled.

## 7. Deployment

- A Railway project of its own, with one Keeper service and one Postgres on the private network. The database gets
  no public address.
- One replica. Draining time 15 seconds, because Railway's default is none and Keeper needs up to 10.
- The first deployment uploads the source with the Railway CLI, so nothing has to be pushed to the public
  repository. Moving to Railway's Git integration is the owner's decision, since it needs a push.
- Entra and Azure values are the owner's to give. Until then the variables hold values that match no real tenant,
  so that no token can be accepted.

## 8. Left out, to be proposed

An MCP server on the CLI, asset thumbnails, who-depends-on-what for assets, a lock reminder, an Unreal plugin,
and AI-written commit messages.
