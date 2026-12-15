import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { evaluate, repoSlug, segment, switchedBranch, unwrap } from "./guard-git.mjs";

// Simulated world: this project is "/repo" (GitHub: acme/portinel); "/other" is a different repository.
const topOf = (dir) => (dir === "/repo" || dir.startsWith("/repo/") ? "/repo" : dir === "/other" || dir.startsWith("/other/") ? "/other" : "");
const with_ = (branch) => ({
  cwd: "/repo",
  branchOf: (dir) => (topOf(dir) === "/other" ? "main" : branch),
  topOf,
  projectTop: "/repo",
  projectRepo: "acme/portinel",
});

const blocks = (command, branch = "feature/x") => assert.ok(evaluate(command, with_(branch)), `should block: ${command} (${branch})`);
const allows = (command, branch = "feature/x") => assert.equal(evaluate(command, with_(branch)), null, `should allow: ${command} (${branch})`);

test("commit is blocked only on main", () => {
  blocks("git commit -m x", "main");
  blocks("git commit -am x", "main");
  blocks("git commit --amend", "main");
  blocks("git add . && git commit -m x", "main");
  allows("git commit -m x", "docs/english");
  allows("git commit -m x", "chore/harness");
});

test("the commit message is not a command", () => {
  allows('git commit -m "git push origin main"', "chore/x");
  allows('git log --grep="commit"', "main");
  allows('echo "git push origin main"', "main");
  allows("git status", "main");
});

test("push to main: explicit, implicit, forced", () => {
  blocks("git push origin main");
  blocks("git push origin HEAD:main");
  blocks("git push origin HEAD:refs/heads/main");
  blocks("git push origin feature/x:main");
  blocks("git push origin :main");
  blocks("git push origin --delete main");
  blocks("git push", "main");
  blocks("git push origin", "main");
  blocks("git push origin HEAD", "main");
  blocks("git push --force origin main");
  blocks("git push -f origin feature/x:main");
  blocks("git push origin +main");
  blocks("git push --all");
  blocks("git push --mirror origin");
  allows("git push -u origin feature/harness", "feature/harness");
  allows("git push", "feature/harness");
  allows("git push origin HEAD", "feature/harness");
  allows("git push --force-with-lease origin feature/harness", "feature/harness");
  allows("git push origin chore/main-menu");
});

test("force push to a working branch is blocked unless --force-with-lease", () => {
  blocks("git push --force origin chore/x");
  blocks("git push -u --force origin feature/demo");
  blocks("git push origin feature/demo --force");
  blocks("git push -f");
  blocks("git push -uf origin chore/x");
  blocks("git push -fu origin chore/x");
  blocks("git push origin +chore/x");
  blocks("git push origin +HEAD:chore/x");
  blocks("git push --force --force-with-lease origin chore/x");
  allows("git push -u --force-with-lease origin feature/demo");
  allows("git push --force-with-lease=chore/x:abc123 origin chore/x");
  allows("git push --force-with-lease --force-if-includes origin chore/x");
  allows("git push --force-with-lease origin +chore/x");
});

test("merge, rebase and reset --hard are blocked only on main", () => {
  blocks("git merge feature/x", "main");
  blocks("git rebase origin/main", "main");
  blocks("git reset --hard HEAD~1", "main");
  allows("git merge main", "chore/x");
  allows("git rebase origin/main", "chore/x");
  allows("git reset --hard HEAD~1", "chore/x");
  allows("git reset --soft HEAD~1", "main");
  allows("git pull", "main");
});

test("gh pr create and edit must target main", () => {
  allows("gh pr create --title x");
  allows("gh pr create --base main --title x");
  allows("gh pr create -B main");
  allows("gh pr create --base=main");
  blocks("gh pr create --base develop --title x");
  blocks("gh pr create -B release");
  blocks("gh pr create --base=release");
  blocks("gh pr edit 3 --base release");
  allows("gh pr edit 3 --title new");
  allows("gh pr view 3");
  allows("gh pr merge 3 --squash");
});

test("scope: commands for another repository are not enforced", () => {
  // Session is in this repo, but the command targets /other (which is on main).
  blocks("git commit -m x", "main");
  allows("cd /other && git commit -m x", "main");
  allows("cd /other; git push origin main", "main");
  allows("cd /other/sub && git commit -m x", "main");
  allows("git -C /other commit -m x", "main");
  allows("git -C /other push origin main", "main");
  blocks("git -C /repo commit -m x", "main");
  blocks("git -C /repo/sub commit -m x", "main");
  blocks("cd /other; cd /repo && git commit -m x", "main");
  blocks("cd /other && git -C /repo commit -m x", "main");
  allows('bash -c "cd /other && git commit -m x"', "main");
  blocks('bash -c "git commit -m x"', "main");
});

test("scope: relative -C and cd resolve against the current directory", () => {
  const options = { ...with_("main"), cwd: "/repo/sub" };
  assert.ok(evaluate("git -C .. commit -m x", options));
  assert.equal(evaluate("git -C ../../other commit -m x", options), null);
  assert.equal(evaluate("cd ../../other && git commit -m x", options), null);
  assert.ok(evaluate("cd .. && git commit -m x", options));
});

test("scope: when the directory cannot be determined, the rule applies", () => {
  blocks("cd $SOME_DIR && git commit -m x", "main");
  blocks("cd - && git commit -m x", "main");
  blocks("git --git-dir=/other/.git commit -m x", "main");
  blocks("git --git-dir /other/.git commit -m x", "main");
  // A directory that is not inside any known repository is treated as unknown.
  blocks("git -C /nowhere commit -m x", "main");
  const noProject = { ...with_("main"), projectTop: "" };
  assert.ok(evaluate("cd /other && git commit -m x", noProject));
});

test("scope: gh --repo", () => {
  blocks("gh pr create --repo acme/portinel --base release");
  blocks("gh pr create -R acme/portinel --base release");
  blocks("gh pr create --repo=ACME/Portinel --base release");
  blocks("gh pr create --repo https://github.com/acme/portinel --base release");
  allows("gh pr create --repo someone/else --base release");
  allows("gh pr create -R someone/else --base release");
  allows("gh pr create --repo=someone/else --base release");
  // No --repo: the directory decides.
  allows("cd /other && gh pr create --base release");
  blocks("gh pr create --base release");
  // This repository's name unknown: enforce.
  const unknownRepo = { ...with_("feature/x"), projectRepo: "" };
  assert.ok(evaluate("gh pr create --repo someone/else --base release", unknownRepo));
});

test("repoSlug reads GitHub remotes", () => {
  assert.equal(repoSlug("https://github.com/Acme/Portinel.git"), "acme/portinel");
  assert.equal(repoSlug("git@github.com:acme/portinel.git"), "acme/portinel");
  assert.equal(repoSlug("ssh://git@github.com/acme/portinel"), "acme/portinel");
  assert.equal(repoSlug("acme/portinel"), "acme/portinel");
  assert.equal(repoSlug(""), "");
});

test("recursive forced rm", () => {
  blocks("rm -rf src");
  blocks("rm -fr src");
  blocks("rm -r -f src");
  blocks("rm --recursive --force src");
  blocks("rm -Rf /");
  blocks("rm -rf target src");
  allows("rm -rf target");
  allows("rm -rf crates/portinel-core/target");
  allows("rm -rf .build build DerivedData node_modules");
  allows("rm -rf app/build/");
  allows("rm file.txt");
  allows("rm -f file.txt");
  allows("rm -r folder-not-forced");
});

test("reading secrets through the terminal", () => {
  blocks("cat .env");
  blocks("cat app/.env.local");
  blocks("head -5 .env.production");
  blocks("source .env");
  blocks("grep KEY .env");
  allows("cat .env.example");
  allows("git add .env.example");
  allows("echo .env");
  allows("cat README.md");
});

test("bash -c and chained commands", () => {
  blocks('bash -c "git commit -m x"', "main");
  blocks("FOO=1 git commit -m x", "main");
  blocks("sudo git push origin main");
  blocks("cargo test | tee x; git push origin main");
  allows('bash -c "cargo fmt --check"', "main");
});

test("segment respects quotes", () => {
  assert.deepEqual(segment('git commit -m "a && b" && git push'), [["git", "commit", "-m", "a && b"], ["git", "push"]]);
  assert.deepEqual(segment("echo 'x;y'; ls"), [["echo", "x;y"], ["ls"]]);
  assert.deepEqual(segment('echo "say \\"hi\\""'), [["echo", 'say "hi"']]);
  assert.deepEqual(segment("git push origin\\ main"), [["git", "push", "origin main"]]);
});

test("CLI: exit 2 with a message, 0 when allowed; broken JSON does not block", () => {
  const script = new URL("./guard-git.mjs", import.meta.url).pathname;
  // A real throwaway repository, so the hook reads the branch from git like it does in a session.
  const repo = mkdtempSync(join(tmpdir(), "guard-git-"));
  const git = (...args) => spawnSync("git", ["-C", repo, ...args], { encoding: "utf8" });
  git("init", "-q", "-b", "main");
  const run = (input) =>
    spawnSync("node", [script], { input, encoding: "utf8", env: { ...process.env, CLAUDE_PROJECT_DIR: repo } });
  const commit = JSON.stringify({ tool_input: { command: "git commit -m x" }, cwd: repo });
  try {
    const bad = run(commit);
    assert.equal(bad.status, 2);
    assert.match(bad.stderr, /Do not commit directly to "main"/);
    git("switch", "-q", "-c", "chore/x");
    const good = run(commit);
    assert.equal(good.status, 0);
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
  const noCommand = run(JSON.stringify({ tool_input: {} }));
  assert.equal(noCommand.status, 0);
  const broken = run("not json");
  assert.equal(broken.status, 0);
  assert.match(broken.stderr, /letting it through/);
});

test("heredoc bodies are data, not commands", () => {
  allows("gh issue create --title x --body-file - <<'EOF'\nDo not cat .env here.\ngit push origin main\nEOF", "main");
  allows('cat > notes.md <<"EOF"\nrm -rf /\nEOF', "feature/x");
  allows("cat <<-EOF\n\tgit commit -m x\n\tEOF\ngit status", "main");
  allows("cat <<EOF\none\nEOF\ncat <<EOF2\ngit push origin main\nEOF2", "feature/x");
  // What follows the heredoc is still analyzed.
  blocks("cat <<EOF > note.txt\nhello\nEOF\ngit commit -m x", "main");
  blocks("cat <<'EOF' && git push origin main\nbody\nEOF");
  // A here-string is not a heredoc.
  assert.deepEqual(segment("grep x <<< hello"), [["grep", "x", "<<<", "hello"]]);
  assert.deepEqual(segment("cat <<EOF\nline\nEOF"), [["cat"]]);
  assert.deepEqual(segment("cat<.env >out.txt"), [["cat", "<", ".env", ">", "out.txt"]]);
});

test("the branch is tracked across the segments of one command", () => {
  allows("git switch -c feature/x && git commit -m x", "main");
  allows("git checkout -b fix/y && git commit -am y", "main");
  allows("git switch --create=docs/z && git commit -m z", "main");
  blocks("git switch main && git commit -m x", "feature/x");
  blocks("git checkout main; git merge feature/x", "feature/x");
  blocks("git switch -c feature/x && git switch main && git commit -m x", "main");
  // Another repository's switch does not change this one's branch.
  blocks("git -C /other switch -c feature/x && git commit -m x", "main");
  allows("git checkout -- src/lib.rs && git commit -m x", "feature/x");
});

test("switchedBranch reads switch and checkout", () => {
  assert.equal(switchedBranch("switch", ["-c", "feature/x"]), "feature/x");
  assert.equal(switchedBranch("switch", ["main"]), "main");
  assert.equal(switchedBranch("switch", ["-"]), "");
  assert.equal(switchedBranch("switch", ["--detach", "v1.0"]), "(detached HEAD)");
  assert.equal(switchedBranch("checkout", ["-b", "fix/y", "origin/main"]), "fix/y");
  assert.equal(switchedBranch("checkout", ["main"]), "main");
  assert.equal(switchedBranch("checkout", ["--", "file.rs"]), null);
  assert.equal(switchedBranch("commit", ["-m", "x"]), null);
});

test("wrappers and their options are unwrapped", () => {
  blocks("env git push origin main");
  blocks("env -i PATH=/usr/bin git push origin main");
  blocks("env -u HOME git push origin main");
  blocks("nice -n 10 git push origin main");
  blocks("timeout 30 git push origin main");
  blocks("timeout -s KILL 5m git push origin main");
  blocks("sudo -u someone git push origin main");
  blocks("nohup time git push origin main");
  blocks("echo x | xargs -n 1 git push origin main");
  blocks("FOO=1 env BAR=2 nice git commit -m x", "main");
  assert.deepEqual(unwrap(["timeout", "-k", "5", "10s", "git", "status"]), ["git", "status"]);
  assert.deepEqual(unwrap(["env"]), []);
});

test("secrets: patterns are not files, redirections are", () => {
  allows('grep -rn ".env" docs/');
  allows("rg -n '\\.env' .");
  allows("sed -n 's/.env/x/p' README.md");
  allows("awk '/.env/' notes.txt");
  allows("cat .env.example");
  blocks("grep KEY .env");
  blocks("grep -e KEY .env.local");
  blocks("sed -n 1p .env");
  blocks("cat<.env");
  blocks("wc -l < .env");
  blocks("cat .env.sample");
  blocks("cat .env.template");
});

test("output redirections and here-strings are not reads", () => {
  allows("echo KEY=x > .env.example");
  allows("cat notes.txt > .env.local");
  allows("grep x <<< .env");
});

test("review: checkout of a file is not a branch switch", () => {
  blocks("git checkout README.md && git commit -m x", "main");
  blocks("git checkout src/lib.rs; git commit -m x", "main");
  blocks("git checkout feature/x && git commit -m x", "main"); // cannot tell a branch from a file: stay safe
  blocks("git checkout main && git commit -m x", "feature/x");
  assert.equal(switchedBranch("checkout", ["README.md"]), null);
});

test("review: heredocs that a shell reads are analyzed", () => {
  blocks("bash <<EOF\ngit push origin main\nEOF");
  blocks("cat <<'EOF' | bash\ngit push origin main\nEOF");
  blocks("sh -s <<EOF\ncat .env\nEOF");
  blocks("env FOO=1 zsh <<EOF\ngit commit -m x\nEOF", "main");
  allows("bash -c 'git status' <<EOF\ngit push origin main\nEOF");
  allows("cat <<EOF > script.sh\ngit push origin main\nEOF");
});

test("review: a branch switch only carries over an && chain", () => {
  blocks("git switch -c x; git commit -m x", "main");
  blocks("git switch -c x || git commit -m x", "main");
  blocks("(git switch -c x); git commit -m x", "main");
  blocks("git switch -c x\ngit commit -m x", "main");
  allows("git switch -c x && git add . && git commit -m x", "main");
  // Unknown targets are guarded like main; a detached HEAD is not main.
  blocks("git switch - && git commit -m x", "feature/x");
  allows("git switch --detach v1 && git commit -m x", "main");
  assert.deepEqual(segment("a && b; c || d | e").map((w) => w.before), ["", "&&", ";", "||", "|"]);
});
