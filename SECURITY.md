# Security policy

Portinel sees the processes on your machine and can start and stop development services, so security reports are very welcome.

## Reporting a vulnerability

Please **do not open a public issue**. Use GitHub's private vulnerability reporting instead: **Security → Report a vulnerability** on this repository.

Include what you found, how to reproduce it, and its impact. You will get an answer as soon as possible; fixes are coordinated before any public disclosure.

## Scope

Of special interest (see section 6 of [`docs/DESIGN.md`](docs/DESIGN.md)):

- Running a command that does not come from a trusted manifest.
- Granting trust without the user acting in the app, including by writing `trust.json` directly.
- A trust review that does not show exactly what will run.
- The CLI or an agent controlling a project's services without the user allowing it in the app.
- Another local user reaching the Portinel socket.
- Secrets (`env` values, `secret` blocks, command-line tokens) leaking into logs, the CLI or MCP responses.
- Annotation content being rendered as anything other than typed blocks.
