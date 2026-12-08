#!/usr/bin/env node
// Codex worker guard (ADR-019 amendment 2026-12-08): the PreToolUse hook of a cdamux Codex
// worker, rendered into its own CODEX_HOME as
//   node worker-codex-guard.mjs <own> <default> <worktree> <kit> <settings.json>
// with `onFailure: "block"`. Codex runs it before every hooked tool call, also before the
// exec policy, so it judges the commands `prefix_rule` allows outside the sandbox too.
// - Bash: the push guard first (same argv, same rules as the Claude hook), then the Claude
//   worker allowlist of <settings.json> (`Bash(…)` allow / deny rules), judged per simple
//   command of a literal line only (no $, redirect, heredoc: worker-push-guard.mjs
//   literalCommands); Claude's built-in readers count as allowed. A word naming a secret
//   dir (~/.ssh, ~/.gnupg, ~/.aws, ~/.config/gh, ~/.codex, $CODEX_HOME) or any `.codex` dir
//   is refused, and so are git options that run a program (gitReason).
// - apply_patch (Edit / Write): every file the patch adds, updates, deletes or moves to
//   resolves inside <worktree>.
// - Anything else (MCP tools, unknown tools): refused.
// Exit 2 with the reason on stderr blocks the call (Codex hooks docs); a crash blocks too
// through `onFailure: "block"` and the `|| exit 2` of the rendered command.
import { readFileSync, realpathSync } from 'node:fs';
import { basename, dirname, resolve, sep } from 'node:path';
import { inRoot, literalCommands, literalSafe, reason } from './worker-push-guard.mjs';

const [, , worktree = '', , settingsFile = ''] = process.argv.slice(2);

function deny(why) {
  process.stderr.write(`worker codex guard: ${why} (ADR-019). A denied command is an escalation `
    + 'to the maintainer through the orchestrator; never work around it.\n');
  process.exit(2);
}

// Real path of `p`, or of its deepest existing parent joined with the rest.
function realish(p) {
  const rest = [];
  for (let d = p; ; d = dirname(d)) {
    try {
      return resolve(realpathSync(d), ...rest);
    } catch {
      if (d === dirname(d)) return p;
      rest.unshift(basename(d));
    }
  }
}

const HOME = process.env.HOME || '';
const SECRETS = [
  ...['.ssh', '.gnupg', '.aws', '.config/gh', '.codex'].map((d) => HOME && resolve(HOME, d)),
  process.env.CODEX_HOME || '',
].filter(Boolean);
const under = (p, dir) => p === dir || p.startsWith(dir + sep);

// True when `word` (or a `--flag=value` part of it) names a path under a secret dir, or any
// `.codex` dir: git runs outside the sandbox, and `git mv x .codex/rules/…` would plant
// project rules that load if someone marks the repo trusted.
function secretWord(word, cwd) {
  return [word, ...word.split('=').slice(1)].some((w) => {
    if (/(^|\/)\.codex(\/|$)/.test(w)) return true;
    if (!w || !/[/~]|^\.\.?$/.test(w)) return false;
    const p = resolve(cwd, w.replace(/^~(?=\/|$)/, HOME));
    const real = realish(p);
    return SECRETS.some((s) => under(p, s) || under(real, s) || under(real, realish(s)));
  });
}

// `Bash(<glob>)` rules as anchored regexes (`*` matches anything, as in Claude Code).
function bashRules(list) {
  return (list ?? [])
    .map((r) => /^Bash\((.*)\)$/.exec(r)?.[1])
    .filter((g) => g !== undefined)
    .map((g) => new RegExp(`^${g.split('*').map((s) => s.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('.*')}$`));
}

// git runs outside the sandbox (exec-policy `allow`): refuse the options that make it run
// another program (`--upload-pack`, `--receive-pack`, `--exec`, any unique abbreviation;
// `rebase -x|-i|--interactive`) or fetch from anything but origin (another local repo
// would be pushed out on the own branch).
const GIT_RUNS = ['upload-pack', 'receive-pack', 'exec'];
function gitReason([cmd, sub = '', ...a]) {
  if (cmd !== 'git') return null;
  for (const x of a) {
    if (x === '--') break;
    const long = /^--([^=]+)/.exec(x)?.[1];
    if (long && GIT_RUNS.some((o) => o.startsWith(long))) return `git ${sub} --${long} runs a program`;
    if (sub === 'rebase' && ((long && 'interactive'.startsWith(long)) || /^-[^-]*[xi]/.test(x))) {
      return 'git rebase -x / -i run a program or an editor';
    }
  }
  const from = a.find((x) => !x.startsWith('-'));
  return sub === 'fetch' && from !== undefined && from !== 'origin' ? 'git fetch only from origin' : null;
}

function bashReason(cmd, cwd) {
  const push = reason(cmd, cwd);
  if (push) return push;
  const cmds = literalCommands(cmd.trim());
  if (!cmds) return 'a Codex worker runs plain literal lines only: no $, backticks, redirects or heredocs';
  let rules;
  try {
    rules = JSON.parse(readFileSync(settingsFile, 'utf8')).permissions;
  } catch {
    return 'worker allowlist unreadable';
  }
  const [allow, denyRules] = [bashRules(rules?.allow), bashRules(rules?.deny)];
  for (const w of cmds) {
    const line = w.join(' ');
    if (w.some((x) => secretWord(x, cwd))) return `${line}: secret dirs and .codex are off limits`;
    if (denyRules.some((r) => r.test(line))) return `${line} is denied for workers`;
    const g = gitReason(w);
    if (g) return g;
    if (!literalSafe(w) && !allow.some((r) => r.test(line))) return `${w[0]} is not on the worker allowlist`;
  }
  return null;
}

// `Edit(/<abs glob>)` rules of the settings other than the worktree one (the orch.sh
// reviewer's verdict file): `**` any path, `*` one name.
function editRules() {
  try {
    return (JSON.parse(readFileSync(settingsFile, 'utf8')).permissions?.allow ?? [])
      .map((r) => /^Edit\(\/(\/.*)\)$/.exec(r)?.[1])
      .filter(Boolean)
      .map((g) => new RegExp(`^${g.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*\*|\*/g, (s) => (s === '*' ? '[^/]*' : '.*'))}$`));
  } catch {
    return [];
  }
}

// Files an apply_patch envelope touches.
const PATCH_FILE = /^\*\*\* (?:Add File|Update File|Delete File|Move to): (.+)$/gm;
function patchReason(patch, cwd) {
  const files = [...String(patch).matchAll(PATCH_FILE)].map((m) => m[1].trim());
  if (!files.length) return 'apply_patch with no file header';
  const extra = editRules();
  const bad = files.find((f) => {
    const real = realish(resolve(cwd, f));
    if (f.split('/').some((s) => s === '..' || s === '.codex')) return true;
    return !inRoot(real) && !extra.some((r) => r.test(real)); // real path: a link cannot widen it
  });
  return bad ? `apply_patch writes only inside the worktree: ${bad}` : null;
}

let input;
try {
  input = JSON.parse(readFileSync(0, 'utf8'));
} catch {
  deny('no hook payload');
}
const tool = String(input?.tool_name ?? '');
const cwd = String(input?.cwd || process.cwd());
const command = input?.tool_input?.command;
if (!worktree) deny('no worktree');
let why;
if (tool === 'Bash') {
  why = typeof command === 'string' && command.trim() ? bashReason(command, cwd) : 'no command in the hook payload';
} else if (['apply_patch', 'Edit', 'Write'].includes(tool)) {
  why = patchReason(command ?? '', cwd);
} else {
  why = `${tool || 'this tool'} is not available to workers`;
}
if (why) deny(why);
