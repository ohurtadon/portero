#!/usr/bin/env node
// SessionStart hook. Adds a few lines of facts to the context: the current branch (noting when it is the
// protected main), the pull request of the branch and its state (open, merged or closed), the number of
// uncommitted changes and the milestone
// status from the "Status" table of docs/PLAN.md. The text states facts, never orders (hook context phrased
// as imperatives can trip prompt-injection defenses). Everything is optional: with no network, no gh or no
// PLAN.md the missing part is omitted, and the hook never fails or takes more than a few seconds.
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

function run(cmd, args, ms = 2500, cwd = undefined) {
  try {
    return execFileSync(cmd, args, { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: ms }).trim();
  } catch {
    return "";
  }
}

// Rows of the first table that follows a "## Status" heading, as { name, status }.
export function parseStatus(markdown) {
  const lines = markdown.split("\n");
  const start = lines.findIndex((l) => /^##\s+Status\s*$/i.test(l));
  if (start < 0) return [];
  const rows = [];
  for (const line of lines.slice(start + 1)) {
    if (/^##\s/.test(line)) break;
    if (!line.trim().startsWith("|")) {
      if (rows.length) break;
      continue;
    }
    const cells = line.trim().replace(/^\||\|$/g, "").split("|").map((c) => c.trim());
    if (cells.length < 2 || /^-+$/.test(cells[0].replace(/[:\s]/g, "")) || /^milestone$/i.test(cells[0])) continue;
    rows.push({ name: cells[0], status: cells[1] });
  }
  return rows;
}

// Context text from data already gathered (kept separate so it can be tested).
export function format({ branch, commit, pr, uncommitted = 0, milestones = [] }) {
  if (!branch && !commit) return "";
  const lines = [];
  if (!branch) lines.push(`Detached HEAD at ${commit}: there is no current branch.`);
  else if (branch === "main") lines.push('Current branch: main, which is protected; changes are made on a working branch and merged through a pull request.');
  else lines.push(`Current branch: ${branch}.`);
  if (pr && pr.state === "MERGED") {
    lines.push(`PR #${pr.number} "${pr.title}" of this branch is already merged (${pr.url}); commits added here would not reach main without a new branch and PR.`);
  } else if (pr && pr.state === "CLOSED") {
    lines.push(`PR #${pr.number} "${pr.title}" of this branch was closed without merging (${pr.url}).`);
  } else if (pr) {
    lines.push(`Open PR: #${pr.number} "${pr.title}" against ${pr.baseRefName} (${pr.url}).`);
  } else if (branch && branch !== "main") {
    lines.push("This branch has no PR (or it could not be queried).");
  }
  if (uncommitted > 0) lines.push(`Uncommitted changes: ${uncommitted} file(s).`);
  const inProgress = milestones.filter((m) => /in progress/i.test(m.status));
  const next = milestones.find((m) => /not started/i.test(m.status));
  if (inProgress.length) lines.push(`Milestone in progress (docs/PLAN.md): ${inProgress.map((m) => m.name).join("; ")}.`);
  if (next) lines.push(`Next milestone not started: ${next.name}.`);
  else if (milestones.length && !inProgress.length) lines.push("All milestones in docs/PLAN.md are done.");
  return lines.join("\n");
}

export function gather(cwd = process.cwd()) {
  const git = (...args) => run("git", ["-C", cwd, ...args]);
  const branch = git("branch", "--show-current");
  const commit = branch ? "" : git("rev-parse", "--short", "HEAD");
  let pr = null;
  if (branch && branch !== "main") {
    const json = run("gh", ["pr", "view", "--json", "number,title,url,baseRefName,state"], 3000, cwd);
    try {
      pr = json ? JSON.parse(json) : null;
    } catch {
      pr = null;
    }
  }
  const uncommitted = git("status", "--porcelain").split("\n").filter(Boolean).length;
  let milestones = [];
  try {
    const top = git("rev-parse", "--show-toplevel") || cwd;
    milestones = parseStatus(readFileSync(join(top, "docs", "PLAN.md"), "utf8"));
  } catch {
    milestones = [];
  }
  return { branch, commit, pr, uncommitted, milestones };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  try {
    let input = "";
    process.stdin.setEncoding("utf8");
    for await (const chunk of process.stdin) input += chunk;
    let cwd = process.cwd();
    try {
      cwd = JSON.parse(input).cwd || cwd;
    } catch {
      // Keep the process cwd.
    }
    const text = format(gather(cwd));
    if (text) console.log(text);
  } catch {
    // Never block the start of a session.
  }
}
