# Portinel: design document

> Status: implementation progress is tracked in [the development plan](PLAN.md).

## 1. What it is

Portinel is a **macOS menu bar app** that shows what is listening on your machine's ports, grouped by project, and lets you open, read the log of, start and stop development services.

It has two layers of information:

1. **Universal detection.** With zero configuration, Portinel sees every listening port of your user's processes, the process holding it, its working directory, its git repository and branch, the page title if it answers HTTP, and the Docker container if there is one.
2. **Declared context.** A project can declare its services in a **manifest** (`portinel.json`), and an AI coding agent (Claude Code, Codex…) can **annotate** a port live over MCP: what it is, which branch, which test user is signed in, which links matter.

What sets Portinel apart from a port viewer is the **contract with agents**: the manifest and the MCP tools. Agents don't only write context, they also ask questions ("what is holding 3000?", "which port is free?", "give me the web server's log").

### Why

Developers juggling several projects end up with a pile of local servers and no clear picture of them:

- `lsof -iTCP -sTCP:LISTEN` answers "which PID", not "which project, which branch, what is it".
- Docker-hosted services show up as `com.docker.backend`, with no idea which container is which.
- Per-project dashboards and scripts have to be remembered, started, and kept in a browser tab, and each one only knows its own project.
- Coding agents start dev servers in the background and lose track of them; the next agent (or the human) has no way to ask what is running and why.

### Non-goals

- Not a firewall or a network scanner: only ports on **this** machine.
- No cloud, no accounts, no telemetry. Everything stays on the machine.
- Never runs anything the user has not approved (section 6).
- No Mac App Store build (section 9).

## 2. User experience

**Menu bar icon** showing the number of development services listening. It changes color when something is wrong (a manifest service went down, or a port conflict).

**Opening the app again** (Spotlight, Finder, `open`) shows a regular window with the same content as the popover, including the settings button. macOS hides menu bar items that do not fit (a crowded menu bar when the frontmost app has many menus, or the notch), and the app has no Dock icon, so without this the app could become unreachable. A normal launch does not open the window.

**Popover** (on click):

```text
Portinel                                   12 ports   ⚙︎
─────────────────────────────────────────────────────────
▾ my-app · feature/search                   ✓ trusted
    ● Web                   3000   Open  Log  ■
    ● API                   8080   Open  Log  ■
    ◐ Data stack            2/3    Adminer  ■
    ○ Docs site             4000   ▶ Start
    ▸ Dev links (4)                from manifest
    ▸ Search tuning session…       from Claude Code
▾ other-project · main
    ● vite                  5173   Open
▸ No project (2)
▸ System (5)
```

- **Two views**: a **Ports | Services** control in the header picks what the list shows, and the app remembers the choice. **Ports** lists what is listening now, grouped as below; a port a manifest service declares is named after that service and carries its Restart button. **Services** lists only the projects with a `portinel.json`: their trust status and control permission, each declared service and the manifest's panels. A running service shows in both views, as a port in one and as a service in the other, never twice in the same list.
- **Grouped by project**: the manifest's name or, without one, the git repository's root folder name. Containers outside a repository are grouped by Docker engine and Compose project. "No project" holds the other ungrouped processes and "System" (collapsed) holds macOS's own listeners (AirPlay on 5000/7000, `rapportd`, `ControlCenter`…).
- **Per row**: status, name, port, and actions: open in the browser, copy URL, view log, reveal the folder in Finder, open a terminal there, stop; and start, for manifest services that are not running.
- **Favorites**: a star on each row marks the port as a favorite, and a **Favorites** toggle (a star) in the top-right corner of the popover and the window limits the current view to favorites. A favorite is the pair of a project and a port, so the same port number in another project is a different entry. The project is the canonical Git repository root; for containers outside a repository it is their Docker engine and Compose group, and listeners with no project share one "No project" scope. The process is not part of the key, so a favorite survives restarting the server. System listeners cannot be favorites. A favorite that is not listening stays in the list, dimmed and marked **Closed**, under the name it last had; every other closed port leaves the list (see "Closed ports" in section 4). A favorite on a port, or last seen held by a process name (the host process, for a container), that Settings ignores is not listed as closed, because the scan hides it rather than the port being closed. Favorites are local app state: they are saved in `~/Library/Application Support/Portinel/favorites.json` (versioned, at most 500 entries, `0600` in a `0700` folder) and cannot be read or changed through the CLI, the socket or MCP. They grant no trust and run nothing. Moving or renaming a project's folder starts it with no favorites.
- **Stop** a process owned by the current user (with a confirmation if it is not a manifest service). The confirmation identifies the port and PID and explains the forced stop.
- **Project panels** (test accounts, links…) are collapsible and show where they come from: "from manifest" or "from Claude Code".
- **Notifications** (opt in): a development listener disappeared during live polling. Manifest-backed notifications in M3 cover service failures, port conflicts and manifest changes that need approval.
- **Settings**: open at login through `SMAppService`, ports or process names to ignore, HTTP probing on/off, and an adaptive or fixed polling interval. Process names match exactly without ASCII case sensitivity. Scan changes apply to the running daemon.
- **Manifest review**: show declared services as soon as the project is detected. Open a separate review window for the selected repository with its current executable fields and the previous approval when commands change. Reveal and copy controls are available for deliberately selected panel secrets.
- **Row names**: a row is named after the manifest service that declares its port, then the title of an agent's annotation, then the container or process name. The favorite stores that name, so a closed favorite keeps `pro-web` instead of falling back to `node`.
- **Manifest status** (Services view): the trust status is a shield icon at the right of the project's title row, whose tooltip names it (orange when the manifest changed). Review sits next to it while the manifest needs approval, and a trusted manifest adds the CLI and agent control switch as an icon (section 6, rule 6). An invalid manifest, or an unreadable trust store, is also said in words above the services.
- **Manifest service actions**: show stopped, running and partial states. Each service is one line: its name, state, star and a "⋯" menu like the menu of a port row: Open in Browser and Copy URL for the link the service declares (its own, or else its first port's; `http` and `https` only), Reveal in Finder and Open in Terminal for the project's folder, then Start, Restart, Stop and Logs. A trusted manifest enables Start, Stop and Restart when the action applies; Logs is enabled when the service has output. A listening port row also carries a Restart button for the service that declares its port; it is disabled while the manifest is not approved and absent when no service declares the port (or several do). Each service block has its own star, which marks or unmarks every port the service declares, so a service and its ports share one favorite state. In the Ports view a closed favorite is a closed row, whichever service declares it; in the Services view its service shows it, with Start in its menu. Under the Favorites filter the Services view lists only the services with a favorite port and hides the manifest panels. Logs opens a separate read-only window with the latest local output and a refresh control.
- **Localization**: English is the base language; Spanish is the first translation (Xcode String Catalogs).

## 3. Architecture

```text
┌──────────────────────── Portinel.app ─────────────────────────┐
│  SwiftUI interface (MenuBarExtra)                             │
│        │  UniFFI                                              │
│  portinel-ffi ──► portinel-daemon (Rust, tokio)                 │
│                    ├─ port polling       (portinel-core)       │
│                    ├─ manifests and trust (portinel-manifest)  │
│                    ├─ annotations with TTL                    │
│                    ├─ launched processes and logs             │
│                    └─ Unix socket (JSON-RPC 2.0) ◄────────┐   │
└───────────────────────────────────────────────────────────┼───┘
                                                            │
   `portinel` CLI (ls, annotate, logs…) ─────────────────────┤
   `portinel mcp` (MCP server over stdio) ◄─ Claude Code ────┘
```

### Rust workspace (`crates/`)

| Crate | Responsibility |
|---|---|
| `portinel-core` | Model (`Port`, `Process`, `Project`, `Service`, `Annotation`), port and process detection, enrichment (git, Docker, HTTP), system/dev classification. No global state; testable with fixtures. |
| `portinel-manifest` | The `portinel.json` format, JSON Schema, validation, trust hash. |
| `portinel-daemon` | Live state: polling loop, diffs → events, annotation store, trust, starting and stopping services, logs, Unix socket. |
| `portinel-cli` | The `portinel` binary: `ls`, `info`, `annotate`, `logs`, `start`, `stop`, `mcp`. |
| `portinel-ffi` | UniFFI facade consumed by the Swift app (event subscription and actions). |

### Swift app (`app/`)

A checked-in Xcode project with a SwiftUI `MenuBarExtra` app (`.window` style) that links `portinel-ffi` as a static XCFramework for Apple silicon and Intel. `LSUIElement` keeps it out of the Dock. The popover and the reopen window render live snapshots and observe their native windows to update the daemon's polling cadence; the list counts as visible while either is on screen. Swift dispatches callbacks to the main actor. UniFFI resolves local browser URLs and working directories for the current listener. Swift opens a browser, selects the folder in Finder or passes the directory to Terminal through AppKit. The app runs the synchronous stop call off the main actor. Process arguments are omitted from the menu records.

### Who runs the daemon

In v1, **the daemon runs inside the app** (a tokio runtime on a background thread, started by the FFI layer). One process, launched at login with `SMAppService`. No `launchd` agents to install, one signed binary.

If the app is not running, the CLI falls back to **direct read-only mode**: it detects on its own (`portinel ls` works) but there are no annotations, logs or actions. It also scans directly while the app has no current snapshot. A headless `portineld` (Linux, servers) remains possible later without changing the protocol.

### Socket and protocol

- Unix socket at `~/Library/Application Support/Portinel/portinel.sock` (mode `0600`), in a directory owned by the user with mode `0700`. The app creates the directory if needed and refuses to serve, and the CLI refuses to connect, when it is not private. A stale socket file is replaced; a live one means another instance is running, and the app then works without a socket. The app removes its socket when it quits.
- On accept, the peer's user is checked (`getpeereid`): same user only. At most 32 connections at a time.
- JSON-RPC 2.0, one message per line (1 MiB per request). The same operations as the MCP tools (section 5.4), plus `hello` (protocol version, currently `1`) and `subscribe`, after which the connection also receives `event` notifications (`port_opened`, `port_closed`, `status_changed`). Results carry `"version": 1`; adding fields keeps the version. Standard JSON-RPC error codes apply; Portinel's own errors use `-32000` with a stable `data.reason` (`untrusted`, `not_found`, `busy`, `unavailable` and so on).
- Implemented in M4.1: `hello`, `ports_list`, `port_info`, `service_list`, `service_start`, `service_stop`, `service_restart`, `service_logs` and `subscribe`. Service methods name a project by its canonical repository root. They act only when the app shows the manifest as trusted and the user has allowed the CLI and agents to control that project's services (section 6, rule 6; refused with `not_allowed` otherwise), through the same revalidation as the app's own buttons. `service_list` reports that choice as `external_control`. For `requires_app`, the app reports its running apps when a socket request needs them. No method changes trust.
- `PORTINEL_SOCKET` points the CLI at another socket (used by tests); the app always serves the fixed path.
- `portinel mcp` is a thin translator: an MCP server over stdio (the `rmcp` crate) that speaks JSON-RPC to the socket. Any agent can register it without networking:

```bash
claude mcp add portinel -- portinel mcp
```

## 4. Detection

### Ports and processes

- **Listening ports** (TCP `LISTEN` only in v1; UDP is out of scope, decision D6) with their PID, via the `listeners` crate (on macOS, per its source, it walks `proc_listpids` + `proc_pidfdinfo` with `PROC_PIDFDSOCKETINFO`; it also covers Linux and Windows). It returns every socket, so Portinel keeps TCP sockets in `LISTEN` and groups the IPv4 and IPv6 entries of a port. One full scan costs about 2 ms. Never spawn `lsof`.
- **Process**: name, executable path, command line, working directory, user, start time, read with `sysinfo`. The **start time** is part of the identity: `(pid, start)` avoids confusing a reused PID. The identity uses the start time in seconds: macOS hands out PIDs sequentially (wrapping at 99,999), so in practice a PID is not reused within the same second.
- Without privileges, the sockets of processes owned by another user cannot be read (in the spike, root's `launchd` listener was the one missing), so v1 does not list them; they would fall under System anyway. Portinel never asks for privileges. If they are ever needed, the `net.inet.tcp.pcblist_n` sysctl that `netstat` reads is a candidate (not tested).

### Project

Walk up from the process working directory to the nearest ancestor with a `.git` entry. The root folder name is the default project name. Read `HEAD` from the `.git` directory or from the `gitdir` path in a worktree or submodule's `.git` file. Relative `gitdir` paths are resolved from the folder containing the file. This uses only filesystem reads. A detached, unreadable or malformed `HEAD` leaves the branch unknown while keeping the project. Processes from the same repository are grouped even when they run in subfolders. In M3, a `portinel.json` at the root supplies the project name and services.

### Docker

When a port scan sees a known Docker Desktop (`com.docker.backend`, `vpnkit`) or OrbStack forwarder, the app's daemon uses `bollard` to list running containers through that engine's per-user Unix socket. The request is read-only and has a one-second deadline. The snapshot matches published TCP ports by engine, host port and overlapping address. Multiple bindings of the same container can match one listener. If multiple containers match, the engine is unavailable or the address is unknown, the app shows the original host listener. Container rows show a name such as `my-app-postgres-1` and an image reference.

`com.docker.compose.project.working_dir` is a grouping hint for containers with a `com.docker.compose.project` label. If it resolves to an existing local directory inside a Git repository, the app uses that repository and branch. Otherwise container rows are grouped by engine and Compose project, with a group for standalone containers on each engine. This label is display metadata and grants no trust or process actions.

### HTTP probing

For development ports, start with `GET /` on `127.0.0.1:<port>`. The blocking `ureq` client uses no proxy. Follow up to three redirects on the same HTTP origin, with one 1.5 s timeout for the entire probe. Record the last HTTP status code, the HTML title, and any same-origin favicon URL declared in the first 64 KiB of the body. Do not fetch the favicon. Probing can be turned off globally and per port, since a request may have side effects on unusual servers.

### Closed ports

The snapshot lists only sockets that are listening at the time of the scan, so a port that was closed after being seen is not listed: its row disappears on the next scan, and `port_closed` is emitted. The app keeps no history of closed ports, except favorites (section 2), which it shows as **Closed** until they listen again.

An HTTP `404` does not mean the port is gone. The probe received a response, so the server is alive and only has no route for `/`. Such a listener stays listed with its status, shown like any other response instead of as a warning. Other `4xx` and `5xx` statuses keep the warning color.

### Classification

Evaluate the rules in the order below. The classifier takes process metadata, the resolved project, and a verified Apple signature flag when available.

- **System**: executable under `/System`, `/usr/libexec`, `/usr/sbin` or signed by Apple; or owned by root with no project. In v1 this means the user's own macOS processes (`ControlCenter`, `rapportd`…), since root's listeners are not visible (section 4, Ports and processes).
- **Development**: has a project, runs a binary under a `target/` directory, uses a known runtime (`node`, `bun`, `deno`, `python`, `ruby`, `java`, `dotnet`), or is a known Docker Desktop or OrbStack port holder (see Docker above). Match names case-insensitively against the process name and the executable's file name. Accept a Windows `.exe` suffix and versioned Python names such as `python3` and `python3.12`.
- **No project**: everything else.

### Snapshot

Each snapshot builds on one listener scan and enriches its included listeners with the process metadata available for their full identities, using masked command arguments. Group development listeners by repository root, even when multiple projects have the same folder name. Keep development listeners without a Git project and other ungrouped listeners in No project, and keep system listeners in System.

Callers can supply verified Apple signatures and choose whether to probe HTTP globally or skip specific ports. The app can omit ports and process names from snapshots and probing. Probe only development listeners that can receive IPv4 loopback traffic and have a single possible owner at that endpoint in the full scan. An ambiguous endpoint or a probe with no HTTP response leaves the listener visible without HTTP metadata.

### CLI

`portinel ls` renders the local snapshot as a table with Git groups, branches when known, and a No project section. `--all` adds System. `--json` produces a document with `version: 1` and `projects`, `no_project`, and `system` arrays. Each project has `root`, `name`, `branch`, and `listeners`. Each listener reports `port`, `protocol`, `addresses`, `process_id`, `process_name`, `category`, and `http`. Unknown optional values are `null`, and the `system` array is empty without `--all`. The list includes HTTP status and title when available.

`portinel info <port>` reports every listener on that TCP port, including system listeners, with available process, masked arguments, folder, project, branch, container, and HTTP details. It only sends HTTP probes for the requested port and exits with an error if there is no matching listener.

When the app is running, `ls` and `info` read the app's snapshot over the socket (`ports_list`, `port_info`) and print the same formats; otherwise they scan directly. `portinel logs <service> [--lines <n>]` and `portinel start|stop|restart <service>` need the app. They act on the Git project that contains the current folder, or `--project <dir>`. Log lines are untrusted output and are printed with control characters escaped. A refused action exits with an error, for example when the manifest is not trusted in the app.

From the app's socket, listeners in `--json` also carry `service` (the manifest service that declares the port, when one does) and `annotations`, and `http` is marked `untrusted: true`. These fields are additive, so the document stays at `version: 1`. `portinel annotate <port> --title <text> [--blocks <file>] [--ttl <seconds>]` writes an annotation as "portinel CLI" (or `--origin`), and `--clear` removes it. `portinel mcp` is the MCP server for agents (section 5.4, and [`AGENTS_INTEGRATION.md`](AGENTS_INTEGRATION.md)).

### Pace

The daemon takes an immediate snapshot. It then uses either a fixed interval or the adaptive default of 2 s with the popover open and 5 s otherwise. Interval and visibility changes recalculate the delay using the last scan's completion time. Changes to filters or HTTP probing refresh the snapshot immediately after any in-flight scan. Scans run on a blocking worker and do not overlap.

The first successful scan establishes the baseline. Each later successful scan compares listeners by protocol, port, and full process identity. A replacement process closes the old listener and opens the new one. Changes to the same listener's metadata, including HTTP or project details, emit `status_changed`. The daemon publishes `port_closed`, `port_opened`, and `status_changed` in that order, together with the snapshot they describe. A failed scan retains the last successful snapshot and reports an error without emitting closure events. A successful scan with changed filters establishes a new baseline so edits do not generate port notifications. Subscribers that miss event batches can read the latest snapshot. Annotations of processes that died, or whose TTL ended, are dropped when the next snapshot is published.

## 5. Contract with projects and agents

Manifest keys, MCP tool names, socket methods and code are in English (decision D1).

### 5.1 The `portinel.json` manifest

At the repository root, versioned in git. [`MANIFEST.md`](MANIFEST.md) is the guide for project authors. The [JSON Schema](../schema/portinel.schema.json) is generated from the Rust types and checked by the workspace tests. Regenerate it with `cargo run --quiet -p portinel-manifest --bin generate-manifest-schema > schema/portinel.schema.json`.

```json
{
  "$schema": "https://raw.githubusercontent.com/ohurtadon/portinel/main/schema/portinel.schema.json",
  "version": 1,
  "project": { "name": "My App" },
  "services": [
    {
      "id": "web",
      "name": "Web",
      "kind": "process",
      "port": 3000,
      "url": "http://localhost:3000",
      "cwd": ".",
      "start": ["npm", "run", "dev"]
    },
    {
      "id": "data",
      "name": "Data stack",
      "kind": "stack",
      "cwd": "infra",
      "start": ["docker", "compose", "up", "-d"],
      "stop": ["docker", "compose", "down"],
      "requires_app": "Docker",
      "components": [
        { "id": "postgres", "name": "Postgres", "port": 5432 },
        { "id": "redis", "name": "Redis", "port": 6379 },
        { "id": "adminer", "name": "Adminer", "port": 8081, "url": "http://localhost:8081" }
      ]
    }
  ],
  "panels": [
    {
      "id": "links",
      "title": "Dev links",
      "source": "tools/portinel/links.json"
    }
  ]
}
```

- `kind`: `process` (a server that keeps running; Portinel launches it and keeps its log) or `stack` (a command that brings something up and exits, with its `stop`).
- The version is `1`. Service IDs and panel IDs are unique in their respective lists. Component IDs are unique within a stack.
- `start` and optional `stop` each begin with an executable followed by its arguments. Portinel launches these arrays directly.
- `cwd` is relative to the repository root and defaults to `.`. Each resolved directory stays inside the repository, including when a path contains parent components or symlinks.
- `url` (of a service or a component) must be `http` or `https`; any other scheme is rejected when the manifest is validated, since an untrusted manifest's links can still be opened.
- Optional `env` (string pairs). Values are shown only in the trust review (section 6), because they can change what runs (`NODE_OPTIONS`, `DYLD_INSERT_LIBRARIES`, `PATH`); they are never shown anywhere else in the interface.
- `requires` lists other service IDs that must be running before Start or Restart. `requires_app` checks for a running macOS app by name or bundle ID (including `Docker` for Docker Desktop) before running a command. Missing requirements are reported in the menu. The user starts the required services and apps.
- A manifest service **claims a port only if the listening process lives inside the repository** (or is a container of its compose project). A 3000 from another repository is never confused with it.
- `panels`: supply either a `blocks` array or a repository-relative `source` file (section 5.3). Portinel checks the source path during validation and resolves it again before reading a generated file.
- Validation reports a field path and, for JSON decoding errors, the line and column. Diagnostics describe invalid inputs without reproducing their values.

The app revisits discovered project roots and previously approved roots while it runs. It refreshes manifests and generated panels every two seconds even if host listeners stay the same. A known project with a manifest stays visible when its last listener stops. An endpoint shows as listening when one host listener belongs to that repository and one manifest endpoint declares its port. For Docker, the Compose working directory must resolve to the same repository. Reads are confined to the repository directory with separate 1 MiB budgets for the manifest and its external panel files. An external panel source is a JSON array of blocks with the same rules as inline blocks.

### 5.2 Live annotations

An agent annotates a port with ephemeral information:

```json
{
  "port": 8080,
  "title": "API with the new search index",
  "blocks": [
    { "type": "kv", "items": [["Branch", "feature/search"], ["Signed in as", "test-user@example.test"]] },
    { "type": "link", "label": "Page under test", "url": "http://localhost:3000/search" }
  ],
  "ttl_seconds": 3600
}
```

- It is bound to the `(pid, start)` identity of the listening process **at the time of annotating**. If the process dies or restarts, the annotation disappears.
- Optional `ttl_seconds` (24 h maximum; without TTL it lives as long as the process).
- The origin is visible: the MCP client's name ("Claude Code", "Codex"). The client reports that name itself, so it tells annotations apart but does not authenticate them: any program running as the user could claim another client's name. A new annotation from the same origin on the same port replaces the previous one.
- Limits: 32 KiB per annotation, 20 annotations per process, 10 writes per second per connection.
- Kept in memory; they do not survive restarting the app (and neither, usually, do the processes).

### 5.3 Blocks

The interface **only renders typed blocks**; no HTML, no Markdown with arbitrary links.

| `type` | Content |
|---|---|
| `text` | Plain-text `text` paragraph (2,000 characters max). |
| `kv` | `items` array of two-string key-value pairs. |
| `table` | `columns` and text `rows` (200 rows max). Each row has one cell per column. |
| `link` | `label` and `url` (`http`/`https`; `localhost` links are highlighted, external ones show their domain). |
| `badge` | Short `text` and a `tone` of `info`, `ok`, `warn` or `error`. |
| `secret` | Display `label` and a hidden `value` that the user can reveal or copy. |

In a table, columns can be declared secret (`"secret_columns": ["PIN"]`).

The app's live view receives opaque handles for secret blocks and protected table cells. Selecting Reveal obtains the value in the app, and closing the menu hides it again.

### 5.4 MCP tools

| Tool | What it does |
|---|---|
| `ports_list` | Listening ports with process, project, service, status and annotations. Filters: `project`, `include_system`. |
| `port_info` | Details of one port: process, command line, folder, container, HTTP probe. |
| `port_free` | Suggests a free port (in a range) and says whether a given one is free. |
| `port_annotate` | Creates or replaces the client's annotation on a port. |
| `port_clear_annotation` | Removes the client's own annotation. |
| `service_list` | The manifest services of a project (by path) and whether they are trusted. |
| `service_start` / `service_stop` / `service_restart` | Only services from a **trusted** manifest whose project the user allowed the CLI and agents to control (section 6). |
| `service_logs` | Last N lines of the log of a service Portinel launched (2,000 max). |

**What an agent can never do**: trust a manifest, allow itself to control a project's services, stop a process that is not a trusted service, run a command that is not in a trusted manifest, read `secret` values.

**Untrusted data in responses**: page titles, log lines, other clients' annotations and manifest names and IDs (`service_list`, and the service a listener belongs to) come from outside; a repository can change its presentation fields without new approval. MCP responses mark them as data (an `untrusted: true` field and a note in the tool description), so the agent does not treat them as instructions.

A Claude Code plugin in `plugins/portinel/`, published through the repository's own marketplace (`.claude-plugin/marketplace.json`), registers `portinel mcp` and ships a skill with usage instructions, so projects do not need per-repository agent instructions. It adds only a server entry and text: no hooks, commands or tools of its own, and nothing that grants trust or runs a manifest command.

`portinel mcp` runs over stdio and translates each tool to the socket method of the same name, keeping one connection and reconnecting when the app restarts. The annotation origin is the client's `clientInfo` title, or its name (with readable names for Claude Code and Codex), cut to 64 characters. Without the app, `ports_list`, `port_info` and `port_free` answer from a direct scan; the other tools return an error saying the app is needed. Results are structured JSON, and refusals are tool errors with a plain message (an untrusted manifest says that only the user can approve it, in the app). Annotation `secret` values reach only the app's Reveal action: socket and MCP responses carry the block's label, and secret table cells are `null`.

## 6. Trust model

The main risk: an agent under prompt injection, or a third-party repository you cloned, adds a malicious `start` command. Rules:

1. **Reading and annotating are free; running requires approval.** A manifest's information is always shown; its "Start" buttons stay disabled until the user trusts it in the app.
2. **Trust is bound to content.** Portinel stores the SHA-256 of the normalized executable part (`id`, `cwd`, `start`, `stop`, `env` and `kind` of each service), together with the canonical repository path. The digest uses a versioned prefix and compact JSON. Services are sorted by ID, environment keys are sorted, argument order is preserved, and working directories are canonicalized and encoded relative to the repository. A change to these executable fields requires approval again. Presentation fields such as names, URLs and panels are outside the digest.
3. **Only the user grants trust**, in the app's interface. The review shows exactly what will run, unmasked: the argument arrays, working directories, kinds and environment names and values of every service. Masking there would let a payload hide behind a sensitive-looking name (`bash -c "--token=$(curl … | sh)"` would read as `--token=[redacted]`). Quotes, backslashes, control characters, whitespace other than the space and invisible or bidirectional formatting characters are escaped, so text cannot disguise an argument. Services whose masked comparison changed since the last approval come first, with the previous version beside them; the rest follow, marked unchanged, so a change limited to masked values is still visible, and the review says when that is the only kind of change. Before recording an approval, the app reads the manifest again and compares the executable hash with the version shown for approval.
4. Trust records live in `~/Library/Application Support/Portinel/trust.json` (`0600`) within a private directory (`0700`). Writes replace the file atomically, and a missing or unreadable approval never grants trust. Any program running as the user can write that file, so each record carries an HMAC-SHA256 over its repository, hash, masked comparison and external-control choice, with a 32-byte key the app creates on first launch and keeps in the user's login Keychain (other programs need the user's permission to read it). A record without a valid MAC is ignored, and without the key the store is unavailable and nothing is trusted. The store keeps only the hash and the masked command comparison required for subsequent reviews: raw argument and environment values are never written to it.
5. Before launching any start or stop command, revalidate the manifest and its working directory and compare the current hash with the repository's trust record. Resolve executable names through the absolute entries of the app's inherited `PATH` (a relative or empty entry would resolve inside the repository and let a file there shadow the approved name) and execute the argument array directly. Restart checks approval again before its start command.

6. **The CLI and agents act only where the user allows it.** Approval covers the manifest, not the code its commands run: a script such as `./scripts/dev.sh`, a `package.json` script or a Compose file can change without a new review. An agent that can edit the repository could change one and then start the service over MCP. So socket requests to start, stop or restart a project's services (the CLI and `portinel mcp`) are refused with `not_allowed` until the user turns on "Allow CLI and Agent Control" for that project in the app: an icon next to the trust shield in the project's title row, blue while on and gray while off. The choice is off by default, is stored in the project's authenticated trust record, carries over when the user approves a new revision, and nothing outside the app's interface can change it. The app's own buttons do not depend on it.

This is the model of `direnv allow` and VS Code's Workspace Trust.

## 7. Launched processes and logs

- Each service command runs in its own process group. A `process` start command stays in the foreground to retain group ownership. Stop runs its optional approved stop command, then sends `SIGTERM` to the owned group and escalates to `SIGKILL` after 5 s.
- A separate Portinel log writer saves output to `~/Library/Logs/Portinel/<project>/<id>.log`. The project directory combines a readable name and a digest of the canonical root so projects with the same name have separate logs. Service IDs with characters unsuitable for filenames use a digest. Logs have a header per launch and rotate at 5 MiB, retaining one previous segment. The viewer shows the most recent 256 KiB.
- Services and their log writers can keep running when Portinel quits. After reopening, Portinel recognizes services by their ports. Confirmed listener stop is available for externally observed processes, including ones from a previous Portinel session.
- Stopping a listener Portinel did not launch requires confirmation in the interface. A fresh scan checks that the selected `(pid, start)` still owns the listening port before `SIGTERM`. Before each signal, Portinel checks the process's identity and user again. After five seconds it sends `SIGKILL` only if the same process still belongs to the current user. This action targets one process and leaves its process group alone. It is available only in the app.
- Shared Docker forwarders can hold ports for multiple containers. The listener stop operation rejects them, including when their engine metadata is unavailable. Container lifecycle actions arrive with trusted services in M3.
- `stack`: the approved `start` and `stop` commands run until they exit. Status comes from matching declared ports (all up → running, some → partial). A stack without port declarations is tracked for the current Portinel session after a successful start.

## 8. Privacy and security

- Nothing leaves the machine: no network except HTTP probing on `127.0.0.1` and the Docker socket.
- The socket only accepts the same user; state files are `0600`/`0700`.
- `env` values and `secret` blocks are never written to logs, nor printed by the CLI without an explicit `--reveal` (the CLI is run by the user; MCP has no such option).
- Service output passes through a local redactor before it reaches the private log files (`0600`, under directories with mode `0700`). The filter covers literal manifest environment values, hidden panel values and recognized sensitive argument values, including when they span reads. The writer checks the current manifest and panel sources after each read, remembers the literals it has seen, and withholds output while it cannot read or validate a required source.
- Command lines may carry secrets (`--token=…`). The core provides an argument list for display and export that masks values for common sensitive names (`token`, `key`, `secret`, `password`, `passwd`, `credential`, `auth`, `authorization`, `cookie`, `dsn`, and `pwd` as part of a longer name such as `MYSQL_PWD`). It matches names case-insensitively, including names such as `api-key` and `clientSecret`, one-word names that end in `password`, `passwd`, `secret` or `token` (`PGPASSWORD`), header-style arguments (`Authorization: Bearer …`), in inline assignments and flags with separate values. It also masks credentials in URLs (`postgres://user:[redacted]@host`, or the whole user part when it has no password). Masking is a heuristic: an option such as MySQL's `-pSECRET` cannot be told apart from an ordinary flag. The interface also truncates command lines. The trust review is the one place that shows commands unmasked (section 6).

## 9. Distribution and platform

- **macOS 14 or later** (decision D3). `MenuBarExtra` and `SMAppService` exist since macOS 13.
- **Outside the Mac App Store**: the App Store sandbox prevents seeing other apps' processes and sending signals. Signed with Developer ID and notarized; installed via DMG and a Homebrew cask from a tap in its own repository (`brew install --cask ohurtadon/tap/portinel`, decision D8). The CLI ships inside the app. Settings links it into `/usr/local/bin`; the cask links it into Homebrew's own `bin` directory, which a graphical app that launches an agent may not have on its `PATH` (the agent guide says to register the absolute path then). Settings only creates, updates or removes a symlink that points at a Portinel helper; it never replaces another file, and when the directory is not writable it shows the `sudo` command to run instead of asking for administrator privileges. The release pipeline, its secrets and how to cut a version are in [`RELEASING.md`](RELEASING.md).
- **Website**: a static site in `site/`, deployed to GitHub Pages by a workflow (decision D7). It follows the app's rule that nothing leaves the machine: system fonts, one tiny script for copy buttons, and no analytics, CDNs or other third-party requests; `scripts/build-site.sh` fails the build if that changes. The manifest JSON Schema is served from it at a versioned path (`schema/v1/`). How it is built and deployed is in [`SITE.md`](SITE.md).
- **Third-party licenses**: `deny.toml` allows only permissive licenses plus MPL-2.0 (used unmodified), and CI runs `cargo deny` so a dependency under any other license fails until the owner decides. `THIRD-PARTY-LICENSES.txt` is generated from `Cargo.lock` by `scripts/third-party-licenses.sh` (cargo-about), CI fails when it is stale, and the release script copies it with `LICENSE-MIT` and `LICENSE-APACHE` into the app's `Contents/Resources`.
- Development requirements: stable Rust (`rustup`) with the macOS targets and full Xcode. The XCFramework script runs the Swift bindings generator from the workspace's locked UniFFI version.
- The core and the CLI are cross-platform from day one (the detection crate covers Linux and Windows); only the interface is macOS-specific.

## 10. Phases

Each phase closes with its tests green and something usable.

### v0 · Core and CLI

- Workspace; `portinel-core` with port, process, project and branch detection, classification and HTTP probing.
- `portinel ls` (table and `--json`), `portinel info <port>`.
- **Done when**: `portinel ls` shows a multi-service project's servers grouped under its repository, and macOS's listeners as system.

### v1 · Menu bar

- `portinel-daemon` (polling loop and events), `portinel-ffi`, SwiftUI app.
- Grouped list, open, copy, reveal in Finder, open terminal, stop with confirmation, Docker, down notification, open at login.
- **Done when**: the menu bar shows every dev server of a real multi-project setup correctly grouped, and stopping one from the app works.

### v2 · Manifest and trust

- `portinel-manifest`, published schema, trust in the interface, start/stop/restart, logs, fixed panels.
- **Done when**: a whole multi-service project can be brought up and down from the menu bar, and changing a command in the manifest asks for trust again.

### v3 · Agents

- JSON-RPC socket, `portinel mcp`, annotations with TTL, every tool in section 5.4.
- **Done when**: from Claude Code, `ports_list` answers, `port_annotate` shows up in the menu bar, `service_start` on an untrusted manifest fails with a clear message, and the annotation disappears when the process is killed.

## 11. Testing

- **Core**: detection sits behind a trait (`PortSource`) with fixtures; classification, grouping by repository and reading `.git/HEAD` with temporary folders. Docker fixtures exercise published address matching, ambiguous bindings and Compose grouping.
- **Manifest**: valid and invalid cases against the schema; the hash changes with commands and not with names; a `cwd` escaping the repository is rejected.
- **Daemon (integration)**: start an HTTP server on a free port → it shows up with its title; annotate it → visible; kill it → annotation dropped; a reused PID does not inherit the annotation; TTL expires.
- **Security**: a socket connection from another user is rejected (simulated peer); MCP exposes neither trust nor `secret` values.
- **App**: view-layer tests with fixed data; the interface has no logic of its own to test.
- CI on GitHub Actions: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` and the Xcode build on macOS (and tests for the core, manifest, CLI, and daemon on Linux).

## 12. Risks

| Risk | Mitigation |
|---|---|
| `sysinfo` cannot read some processes' working directory | Shown without a project. A direct `proc_pidinfo(PROC_PIDVNODEPATHINFO)` call is a possible fallback (not tested). |
| UniFFI with async and subscriptions makes the bridge complex | The FFI exposes an event callback and synchronous actions; the tokio runtime stays on the Rust side. |
| HTTP probing disturbs some server | Can be disabled per port and globally. Starts with `GET /` and follows only same-origin redirects. |
| Scope creep (a full process manager) | Explicitly out of scope: no auto-restart, no supervision, no env profiles in v1. |
| Prompt injection through annotations or titles | Typed blocks, no execution, data marked untrusted in MCP (section 5.4). |

## 13. Decisions

| # | Decision | Status |
|---|---|---|
| D1 | Language of code, contract and docs | **Decided**: English. The interface is localized; Spanish is the first translation. |
| D2 | License | **Decided**: dual MIT / Apache-2.0, as is common in the Rust ecosystem. Crates declare `license = "MIT OR Apache-2.0"`. |
| D3 | Minimum macOS version | **Decided**: macOS 14 (Sonoma). |
| D4 | Repository visibility | **Decided**: public. Changes to `main` go through pull requests only. |
| D5 | Manifest file name | **Decided**: `portinel.json` at the repository root. |
| D6 | UDP in v1? | **Decided**: no; v1 detects listening TCP only. |
| D7 | Website | **Decided**: a static site in `site/` on GitHub Pages, in this repository. **Open (owner)**: whether to buy a custom domain. Decide it before the `$schema` URL goes into public examples, because that URL ends up in other people's manifests and a `github.io` address breaks if the account or repository is renamed. |
| D8 | Homebrew tap | **Decided**: a separate repository, `ohurtadon/homebrew-tap`, with the cask at `Casks/portinel.rb`. This repository keeps the cask template and the generator (`packaging/homebrew/`, `scripts/make-cask.sh`); each release attaches the generated `portinel.rb`, and copying it into the tap is a pull request there. A token that lets a workflow write to the tap is **not** added: that would be a new secret and a new trust boundary, so the owner decides it separately if updating by hand becomes a burden. |
| D9 | Name | **Decided**: Portinel (port + sentinel). The project shipped its first release as Portero, a name an older macOS port viewer (`ctresb/portero`) already used. It was renamed before anyone outside the project used it, so the rename is a clean break with no compatibility layer: the manifest is `portinel.json`, the schema `portinel.schema.json`, the CLI `portinel`, the variables `PORTINEL_*`, the app's data `~/Library/Application Support/Portinel` and the bundle identifier `io.github.ohurtadon.portinel`. The public formats keep version 1 (manifest, `--json` output, socket protocol): none of them carries the product name inside the data, only in file names and paths. Trust granted to manifests under the old name is not carried over: the trust hash domain separator is now `portinel-manifest-trust-v1`, so every hash changes, and the user trusts each manifest again in the app. The README, the site and the cask say the project is built in Rust. |
| D10 | Security audit fixes (December 2026) | **Decided** by the owner: fix every finding of the audit in one public pull request, with no private advisory, since nobody else uses Portinel yet. The trust review shows exact values; socket control of services is a per-project choice, off by default; approvals are authenticated with a Keychain key; masking covers more names and URL credentials; dependency advisories gate releases and run weekly. Approvals made before this change have no MAC and must be granted again. |
