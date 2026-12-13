#!/usr/bin/env node
// PreToolUse hook (Bash). Keeps `main` safe from inside Claude Code and prevents two common accidents.
// Blocks (exit code 2, with the correct flow on stderr):
//   - `git commit` on main; `git push` to main (any refspec form, --all, --mirror);
//     force pushes (--force, -f, -uf, "+" refspecs) that do not use --force-with-lease;
//   - `git merge`, `git rebase` and `git reset --hard` while on main;
//   - a `gh pr` create or edit with a --base other than main;
//   - recursive forced `rm` outside build directories;
//   - reading .env or .env.* through the terminal. Only .env.example is allowed: .env.sample,
//     .env.template and the like are treated as secrets, because people put real values in them.
// Scope: a rule only applies to commands that operate on THIS repository. The directory of each command
// is resolved (leading `cd`, `git -C`, else the session cwd) and `gh --repo owner/name` is compared with
// this repository's remote. When the target cannot be determined, the rule applies.
// The branch is tracked across the segments of one command: `git switch -c x && git commit` commits on x,
// but after `;`, `||`, a pipe or a subshell the old branch still applies (the switch may have failed).
// Heredoc bodies are data and are not analyzed, unless a shell reads them (`bash <<EOF`, `… | sh`).
// Failure modes: input that is not valid JSON lets the command through with a warning (a malformed event
// must not stall the work). A crash or a timeout of this script blocks the command, because settings.json
// registers it with "onFailure": "block" (Claude Code 2.1.295 or later; older versions ignore the key).
// This is a convenience inside Claude Code; the GitHub ruleset on main is the real protection.
import { execFileSync } from "node:child_process";
import { homedir } from "node:os";
import { basename, resolve } from "node:path";
import { pathToFileURL } from "node:url";

const PROTECTED = ["main"];
// The branch after a switch whose target cannot be told (`git switch -`): guarded like a protected one.
const UNKNOWN = "(unknown branch)";
const isProtected = (branch) => PROTECTED.includes(branch) || branch === UNKNOWN;
// Interpreters that run what they read on stdin when called without -c.
const SHELLS = new Set(["bash", "sh", "zsh", "dash", "ksh"]);
const READERS = new Set(["cat", "less", "more", "head", "tail", "bat", "nl", "tac", "source", ".", "xxd", "od", "strings", "grep", "rg", "awk", "sed", "cut", "sort", "uniq", "base64"]);
const BUILD_DIRS = /^(target|\.build|build|DerivedData|node_modules)$/;

// Splits a command into segments (at && || ; | & newlines and parentheses outside quotes)
// and each segment into unquoted words. Each segment carries `before`: the operator that joined it to the
// previous one ("&&", "||", ";", "|", "\n", "(", ")"…, "" for the first). Heredoc bodies (`<<EOF` … `EOF`,
// `<<-EOF`, quoted delimiters) are skipped, since their text is input for a command; with
// `keepHeredocs` they are analyzed as commands instead (for input that a shell will run).
export function segment(command, { keepHeredocs = false } = {}) {
  const segments = [];
  let words = [];
  let op = "";
  let current = "";
  let hasWord = false;
  let quote = null;
  const heredocs = []; // pending { delimiter, stripTabs } waiting for the next newline
  const endWord = () => {
    if (hasWord) words.push(current);
    current = "";
    hasWord = false;
  };
  const endSegment = () => {
    endWord();
    if (words.length) {
      Object.defineProperty(words, "before", { value: op, enumerable: false });
      segments.push(words);
      op = "";
    }
    words = [];
  };
  // Reads a heredoc delimiter starting at `j` (after `<<` or `<<-`); returns [delimiter, next index].
  const readDelimiter = (j) => {
    while (command[j] === " " || command[j] === "\t") j++;
    let delimiter = "";
    while (j < command.length && !/[\s;&|()<>]/.test(command[j])) {
      const c = command[j];
      if (c === "'" || c === '"') {
        const close = command.indexOf(c, j + 1);
        if (close < 0) break;
        delimiter += command.slice(j + 1, close);
        j = close + 1;
      } else if (c === "\\" && j + 1 < command.length) {
        delimiter += command[j + 1];
        j += 2;
      } else {
        delimiter += c;
        j++;
      }
    }
    return [delimiter, j];
  };
  // Skips the bodies of the pending heredocs, starting at the line after index `i`; returns the index
  // of the newline that ends the last delimiter line (or the end of the command).
  const skipBodies = (i) => {
    let pos = i + 1;
    while (heredocs.length) {
      const { delimiter, stripTabs } = heredocs.shift();
      for (;;) {
        if (pos >= command.length) return command.length;
        const nl = command.indexOf("\n", pos);
        const end = nl < 0 ? command.length : nl;
        let line = command.slice(pos, end);
        if (stripTabs) line = line.replace(/^\t+/, "");
        pos = end + 1;
        if (line === delimiter) break;
      }
    }
    return pos - 1;
  };
  for (let i = 0; i < command.length; i++) {
    const c = command[i];
    if (quote) {
      if (c === quote) quote = null;
      else if (c === "\\" && quote === '"' && i + 1 < command.length) current += command[++i];
      else current += c;
      continue;
    }
    if (c === "<" && command[i + 1] === "<" && command[i + 2] !== "<" && command[i - 1] !== "<") {
      endWord();
      let j = i + 2;
      const stripTabs = command[j] === "-";
      if (stripTabs) j++;
      const [delimiter, next] = readDelimiter(j);
      if (delimiter && !keepHeredocs) heredocs.push({ delimiter, stripTabs });
      i = next - 1;
      continue;
    }
    if (c === "<" || c === ">") {
      // Redirection operators are words of their own: `cat<.env` is `cat`, `<`, `.env`.
      endWord();
      let op = c;
      while ((command[i + 1] === "<" || command[i + 1] === ">") && op.length < 3) op += command[++i];
      words.push(op);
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
      op += c;
      if (c === "\n" && heredocs.length) i = skipBodies(i);
    } else {
      current += c;
      hasWord = true;
    }
  }
  endSegment();
  return segments;
}

// Leading words that run the rest of the segment as a command, with the options each one takes a value for.
const WRAPPERS = {
  sudo: new Set(["-u", "-g", "-h", "-p", "-C", "-D", "-U", "-r", "-t"]),
  command: new Set(),
  exec: new Set(["-a"]),
  time: new Set(["-f", "-o"]),
  nohup: new Set(),
  env: new Set(["-u", "-C", "-S", "--unset", "--chdir"]),
  nice: new Set(["-n", "--adjustment"]),
  timeout: new Set(["-s", "-k", "--signal", "--kill-after"]),
  xargs: new Set(["-n", "-I", "-L", "-P", "-s", "-E", "-d", "-a", "--max-args", "--replace", "--max-lines", "--max-procs", "--delimiter", "--arg-file"]),
};

// Drops env assignments and wrappers (with their options) that only change how the command runs.
export function unwrap(words) {
  const p = words.slice();
  for (;;) {
    if (p.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(p[0])) {
      p.shift();
      continue;
    }
    const takesValue = WRAPPERS[p[0]];
    if (!takesValue) return p;
    const wrapper = p.shift();
    while (p.length && p[0].startsWith("-")) {
      const option = p.shift();
      if (option === "--") break;
      if (takesValue.has(option)) p.shift();
    }
    if (wrapper === "timeout" && p.length) p.shift(); // the duration
    if (wrapper === "env") while (p.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(p[0])) p.shift();
  }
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

  // Remember branch changes for the segments that follow in the same command.
  const switched = switchedBranch(sub, rest);
  if (switched !== null) ctx.switchTo(dir, switched === "" ? UNKNOWN : switched);

  if (sub === "commit" && isProtected(branch)) {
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
  if (isProtected(branch) && (sub === "merge" || sub === "rebase" || (sub === "reset" && rest.includes("--hard")))) {
    return `Do not run git ${sub}${sub === "reset" ? " --hard" : ""} while on "main". Switch to a working branch first (git switch -c <type>/<topic>).`;
  }
  return null;
}

// The branch a `git switch` / `git checkout` leaves checked out, "" when it cannot be told (for example
// `git switch -`), or null when the command does not change branches (`git checkout -- file`).
// `git checkout <name>` may restore a file instead of switching: it only counts as a switch when <name>
// is a protected branch, the one case that matters for the rules; otherwise the branch is left as it was.
export function switchedBranch(sub, rest) {
  if (sub !== "switch" && sub !== "checkout") return null;
  if (rest.includes("--")) return null;
  const create = sub === "switch" ? ["-c", "-C", "--create", "--force-create"] : ["-b", "-B"];
  for (let k = 0; k < rest.length; k++) {
    if (create.includes(rest[k])) return rest[k + 1] ?? "";
    const eq = create.find((o) => o.startsWith("--") && rest[k].startsWith(`${o}=`));
    if (eq) return rest[k].slice(eq.length + 1);
  }
  if (rest.includes("--orphan")) return rest[rest.indexOf("--orphan") + 1] ?? "";
  if (rest.includes("--detach") || rest.includes("-d")) return "(detached HEAD)";
  const positional = rest.filter((a) => !a.startsWith("-"));
  if (sub === "checkout") return positional.length === 1 && PROTECTED.includes(positional[0]) ? positional[0] : null;
  if (positional.length !== 1 || positional[0] === "-") return "";
  return positional[0];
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

// Readers whose first positional argument is a pattern or a program, not a file, unless the pattern
// comes from an option (-e, -f…).
const PATTERN_FIRST = { grep: ["-e", "-f", "--regexp", "--file"], rg: ["-e", "-f", "--regexp", "--file"], awk: ["-f"], sed: ["-e", "-f", "--expression", "--file"] };

const isSecretEnv = (word) => /^\.env(\..+)?$/.test(basename(word)) && !/\.env\.example$/.test(word);

function evalRead(cmd, args) {
  const message = (file) => `Do not read secrets through the terminal ("${file}"). To see which variables exist, read .env.example.`;
  let files = [];
  for (let k = 0; k < args.length; k++) {
    const a = args[k];
    if (a === "<") {
      // An input redirection reads the file whatever the command is: `wc -l < .env`.
      if (args[k + 1] && isSecretEnv(args[k + 1])) return message(args[k + 1]);
      k++;
    } else if (a === ">" || a === ">>" || a === "<<<" || a === ">|") {
      k++; // an output target or a here-string, not a file being read
    } else if (!a.startsWith("-")) {
      files.push(a);
    }
  }
  if (!READERS.has(cmd)) return null;
  const patternOptions = PATTERN_FIRST[cmd];
  if (patternOptions && !args.some((a) => patternOptions.some((o) => a === o || a.startsWith(`${o}=`)))) files = files.slice(1);
  const secret = files.find(isSecretEnv);
  return secret ? message(secret) : null;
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
  const readBranch = options.branchOf ?? defaultBranchOf;
  // Branches switched earlier in this command, by repository top-level (or directory when unknown).
  const switched = options.switched ?? new Map();
  const keyOf = (dir) => topOf(dir) || dir;
  // A switch to a working branch only counts for segments joined to it by "&&": after ";", "||", a pipe or
  // a subshell the switch may have failed or not persisted, and the commit would land on the old branch.
  // A switch to a protected or unknown branch counts at once, which is the safe direction.
  let pending = null;
  const ctx = {
    branchOf: (dir) => (switched.has(keyOf(dir)) ? switched.get(keyOf(dir)) : readBranch(dir)),
    switchTo: (dir, branch) => {
      if (isProtected(branch)) switched.set(keyOf(dir), branch);
      else pending = { key: keyOf(dir), branch };
    },
    topOf,
    projectTop,
    projectRepo: options.projectRepo !== undefined ? options.projectRepo : defaultRepoOf(projectTop || cwd),
  };
  let where = { dir: cwd, unknown: false };
  let segments = segment(command);
  // Heredoc bodies are data, unless a shell reads them (`bash <<EOF`, `cat <<EOF | sh`): then they are commands.
  const feedsShell = segments.some((words) => {
    const [cmd, ...args] = unwrap(words);
    return SHELLS.has(cmd) && !args.some((a) => /^-[a-z]*c$/.test(a));
  });
  if (feedsShell) segments = segment(command, { keepHeredocs: true });
  for (const words of segments) {
    if (pending) {
      if (words.before === "&&") switched.set(pending.key, pending.branch);
      pending = null;
    }
    const p = unwrap(words);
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
      if (k >= 0 && args[k + 1]) block = evaluate(args[k + 1], { ...options, cwd: where.dir, projectTop: ctx.projectTop, projectRepo: ctx.projectRepo, topOf, switched });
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
