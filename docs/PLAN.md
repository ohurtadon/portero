# Portinel: development plan

How Portinel goes from the design ([`DESIGN.md`](DESIGN.md)) to a released app. The design says **what** and **why**; this plan says **in which order** and **when each step is done**.

## Status

| Milestone | Status |
|---|---|
| M0 · Repository bootstrap | Complete |
| M1 · Core and CLI (design v0) | Complete |
| M2 · Menu bar app (design v1) | In progress |
| M3 · Manifest and trust (design v2) | In progress |
| M4 · Agents: socket and MCP (design v3) | In progress |
| M5 · Release | In progress (M5.4 done; the optional M5.3 is on hold) |

Update this table, and the task checkboxes, in the same pull request that completes the work.

## How to work

- Finish one milestone before starting the next. Within each milestone, merge the PR blocks below in order unless a block is explicitly independent.
- Open one PR per coherent deliverable against `main`. Include the code, tests, documentation, and CI changes needed to verify that deliverable together. Split a block if it becomes hard to review or changes a trust boundary that needs its own verification.
- Name the PR block and its completed checklist items in the description. After local validation passes, open the PR ready for review, request Codex Code Review, and wait for the review of the current commit, as described in [`close-task`](../.claude/skills/close-task/SKILL.md).
- A milestone is done only when its **Done when** list holds and CI is green.
- If a task changes behavior described in the design, update `DESIGN.md` in the same PR.
- Open decisions (design, section 13) are settled by the owner. When a task depends on one, ask before starting it.
- Spikes run outside the repository (a throwaway crate in the scratchpad). Their findings go into the design or plan in the PR that closes the spike task, and their code goes into that PR's description inside a collapsed `<details>` block, so nothing depends on a temporary folder.
- Validation before every PR: `scripts/verify.sh` (runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; from M2 on it also builds the app with `xcodebuild`).

## M0 · Repository bootstrap

Goal: an empty but complete workspace where CI checks every PR.

- [x] `Cargo.toml` workspace with `resolver = "3"`, shared `[workspace.package]` (`edition = "2024"`, `license = "MIT OR Apache-2.0"`, `repository`), and shared `[workspace.lints]` (deny `unsafe_code` except where a crate opts in, `clippy::pedantic` as warn).
- [x] `rust-toolchain.toml` pinned to `stable` with `rustfmt` and `clippy`.
- [x] Empty crates under `crates/`: `portinel-core`, `portinel-manifest`, `portinel-daemon`, `portinel-cli` (binary `portinel`), `portinel-ffi`. Each with a one-line crate doc comment.
- [x] `.github/workflows/ci.yml`: on pull requests and pushes to `main`; jobs `fmt`, `clippy`, `test` on `macos-latest`, plus `test` on `ubuntu-latest` for `portinel-core` and `portinel-manifest`. Use `permissions: contents: read`. Pin actions to full commit SHAs.
- [x] `.github/dependabot.yml` for `cargo` and `github-actions`, weekly.
- [x] `.github/ISSUE_TEMPLATE/` with `bug.yml` and `feature.yml`, and `.github/pull_request_template.md` (what, why, how it was tested, design section touched).
- [x] After the first green CI run: add the CI jobs (`fmt`, `clippy`, `test (macOS)`, `test (Linux)`, `harness`) as **required status checks** to the `Protect main` ruleset (owner approval needed to change the ruleset). Done with the owner's approval in December 2026, together with the jobs added since (`build app (macOS)`, `licenses`): every job of the CI workflow is required, pinned to the GitHub Actions app so another integration cannot report them. Branches need not be up to date with `main` before merging. The Audit and Pages workflows are not required: they only run for some changes.

**Done when**: a PR with a trivial change runs every CI job and cannot be merged while one fails.

## M1 · Core and CLI (design v0)

Goal: `portinel ls` is already useful on its own.

### Spike first

- [x] Small spike (throwaway branch, findings written into the PR description): does the `listeners` crate give PID for every listening TCP socket on macOS, including Docker Desktop's? Can `sysinfo`/`libproc` read the working directory and start time of same-user processes? Measure the cost of one full scan. The answer decides between `listeners` and direct `libproc` (design, section 4). **Result**: `listeners` + `sysinfo`, no `libproc` (findings in the PR that closed this task).

### `portinel-core`

- [x] Model types: `Listener` (port, protocol, addresses: IPv4 and IPv6 of one port are one listener), `ProcessInfo` (pid, start time, name, executable, command line, cwd, uid), `ProcessId = (pid, start)`, `Project` (root, name, branch), `Category` (`System`, `Development`, `NoProject`). `serde` on all of them.
- [x] `PortSource` trait with the system implementation (`listeners` + `sysinfo`, macOS and Linux) and a fixture implementation for tests.
- [x] Project resolution: walk up from `cwd` to the git root; branch from `.git/HEAD` (handle detached HEAD and worktrees, where `.git` is a file).
- [x] Classification rules (design, section 4), each covered by a test.
- [x] HTTP probe behind a trait: `GET /` on `127.0.0.1`, 1.5 s timeout, no cross-host redirects, `<title>` from the first 64 KiB. Uses the blocking `ureq` client.
- [x] Command-line masking for `token`, `key`, `secret`, `password` patterns (design, section 8), with tests.
- [x] `snapshot()` that returns every listener enriched and grouped by project.

### M1 CLI PR · List and inspect local listeners

- [x] `portinel ls`: table grouped by project; `--json` with a versioned shape (`"version": 1`); `--all` to include system listeners.
- [x] `portinel info <port>`: process, command line (masked), folder, project, probe result.
- [x] Integration test: start an HTTP server on a free port inside a temporary Git repository and verify its group, branch, title, and port details with the compiled CLI. Run it in macOS and Linux CI.

**Done when**: on the owner's machine, `portinel ls` groups real dev servers by repository and branch and puts macOS's listeners under System; CI green on macOS and Linux.

## M2 · Menu bar app (design v1)

Goal: the app replaces running `portinel ls` by hand.

### M2.1 PR · Live snapshots and events

- [x] Polling loop on tokio (2 s with the popover open, 5 s closed), diffing snapshots into events (`port_opened`, `port_closed`, `status_changed`).
- [x] Verify event diffs and polling with fixture snapshots before wiring up the app.

### M2.2 PR · Read-only menu bar app

- [x] UniFFI interface: start/stop the daemon, a callback for events, and the current snapshot.
- [x] `scripts/build-xcframework.sh`: builds `aarch64-apple-darwin` and `x86_64-apple-darwin`, merges them, generates the Swift bindings and the XCFramework.
- [x] Checked-in `.xcodeproj`, SwiftUI `MenuBarExtra` with `.window` style, `LSUIElement` so there is no Dock icon. Deployment target macOS 14 (decision D3).
- [x] Popover per the design mock: groups, rows, and status.
- [x] Menu bar icon with the count of development listeners.
- [x] Localization with String Catalogs: English base, Spanish translation; no hard-coded strings.
- [x] Add the app build (`xcodebuild build`) to CI.

### M2.3 PR · Listener actions and preferences

- [x] Stop a process: `SIGTERM`, then `SIGKILL` after 5 s if the same process is still running.
- [x] Expose synchronous listener actions through UniFFI and add the popover actions (open, copy URL, reveal in Finder, open terminal, stop with confirmation).
- [x] Notifications: a development listener disappeared while the app was watching it (refined in M3 to manifest services).
- [x] Settings: open at login (`SMAppService`), ignored ports and processes, HTTP probing on/off, polling interval.

### M2.4 PR · Docker listener enrichment

- [x] Docker enrichment with `bollard`: match published TCP ports to containers and show the container name and image. Group by repository when the Compose working directory is inside it, or by engine and Compose project otherwise. Preserve host listeners when Docker is unavailable. Test repository grouping and the menu model.

### M2.5 PR · Favorite ports and closed ports (issue #28)

- [x] Favorites: a port is marked per project and port together, from a star on each row. A Favorites toggle in the top-right corner of the popover and the window limits the list to favorites. They persist in the app's own folder and cannot be set from the CLI, the socket or MCP.
- [x] Closed ports: a port that stopped listening leaves the list unless it is a favorite, which stays visible marked as closed. A listener that answers `404` is alive and stays listed, no longer shown as a warning.
- [x] Tests for the favorite key, persistence, and the closed-port rule.

**Done when**: on the owner's machine, the menu bar shows every dev server of a real multi-project setup correctly grouped (Docker containers included), and stopping one from the app works.

## M3 · Manifest and trust (design v2)

Goal: projects declare their services, and the user can start them safely.

### M3.1 PR · Manifest format, validation, and trust hash

- [x] Rust types for `portinel.json` (design, section 5.1) and a derived JSON Schema in `schema/portinel.schema.json` with a CI freshness test.
- [x] Validation with field paths and JSON decoding positions for unknown keys, duplicate IDs, commands, repository-contained working directories and HTTP/HTTPS URLs.
- [x] Trust hash: SHA-256 over the normalized executable fields (`id`, `cwd`, `start`, `stop`, `env`, `kind`). Tests distinguish execution changes from presentation edits.

### M3.2 PR · Manifest discovery and trust in the app

- [x] Discover `portinel.json` at each project root and reload it independently of listener changes.
- [x] Persist approvals in `~/Library/Application Support/Portinel/trust.json` (`0600`), with the canonical repository path and executable hash.
- [x] Match declared endpoints to unambiguous listeners owned by the repository or its Compose project.
- [x] Show declared services and trust state, with an app-only approval flow that previews command changes and checks the reviewed revision again before saving.
- [x] Render inline and file-backed panels as typed blocks. Reveal secret values and table cells only through an explicit action.

### M3.3 PR · Trusted service execution and logs

- [x] Start/stop/restart for trusted `process` and `stack` services, no shell, own process group, logs at `~/Library/Logs/Portinel/<project>/<id>.log` with a header per launch and rotation at 5 MiB; `requires` and `requires_app` checks.
- [x] Add service actions in the app, including "Start" for stopped services and "Partial" for stacks. Disable actions while a manifest is untrusted or its commands need approval again.
- [x] Port rows carry the service actions (Start on a closed favorite, Restart on a listening port) and are named after the manifest service or the agent's annotation instead of the process name.
- [x] A star on each service block marks all the ports the service declares as favorites; the Favorites filter lists those services, and a closed favorite of a service is shown by its block instead of a duplicate row.
- [x] Log viewer for launched services.

**Done when**: a multi-service project can be brought up and down entirely from the menu bar; editing a command in its `portinel.json` disables its actions until trusted again.

## M4 · Agents: socket and MCP (design v3)

Goal: coding agents can ask Portinel what is running and add context.

### M4.1 PR · Authenticated local socket and CLI

- [x] Unix socket at `~/Library/Application Support/Portinel/portinel.sock` in a `0700` directory; reject peers with a different uid (`getpeereid`); JSON-RPC 2.0, one message per line; `subscribe` for events.
- [x] CLI talks to the socket when the app is running and falls back to direct read-only mode otherwise. Add `portinel logs` and `portinel start|stop`, with the daemon enforcing existing trust checks.

### M4.2 PR · Agent tools and annotations end to end

- [x] Annotation store: bound to `ProcessId`, optional TTL (24 h max), one per origin and port, size and rate limits (design, section 5.2); dropped when the process dies.
- [x] Add `portinel annotate` over the socket.
- [x] `portinel mcp`: MCP server over stdio with `rmcp`, translating to the socket; every tool in design section 5.4; untrusted fields marked; no tool can grant trust or read secrets.
- [x] App shows annotations with their origin ("from Claude Code").
- [x] Docs: `docs/AGENTS_INTEGRATION.md` explaining how to register Portinel in Claude Code, Codex and other MCP clients, and a `portinel.json` guide (`docs/MANIFEST.md`).
- [x] End-to-end test: start a server, annotate it through `portinel mcp`, see it in a snapshot, kill the server, see the annotation gone; `service_start` on an untrusted manifest fails with a clear message.

### M4.3 PR · Claude Code plugin (independent)

Independent of M5: it needs no release, only the CLI on the `PATH`.

- [x] Plugin `portinel` (`plugins/portinel/`): registers `portinel mcp` and ships a skill that tells the agent when to use Portinel; no hooks, commands or tools of its own.
- [x] The repository is a plugin marketplace (`.claude-plugin/marketplace.json`); `claude plugin validate` passes for both.
- [x] Docs: plugin install in `docs/AGENTS_INTEGRATION.md`, with an instructions snippet for clients that have no plugin.
- [x] Codex: verified. OpenAI documents an equivalent plugin format (skills and MCP servers in a marketplace), but its manifest layout is still in transition and cannot be tested against a stable release yet, so it is not shipped now: it waits in [#40](https://github.com/ohurtadon/portinel/issues/40). Until then Codex uses `codex mcp add` and the snippet.
- [x] README: a section on using Portinel with AI coding agents, with the plugin install. The full quick start with screenshots stays in M5.2.

**Done when**: from Claude Code, `ports_list` answers, `port_annotate` shows up in the menu bar, an untrusted `service_start` is refused, and annotations disappear with their process.

## M5 · Release

Goal: anyone can install Portinel.

- [x] Owner decision: Apple Developer Program account for Developer ID signing and notarization. **Decided**: the owner has the account; CI signs and notarizes with an App Store Connect API key (setup in [`RELEASING.md`](RELEASING.md)).

### M5.1 PR · Signed release artifacts

- [x] Release workflow on tags (`v*`): build the universal app, sign, notarize, staple, DMG, GitHub Release with checksums (`release.yml`, `scripts/package-release.sh`). Verified with a manual run on `main`: the DMG and the app inside pass `spctl` as "Notarized Developer ID", the tickets are stapled and the checksums match. The tag path (on-main check, draft release) ran for `v0.1.0`: the draft carried the DMG, `SHA256SUMS` and `portinel.rb`, and the DMG and the app inside passed `spctl`, `stapler` and the checksum again. Published as 0.1.0.

### M5.2 PR · Installation and quick start

- [x] Homebrew cask template and generator in this repository (`packaging/homebrew/portinel.rb.in`, `scripts/make-cask.sh`): `release.yml` attaches the cask of each release as `portinel.rb`, and CI and `scripts/verify.sh cask` keep the template in step with the packaging script. The tap is a separate repository (decision D8).
- [x] Tap repository `ohurtadon/homebrew-tap` created (public, `main` protected) and the cask of 0.1.0 published in it. `brew style` and `brew audit --cask` pass. Steps in [`RELEASING.md`](RELEASING.md).
- [x] Check the cask on a clean Mac (a second administrator user): `brew install --cask ohurtadon/tap/portinel`, opening the app without a Gatekeeper warning, `portinel ls` from a new terminal and `brew uninstall --cask`. **Done** for 0.1.0, with a Homebrew prefix of the test user's own (`~/homebrew`), because a second user cannot share `/opt/homebrew` (see [`RELEASING.md`](RELEASING.md)): the install worked, `spctl` accepts the app as Notarized Developer ID with the quarantine set, the app opened with no warning and listed ports, `portinel ls` ran, and the uninstall quit the app and removed the app and the link. Homebrew 7 asks to confirm trust (`y/n`) on the first install; the tap's README, the README and the site now say so. Not exercised: the default `/opt/homebrew` prefix. `portinel --version` joins the check with [#43](https://github.com/ohurtadon/portinel/issues/43).
- [x] CLI install from the app's Settings: a symlink to `/usr/local/bin/portinel` that Settings creates, updates (app moved) and removes, never touching a file or a link that is not Portinel's. When the directory is not writable it shows the `sudo` command instead of asking for privileges.
- [x] CLI install from the cask (`binary` stanza, already in the template): after a clean install `portinel` resolved from a new terminal to the link the cask made in Homebrew's `bin`, and the uninstall removed it.
- [x] Publish the manifest JSON Schema at a stable URL and set it in the `$schema` examples. Already served from `raw.githubusercontent.com/ohurtadon/portinel/main/schema/portinel.schema.json` (public repository) and used in the design and the manifest guide.
- [x] Website on GitHub Pages: a static site in `site/` (no scripts or assets from other origins) deployed by `pages.yml`, which also serves the schema at `schema/v1/portinel.schema.json`. Live at `https://ohurtadon.github.io/portinel/` ([`SITE.md`](SITE.md)). Moving the `$schema` examples to the site's URL waits on the custom domain decision (D7).
- [x] README install instructions and quick start. **Decided**: the README carries no screenshots.

### M5.3 optional PR · Rust crate publication

- [x] Prepare `portinel-core` and `portinel-manifest` for crates.io: package metadata and a README each, and `publish = false` on the other crates so they cannot be published by mistake. `cargo publish --dry-run` passes for both.
- [ ] Publish them (reserve the names). It cannot be undone, only yanked, and it needs the owner's go-ahead and a decision on the version to publish (they follow the workspace version, now `0.2.0`). This block is independent of Homebrew and the app release. **On hold**: the owner decided not to publish the crates with 0.2.0.

### M5.4 PR · Rename to Portinel (decision D9)

The items of M5.1 and M5.2 were first done under the former name, Portero, and the release `v0.1.0` went out with it. This block redoes what the name touches.

- [x] Rename in this repository: crates, CLI, manifest and schema file names, environment variables, data paths, bundle identifier, Xcode project, assets, String Catalogs, site, docs, scripts, workflows, cask template and Claude Code plugin. Say the project is built in Rust in the README, the site and the cask.
- [x] Rename the GitHub repository to `ohurtadon/portinel` and check the site at `https://ohurtadon.github.io/portinel/`. Done: the site and the schema answer at the new address (the old `/portero/` path is gone, as expected), the description is in English and says Rust, the topics include `rust`, and the open issues use the new name.
- [x] Remove the Portero release and tag `v0.1.0`, and release Portinel 0.1.0 from the renamed repository. Done: a manual run on `main` and the tag run both signed, notarized and stapled the app, and `spctl` accepted the DMG and the app as Notarized Developer ID. [Portinel 0.1.0](https://github.com/ohurtadon/portinel/releases/tag/v0.1.0) carries `Portinel-0.1.0.dmg`, `SHA256SUMS` and `portinel.rb`, whose `sha256` matches the checksums.
- [x] In the tap, replace `Casks/portero.rb` with `Casks/portinel.rb` ([homebrew-tap#3](https://github.com/ohurtadon/homebrew-tap/pull/3): `brew style` and `brew audit --cask` pass) and repeat the clean-Mac check. Done: the tap pull request is merged and the owner repeated the clean-Mac check with Portinel 0.1.0, which worked.
- [x] Release Portinel 0.2.0 with the security fixes of [#49](https://github.com/ohurtadon/portinel/pull/49) ([#51](https://github.com/ohurtadon/portinel/pull/51) sets the version). The tag run signed, notarized and stapled the app. The draft's DMG matched `SHA256SUMS`, and `spctl` accepted the DMG and the app as Notarized Developer ID. [Portinel 0.2.0](https://github.com/ohurtadon/portinel/releases/tag/v0.2.0) is published. The tap carries it through [homebrew-tap#4](https://github.com/ohurtadon/homebrew-tap/pull/4); `brew style` and `brew audit --cask --online` pass. The clean-Mac check was not repeated for 0.2.0, because only the version and checksum of the cask changed.
- [x] Release Portinel 0.2.1 with the compact manifest controls and visible tooltips of [#53](https://github.com/ohurtadon/portinel/pull/53) ([#54](https://github.com/ohurtadon/portinel/pull/54) sets the version). The tag run signed, notarized and stapled the app. The draft's DMG matched `SHA256SUMS`, and `spctl` accepted the DMG and the app as Notarized Developer ID. [Portinel 0.2.1](https://github.com/ohurtadon/portinel/releases/tag/v0.2.1) is published. The tap carries it through [homebrew-tap#5](https://github.com/ohurtadon/homebrew-tap/pull/5); `brew style` and `brew audit --cask --online` pass.
- [x] Release Portinel 0.3.0 with the Ports and Services views of [#56](https://github.com/ohurtadon/portinel/pull/56) ([#57](https://github.com/ohurtadon/portinel/pull/57) sets the version). The tag run signed, notarized and stapled the app. The draft's DMG matched `SHA256SUMS`, and `spctl` accepted the DMG and the app as Notarized Developer ID. [Portinel 0.3.0](https://github.com/ohurtadon/portinel/releases/tag/v0.3.0) is published. The tap carries it through [homebrew-tap#6](https://github.com/ohurtadon/homebrew-tap/pull/6); `brew style` and `brew audit --cask --online` pass.

**Done when**: a clean Mac installs Portinel from Homebrew, it opens without Gatekeeper warnings, and the quick start works as written.
