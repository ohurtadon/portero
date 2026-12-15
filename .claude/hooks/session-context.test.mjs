import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";
import { format, parseStatus } from "./session-context.mjs";

const PLAN = `# Plan

## Status

| Milestone | Status |
|---|---|
| M0 · Repository bootstrap | Done |
| M1 · Core and CLI | In progress |
| M2 · Menu bar app | Not started |
| M3 · Manifest and trust | Not started |

Update this table.

## How to work
| not | status |
`;

test("parseStatus reads the Status table only", () => {
  assert.deepEqual(parseStatus(PLAN), [
    { name: "M0 · Repository bootstrap", status: "Done" },
    { name: "M1 · Core and CLI", status: "In progress" },
    { name: "M2 · Menu bar app", status: "Not started" },
    { name: "M3 · Manifest and trust", status: "Not started" },
  ]);
  assert.deepEqual(parseStatus("# No status here"), []);
  assert.deepEqual(parseStatus(""), []);
});

test("format: protected main", () => {
  const text = format({ branch: "main", uncommitted: 0, milestones: [] });
  assert.match(text, /Current branch: main, which is protected/);
  assert.doesNotMatch(text, /no open PR/);
});

test("format: working branch with PR, changes and milestones", () => {
  const text = format({
    branch: "feature/x",
    pr: { number: 7, title: "Add x", baseRefName: "main", url: "https://github.com/acme/portinel/pull/7" },
    uncommitted: 3,
    milestones: parseStatus(PLAN),
  });
  assert.match(text, /Current branch: feature\/x\./);
  assert.match(text, /Open PR: #7 "Add x" against main \(https:\/\/github.com\/acme\/portinel\/pull\/7\)\./);
  assert.match(text, /Uncommitted changes: 3 file\(s\)\./);
  assert.match(text, /Milestone in progress \(docs\/PLAN.md\): M1 · Core and CLI\./);
  assert.match(text, /Next milestone not started: M2 · Menu bar app\./);
});

test("format: omits what is unknown", () => {
  const text = format({ branch: "fix/y", uncommitted: 0, milestones: [] });
  assert.equal(text, "Current branch: fix/y.\nThis branch has no PR (or it could not be queried).");
  assert.equal(format({}), "");
  assert.match(format({ commit: "abc1234" }), /Detached HEAD at abc1234/);
});

test("format: everything done", () => {
  const text = format({ branch: "main", milestones: [{ name: "M0", status: "Done" }] });
  assert.match(text, /All milestones in docs\/PLAN.md are done\./);
});

test("CLI never fails, even with broken input or a missing directory", () => {
  const script = new URL("./session-context.mjs", import.meta.url).pathname;
  for (const input of ["not json", JSON.stringify({ cwd: "/nonexistent-dir" }), ""]) {
    const result = spawnSync("node", [script], { input, encoding: "utf8", timeout: 20000 });
    assert.equal(result.status, 0);
  }
});

test("format: merged and closed PRs are reported as such", () => {
  const merged = format({ branch: "chore/x", pr: { number: 5, title: "M0", url: "u", baseRefName: "main", state: "MERGED" } });
  assert.match(merged, /PR #5 "M0" of this branch is already merged/);
  assert.doesNotMatch(merged, /Open PR/);
  const closed = format({ branch: "chore/x", pr: { number: 6, title: "Spike", url: "u", baseRefName: "main", state: "CLOSED" } });
  assert.match(closed, /closed without merging/);
  const open = format({ branch: "chore/x", pr: { number: 7, title: "Core", url: "u", baseRefName: "main", state: "OPEN" } });
  assert.match(open, /Open PR: #7/);
});
