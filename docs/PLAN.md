# Portero: development plan

How Portero goes from the design ([`DESIGN.md`](DESIGN.md)) to a released app. The design says **what** and **why**; this plan says **in which order** and **when each step is done**.

## Status

| Milestone | Status |
|---|---|
| M0 · Repository bootstrap | In progress |
| M1 · Core and CLI (design v0) | In progress |
| M2 · Menu bar app (design v1) | Not started |
| M3 · Manifest and trust (design v2) | Not started |
| M4 · Agents: socket and MCP (design v3) | Not started |
| M5 · Release | Not started |

Update this table, and the task checkboxes, in the same pull request that completes the work.

## How to work

- One milestone at a time, in order. Each milestone is split into pull requests of a reviewable size (one task group per PR is a good default); every PR targets `main`.
- A milestone is done only when its **Done when** list holds and CI is green.
- If a task changes behavior described in the design, update `DESIGN.md` in the same PR.
- Open decisions (design, section 13) are settled by the owner. When a task depends on one, ask before starting it.
- Spikes run outside the repository (a throwaway crate in the scratchpad). Their findings go into the design or plan in the PR that closes the spike task, and their code goes into that PR's description inside a collapsed `<details>` block, so nothing depends on a temporary folder.
- Validation before every PR: `scripts/verify.sh` (runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`; from M2 on it also builds the app with `xcodebuild`).

## M0 · Repository bootstrap

Goal: an empty but complete workspace where CI checks every PR.

- [x] `Cargo.toml` workspace with `resolver = "3"`, shared `[workspace.package]` (`edition = "2024"`, `license = "MIT OR Apache-2.0"`, `repository`), and shared `[workspace.lints]` (deny `unsafe_code` except where a crate opts in, `clippy::pedantic` as warn).
- [x] `rust-toolchain.toml` pinned to `stable` with `rustfmt` and `clippy`.
- [x] Empty crates under `crates/`: `portero-core`, `portero-manifest`, `portero-daemon`, `portero-cli` (binary `portero`), `portero-ffi`. Each with a one-line crate doc comment.
- [x] `.github/workflows/ci.yml`: on pull requests and pushes to `main`; jobs `fmt`, `clippy`, `test` on `macos-latest`, plus `test` on `ubuntu-latest` for `portero-core` and `portero-manifest`. Use `permissions: contents: read`. Pin actions to full commit SHAs.
- [x] `.github/dependabot.yml` for `cargo` and `github-actions`, weekly.
- [x] `.github/ISSUE_TEMPLATE/` with `bug.yml` and `feature.yml`, and `.github/pull_request_template.md` (what, why, how it was tested, design section touched).
- [ ] After the first green CI run: add the CI jobs (`fmt`, `clippy`, `test (macOS)`, `test (Linux)`, `harness`) as **required status checks** to the `Protect main` ruleset (owner approval needed to change the ruleset).

**Done when**: a PR with a trivial change runs every CI job and cannot be merged while one fails.

## M1 · Core and CLI (design v0)

Goal: `portero ls` is already useful on its own.

### Spike first

- [x] Small spike (throwaway branch, findings written into the PR description): does the `listeners` crate give PID for every listening TCP socket on macOS, including Docker Desktop's? Can `sysinfo`/`libproc` read the working directory and start time of same-user processes? Measure the cost of one full scan. The answer decides between `listeners` and direct `libproc` (design, section 4). **Result**: `listeners` + `sysinfo`, no `libproc` (findings in the PR that closed this task).

### `portero-core`

- [x] Model types: `Listener` (port, protocol, addresses: IPv4 and IPv6 of one port are one listener), `ProcessInfo` (pid, start time, name, executable, command line, cwd, uid), `ProcessId = (pid, start)`, `Project` (root, name, branch), `Category` (`System`, `Development`, `NoProject`). `serde` on all of them.
- [x] `PortSource` trait with the system implementation (`listeners` + `sysinfo`, macOS and Linux) and a fixture implementation for tests.
- [x] Project resolution: walk up from `cwd` to the git root; branch from `.git/HEAD` (handle detached HEAD and worktrees, where `.git` is a file).
- [x] Classification rules (design, section 4), each covered by a test.
- [ ] HTTP probe behind a trait: `GET /` on `127.0.0.1`, 1.5 s timeout, no cross-host redirects, `<title>` from the first 64 KiB. Decide the HTTP client in the PR (a small blocking client keeps `portero-core` free of an async runtime).
- [ ] Command-line masking for `token`, `key`, `secret`, `password` patterns (design, section 8), with tests.
- [ ] `snapshot()` that returns every listener enriched and grouped by project.

### `portero-cli`

- [ ] `portero ls`: table grouped by project; `--json` with a versioned shape (`"version": 1`); `--all` to include system listeners.
- [ ] `portero info <port>`: process, command line (masked), folder, project, probe result.
- [ ] Integration test: start an HTTP server on a free port inside a temporary git repository, run the CLI, assert it is listed under that repository with its title.

**Done when**: on the owner's machine, `portero ls` groups real dev servers by repository and branch and puts macOS's listeners under System; CI green on macOS and Linux.

## M2 · Menu bar app (design v1)

Goal: the app replaces running `portero ls` by hand.

### `portero-daemon`

- [ ] Polling loop on tokio (2 s with the popover open, 5 s closed), diffing snapshots into events (`port_opened`, `port_closed`, `status_changed`).
- [ ] Docker enrichment with `bollard`: match published ports to containers, container name, image, compose project; group with the repository when the compose working directory is inside it. Graceful when Docker is not running.
- [ ] Stop a process: `SIGTERM`, then `SIGKILL` after 5 s.

### `portero-ffi`

- [ ] UniFFI interface: start/stop the daemon, a callback for events, synchronous actions (`open`, `stop`, `reveal`), current snapshot.
- [ ] `scripts/build-xcframework.sh`: builds `aarch64-apple-darwin` and `x86_64-apple-darwin`, merges them, generates the Swift bindings and the XCFramework.

### The app (`app/`)

- [ ] Xcode project (decide in the PR: XcodeGen `project.yml` or a checked-in `.xcodeproj`), SwiftUI `MenuBarExtra` with `.window` style, `LSUIElement` so there is no Dock icon. Deployment target macOS 14 (decision D3).
- [ ] Popover per the design mock: groups, rows, status, actions (open, copy URL, reveal in Finder, open terminal, stop with confirmation).
- [ ] Menu bar icon with the count of development listeners.
- [ ] Notifications: a listener disappeared while the app was watching it (refined in M3 to manifest services).
- [ ] Settings: open at login (`SMAppService`), ignored ports and processes, HTTP probing on/off, polling interval.
- [ ] Localization with String Catalogs: English base, Spanish translation; no hard-coded strings.
- [ ] Add the app build (`xcodebuild build`) to CI.

**Done when**: on the owner's machine, the menu bar shows every dev server of a real multi-project setup correctly grouped (Docker containers included), and stopping one from the app works.

## M3 · Manifest and trust (design v2)

Goal: projects declare their services, and the user can start them safely.

### `portero-manifest`

- [ ] Rust types for `portero.json` (design, section 5.1) and the JSON Schema generated from them (for example with `schemars`), committed as `schema/portero.schema.json` and checked in CI to match the types.
- [ ] Validation with clear errors (path, line if possible): unknown keys, duplicate ids, `cwd` escaping the repository (`..`, symlinks), empty `start`, a service or component `url` that is not `http`/`https`.
- [ ] Trust hash: SHA-256 over the normalized executable part (`id`, `cwd`, `start`, `stop`, `env`, `kind`). Tests: the hash changes with commands and not with names, URLs or panels.

### `portero-daemon`

- [ ] Discover `portero.json` at each project root; reload on change.
- [ ] Trust store at `~/Library/Application Support/Portero/trust.json` (`0600`), keyed by repository path and hash.
- [ ] A manifest service claims a port only if the listening process is inside its repository (or a container of its compose project).
- [ ] Start/stop/restart for `process` and `stack` services, no shell, own process group, logs at `~/Library/Logs/Portero/<project>/<id>.log` with a header per launch and rotation at 5 MiB; `requires` and `requires_app` checks.

### The app

- [ ] Manifest services, including stopped ones with "Start"; "Partial" status for stacks.
- [ ] Trust flow: an untrusted manifest shows its information with disabled actions and a "Trust" button; when commands change, show the diff and ask again.
- [ ] Log viewer for launched services.
- [ ] Fixed panels rendered as typed blocks (design, section 5.3), `secret` hidden until clicked.

**Done when**: a multi-service project can be brought up and down entirely from the menu bar; editing a command in its `portero.json` disables its actions until trusted again.

## M4 · Agents: socket and MCP (design v3)

Goal: coding agents can ask Portero what is running and add context.

- [ ] Unix socket at `~/Library/Application Support/Portero/portero.sock` in a `0700` directory; reject peers with a different uid (`getpeereid`); JSON-RPC 2.0, one message per line; `subscribe` for events.
- [ ] Annotation store: bound to `ProcessId`, optional TTL (24 h max), one per origin and port, size and rate limits (design, section 5.2); dropped when the process dies.
- [ ] CLI talks to the socket when the app is running and falls back to direct read-only mode otherwise; `portero annotate`, `portero logs`, `portero start|stop`.
- [ ] `portero mcp`: MCP server over stdio with `rmcp`, translating to the socket; every tool in design section 5.4; untrusted fields marked; no tool can grant trust or read secrets.
- [ ] App shows annotations with their origin ("from Claude Code").
- [ ] Docs: `docs/AGENTS_INTEGRATION.md` explaining how to register Portero in Claude Code, Codex and other MCP clients, and a `portero.json` guide.
- [ ] End-to-end test: start a server, annotate it through `portero mcp`, see it in a snapshot, kill the server, see the annotation gone; `service_start` on an untrusted manifest fails with a clear message.

**Done when**: from Claude Code, `ports_list` answers, `port_annotate` shows up in the menu bar, an untrusted `service_start` is refused, and annotations disappear with their process.

## M5 · Release

Goal: anyone can install Portero.

- [ ] Owner decision: Apple Developer Program account for Developer ID signing and notarization.
- [ ] Release workflow on tags (`v*`): build the universal app, sign, notarize, staple, DMG, GitHub Release with checksums.
- [ ] Homebrew cask (own tap first).
- [ ] CLI install from the app's Settings (symlink to `/usr/local/bin`) and from the cask.
- [ ] Publish crates to crates.io if useful (`portero-core`, `portero-manifest`), reserving the names early.
- [ ] Publish the manifest JSON Schema at a stable URL and set it in the `$schema` examples.
- [ ] README with screenshots, install instructions and a quick start.

**Done when**: a clean Mac installs Portero from Homebrew, it opens without Gatekeeper warnings, and the quick start works as written.
