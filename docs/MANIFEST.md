# The `portinel.json` guide

A `portinel.json` at the root of a Git repository tells Portinel what the project runs: its services, their ports and links, how to start and stop them, and panels of extra information. Portinel shows it in the menu bar under the project, and agents see it through `portinel mcp` ([agent integration](AGENTS_INTEGRATION.md)).

Commit it with the project. Reading it is always safe; **nothing in it runs until you trust it in the Portinel app**.

## A first manifest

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
      "start": ["npm", "run", "dev"]
    }
  ]
}
```

The `$schema` line gives editors completion and validation. The [JSON Schema](../schema/portinel.schema.json) is the reference for every field.

## Services

| Field | Required | Meaning |
|---|---|---|
| `id` | yes | Unique ID within the manifest; agents and the CLI use it (`portinel start web`). |
| `name` | yes | Name shown in the menu. |
| `kind` | yes | `process` or `stack` (below). |
| `start` | yes | The command, as an array: executable first, then each argument. |
| `stop` | no | Command that stops it. |
| `cwd` | no | Working directory, relative to the repository root (default `.`). It must stay inside the repository. |
| `port` | no | Port the service listens on. |
| `url` | no | Link to open (`http` or `https` only). |
| `env` | no | Extra environment variables. Their values are shown only in the trust review, where the user approves exactly what will run, and are never written to logs. |
| `requires` | no | IDs of services that must be running before this one starts. |
| `requires_app` | no | A macOS app (name or bundle ID, such as `Docker`) that must be running. |
| `components` | no | For stacks: the parts it brings up, each with `id`, `name`, `port` and an optional `url`. |

### `process` and `stack`

- A **`process`** is a server that keeps running in the foreground (`npm run dev`, `cargo run`). Portinel launches it in its own process group, keeps its log, and stops it with `SIGTERM` (then `SIGKILL` after 5 seconds) or with its `stop` command.
- A **`stack`** is a command that brings something up and exits (`docker compose up -d`). Give it a `stop` command; its status comes from its components' ports: all listening means running, some means partial.

```json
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
    { "id": "adminer", "name": "Adminer", "port": 8081, "url": "http://localhost:8081" }
  ]
}
```

### Commands are arrays, never shell strings

`start` and `stop` run directly, without a shell: there are no pipes, `&&`, globbing or variable expansion. When you need them, put them in a script in the repository and run the script:

```json
"start": ["./scripts/dev.sh"]
```

The executable is looked up in the `PATH` the Portinel app inherited, which on macOS is shorter than your terminal's. If a tool lives in a version manager or Homebrew, use a script that sets it up, or an absolute path.

### Ports belong to their repository

A service claims a port only when the listening process runs inside the repository (or is a container of its Compose project). A server on 3000 from another checkout is never mistaken for yours.

## Panels

Panels add information under the project in the menu: links, test accounts, notes. Give either inline `blocks` or a `source` file in the repository with a JSON array of blocks (useful when a script generates it):

```json
"panels": [
  {
    "id": "accounts",
    "title": "Test accounts",
    "blocks": [
      {
        "type": "table",
        "columns": ["User", "Password"],
        "rows": [["test-user@example.test", "…"]],
        "secret_columns": ["Password"]
      }
    ]
  },
  { "id": "links", "title": "Dev links", "source": "tools/portinel/links.json" }
]
```

Portinel rereads manifests and panel sources every two seconds.

### Blocks

The app renders typed blocks only, as native text: no HTML and no Markdown.

| `type` | Fields |
|---|---|
| `text` | `text`: a plain paragraph (2,000 characters at most). |
| `kv` | `items`: an array of `[key, value]` pairs. |
| `table` | `columns` and `rows` (one cell per column, 200 rows at most); optional `secret_columns`. |
| `link` | `label` and `url` (`http` or `https`). |
| `badge` | `text` and `tone`: `info`, `ok`, `warn` or `error`. |
| `secret` | `label` and `value`; the value stays hidden until you select Reveal. |

Agents use the same blocks in [annotations](AGENTS_INTEGRATION.md#annotations).

## Trust

The first time Portinel sees a manifest, its Start buttons are disabled. Open the menu, select **Review Trust** on the project, and check the commands, working directories and environment variables. Everything appears exactly as it will run, with nothing masked and invisible characters escaped, so a command cannot hide behind a value that looks like a token. Approving records a digest of the executable fields (`id`, `kind`, `cwd`, `start`, `stop` and `env` of each service) for that repository.

If any of those fields change, for example after a pull or when an agent edits the file, the project goes back to needing review. Names, URLs, ports and panels can change freely.

Only you can grant trust, in the app. The CLI, the socket and MCP can read the manifest, but have no way to approve one.

Trust covers the manifest, not the code its commands call: a script such as `./scripts/dev.sh` or a `package.json` script can change without a new review. That is why the `portinel` CLI and agents (MCP) cannot start, stop or restart a project's services until you turn on **Allow CLI and Agent Control**: the radio-waves icon next to the trust shield at the right of the project's title row in the menu. It is blue while on and gray while off. Turn it on for projects whose scripts you are happy for an agent to run. It stays on when you approve a new revision of the manifest, and only you can change it, in the app.

## Checking a manifest

The menu shows validation errors with the field path and, for JSON syntax errors, the line and column. `portinel ls` and `ports_list` show which listeners match a declared service.
