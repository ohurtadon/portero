#!/usr/bin/env node
// PreToolUse hook (Bash). Keeps `main` safe from inside Claude Code and prevents two common accidents.
// Blocks (exit code 2, with the correct flow on stderr):
//   - `git commit` on main; `git push` to main (any refspec form, --all, --mirror);
//     force pushes (--force, -f, -uf, "+" refspecs) that do not use --force-with-lease;
//   - `git merge`, `git rebase` and `git reset --hard` while on main;
//   - a `gh pr` create or edit with a --base other than main;
//   - recursive forced `rm` outside build directories;
//   - reading .env or .env.* through the terminal (.env.example is fine).
// Scope: a rule only applies to commands that operate on THIS repository. The directory of each command
// is resolved (leading `cd`, `git -C`, else the session cwd) and `gh --repo owner/name` is compared with
// this repository's remote. When the target cannot be determined, the rule applies.
// A parse error lets the command through with a warning: a hook failure must not stall the work.
// This is a convenience inside Claude Code; the GitHub ruleset on main is the real protection.
import { execFileSync } from "node:child_process";
import { homedir } from "node:os";
import { basename, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const PROTECTED = ["main"];
const READERS = new Set(["cat", "less", "more", "head", "tail", "bat", "nl", "tac", "source", ".", "xxd", "od", "strings", "grep", "rg", "awk", "sed", "cut", "sort", "uniq", "base64"]);
const BUILD_DIRS = /^(target|\.build|build|DerivedData|node_modules)$/;

// Splits a command into segments (at && || ; | & newlines and parentheses outside quotes)
// and each segment into unquoted words.
export function segment(command) {
  const segments = [];
  let words = [];
  let current = "";
  let hasWord = false;
  let quote = null;
  const endWord = () => {
    if (hasWord) words.push(current);
    current = "";
    hasWord = false;
  };
  const endSegment = () => {
    endWord();
    if (words.length) segments.push(words);
    words = [];
  };
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < command.length) current += command[++i];
      else current += c;
      continue;
    }
    if (c === "'" || c === '"') {
      quote = c;
      hasWord = true;
    } else if (c === "\\" && i + 1 < command.length) {
      current += command[++i];
      hasWord = true;
    } else if (c === " " || c === "\t") {
      endWord();
    } else if (c === "\n" || c === ";" || c === "&" || c === "|" || c === "(" || c === ")" || c === "`") {
      endSegment();
    } else {
      current += c;
      hasWord = true;
    }
  }
  endSegment();
  return segments;
}

function run(cmd, args, options = {}) {
  try {
    return execFileSync(cmd, args, { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"], timeout: 8000, ...options }).trim();
  } catch {
    return "";
  }
}

function defaultBranchOf(dir) {
  return run("git", ["-C", dir, "branch", "--show-current"]);
}

function defaultTopOf(dir) {
  return run("git", ["-C", dir, "rev-parse", "--show-toplevel"]);
}

// "owner/name" (lower-cased) from a GitHub remote URL or a `--repo` value; "" if it cannot be read.
export function repoSlug(value) {
  const m = /([^/:\s]+)\/([^/:\s]+?)(?:\.git)?\/?$/.exec(value.trim());
  return m ? `${m[1]}/${m[2]}`.toLowerCase() : "";
}

function defaultRepoOf(dir) {
  return repoSlug(run("git", ["-C", dir, "remote", "get-url", "origin"]));
}

const flow = (branch) =>
  `Work on a branch (feature/…, fix/…, docs/…, chore/…) created from an up-to-date main (git switch main && git pull && git switch -c <type>/<topic>), commit there and open the PR against main. You are on "${branch}".`;

// `where` = { dir, unknown }: the directory a command runs in, and whether that is only a guess.
function inScope(where, ctx) {
  if (where.unknown) return true;
  const top = ctx.topOf(where.dir);
  if (!top || !ctx.projectTop) return true;
  return top === ctx.projectTop;
}

function evalGit(args, where, ctx) {
  let dir = where.dir;
  let unknown = where.unknown;
  // Global git options: -C <path>, -c k=v, and the ones without a value.
  let i = 0;
  while (i < args.length && args[i].startsWith("-")) {
    if (args[i] === "-C" && args[i + 1]) {
      dir = resolve(dir, args[i + 1]);
      i += 2;
    } else if (args[i] === "-c" || args[i] === "--namespace") {
      i += 2;
    } else if (args[i] === "--git-dir" || args[i] === "--work-tree") {
      unknown = true;
      i += 2;
    } else {
      if (args[i].startsWith("--git-dir=") || args[i].startsWith("--work-tree=")) unknown = true;
      i += 1;
    }
  }
  const sub = args[i];
  const rest = args.slice(i + 1);
  if (!inScope({ dir, unknown }, ctx)) return null;
  const branch = ctx.branchOf(dir);

  if (sub === "commit" && PROTECTED.includes(branch)) {
    return `Do not commit directly to "${branch}". ${flow(branch)}`;
  }
  if (sub === "push") {
    if (rest.includes("--all") || rest.includes("--mirror")) {
      return "Do not use --all or --mirror: they push main too. Push only your working branch (git push -u origin <branch>).";
    }
    const positional = rest.filter((a) => !a.startsWith("-"));
    const refspecs = positional.slice(1); // the first one is the remote
    const targets = (refspecs.length ? refspecs : [branch]).map((r) => {
      const dest = r.includes(":") ? r.split(":").pop() : r;
      const clean = dest.replace(/^\+/, "").replace(/^refs\/heads\//, "");
      return clean === "HEAD" ? branch : clean;
    });
    const plus = refspecs.some((r) => r.startsWith("+"));
    const hasLease = rest.some((a) => a.startsWith("--force-with-lease"));
    const plainForce = rest.some((a) => a === "--force" || /^-[a-zA-Z]*f[a-zA-Z]*$/.test(a));
    const protectedTarget = targets.find((d) => PROTECTED.includes(d));
    if (protectedTarget) {
      return `Do not push to "${protectedTarget}"${plainForce || plus ? " (least of all forced)" : ""}. Push your working branch (git push -u origin <branch>) and open a PR against main.`;
    }
    if (plainForce || (plus && !hasLease)) {
      return "Do not force-push without --force-with-lease (it overwrites remote history unchecked). Use git push --force-with-lease origin <branch>.";
    }
  }
  if (branch === "main" && (sub === "merge" || sub === "rebase" || (sub === "reset" && rest.includes("--hard")))) {
    return `Do not run git ${sub}${sub === "reset" ? " --hard" : ""} while on "main". Switch to a working branch first (git switch -c <type>/<topic>).`;
  }
  return null;
}

function evalGh(args, where, ctx) {
  const [area, action, ...rest] = args;
  const value = (...names) => {
    for (let k = 0; k < rest.length; k++) {
      for (const n of names) {
        if (rest[k] === n) return rest[k + 1];
        if (rest[k].startsWith(`${n}=`)) return rest[k].slice(n.length + 1);
      }
    }
    return undefined;
  };
  const repo = value("--repo", "-R");
  if (repo !== undefined) {
    // Another GitHub repository is out of scope; if this one's name is unknown, the rule applies.
    const slug = repoSlug(repo);
    if (ctx.projectRepo && slug && slug !== ctx.projectRepo) return null;
  } else if (!inScope(where, ctx)) {
    return null;
  }
  if (area === "pr" && (action === "create" || action === "edit")) {
    const base = value("--base", "-B");
    if (base !== undefined && base !== "main") {
      return `Pull requests target main. Use --base main (or omit --base). Got "${base}".`;
    }
  }
  return null;
}

function evalRm(args) {
  let recursive = false;
  let force = false;
  const paths = [];
  for (const a of args) {
    if (a === "--recursive") recursive = true;
    else if (a === "--force") force = true;
    else if (/^-[a-zA-Z]+$/.test(a)) {
      if (/[rR]/.test(a)) recursive = true;
      if (a.includes("f")) force = true;
    } else if (!a.startsWith("-")) paths.push(a);
  }
  if (!(recursive && force)) return null;
  const safe = paths.length > 0 && paths.every((p) => BUILD_DIRS.test(basename(p.replace(/\/+$/, ""))));
  if (safe) return null;
  return "Do not use recursive forced rm outside build directories (target, .build, build, DerivedData, node_modules). Remove specific files with plain rm, or ask the owner.";
}

function evalRead(cmd, args) {
  if (!READERS.has(cmd)) return null;
  const secret = args.find((a) => !a.startsWith("-") && /^\.env(\..+)?$/.test(basename(a)) && !/\.example$/.test(a));
  if (secret) return `Do not read secrets through the terminal ("${secret}"). To see which variables exist, read .env.example.`;
  return null;
}

function cached(fn) {
  const memo = new Map();
  return (key) => {
    if (!memo.has(key)) memo.set(key, fn(key));
    return memo.get(key);
  };
}

// Returns the block message, or null when the command may run.
// Options (all injectable for tests): cwd, branchOf(dir), topOf(dir), projectTop, projectRepo.
export function evaluate(command, options = {}) {
  const cwd = resolve(options.cwd ?? process.cwd());
  const topOf = options.topOf ?? cached(defaultTopOf);
  const projectTop = options.projectTop !== undefined ? options.projectTop : topOf(resolve(process.env.CLAUDE_PROJECT_DIR || cwd));
  const ctx = {
    branchOf: options.branchOf ?? defaultBranchOf,
    topOf,
    projectTop,
    projectRepo: options.projectRepo !== undefined ? options.projectRepo : defaultRepoOf(projectTop || cwd),
  };
  let where = { dir: cwd, unknown: false };
  for (const words of segment(command)) {
    // Drop env assignments and wrappers that do not change the command.
    const p = words.slice();
    while (p.length && (/^[A-Za-z_][A-Za-z0-9_]*=/.test(p[0]) || ["sudo", "command", "exec", "time", "nohup"].includes(p[0]))) p.shift();
    if (!p.length) continue;
    const [cmd, ...args] = p;
    let block = null;
    if (cmd === "cd") {
      const target = args.find((a) => !a.startsWith("-"));
      if (!target || target === "-" || /[$`*?]/.test(target)) where = { dir: where.dir, unknown: true };
      else where = { dir: resolve(where.dir, target === "~" || target.startsWith("~/") ? target.replace(/^~/, homedir()) : target), unknown: where.unknown };
      continue;
    }
    if (["bash", "sh", "zsh"].includes(cmd)) {
      const k = args.findIndex((a) => /^-[a-z]*c$/.test(a));
      if (k >= 0 && args[k + 1]) block = evaluate(args[k + 1], { ...options, cwd: where.dir, projectTop: ctx.projectTop, projectRepo: ctx.projectRepo, topOf });
    } else if (cmd === "git") block = evalGit(args, where, ctx);
    else if (cmd === "gh") block = evalGh(args, where, ctx);
    else if (cmd === "rm") block = evalRm(args);
    else block = evalRead(cmd, args);
    if (block) return block;
  }
  return null;
}

async function main() {
  let input = "";
  for await (const chunk of process.stdin) input += chunk;
  try {
    const data = JSON.parse(input);
    const command = data?.tool_input?.command;
    if (typeof command !== "string") return;
    const message = evaluate(command, { cwd: data.cwd });
    if (message) {
      console.error(`Blocked by .claude/hooks/guard-git.mjs. ${message}`);
      process.exit(2);
    }
  } catch (error) {
    console.error(`guard-git: could not analyze the command (${error.message}); letting it through.`);
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) await main();
