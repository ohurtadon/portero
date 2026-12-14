# portero-core

Port, process and project detection for [Portero](https://github.com/ohurtadon/portero), a macOS menu bar app that shows what is listening on your machine's ports, grouped by project.

- Lists listening TCP ports with the owning process (name, executable, command line, working directory, start time).
- Resolves the Git project and branch of a process, including worktrees.
- Classifies listeners as development, system or without a project.
- Probes `127.0.0.1` over HTTP for a status code and page title (no other network access).
- Masks secrets in command lines before they are shown.

This is the library behind the `portero` command and the app. Its API is not stable yet.

Licensed under either of Apache-2.0 or MIT, at your option.
