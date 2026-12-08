#!/usr/bin/env node
// Codex worker guard (ADR-019 amendment 2026-12-08): the PreToolUse hook of a cdamux Codex
// worker, rendered into its own CODEX_HOME as
//   node worker-codex-guard.mjs <own> <default> <worktree> <kit> <settings.json> <cdamux>
// with `onFailure: "block"`. Codex runs it before every hooked tool call, also before the
// exec policy, so it judges the commands `prefix_rule` allows outside the sandbox too.
// git and gh never leave the sandbox (worker-codex.rules): network git is `<cdamux> worker
// push|fetch|pr-create`, which cdamux runs hardened (worker_git.rs); only those and
// `<cdamux> msg` run outside the sandbox, `<cdamux>` being cdamux's absolute path (a bare
// `cdamux` would resolve through PATH: refused).
// - Every command runs from inside the worktree (the tool's working dir, symlinks resolved).
// - Bash: a literal line only (no $, redirect, heredoc: worker-push-guard.mjs
//   literalCommands); `git push` and `gh` are refused with the helper to use; each other
//   simple command goes through the push guard (same rules as the Claude hook), then the
//   Claude worker allowlist of <settings.json> (`Bash(…)` allow / deny rules); Claude's
//   built-in readers count as allowed. A word naming a secret dir (~/.ssh, ~/.gnupg,
//   ~/.aws, ~/.config/gh, ~/.codex, $CODEX_HOME) or any `.codex` dir is refused, and so are
//   git options that run a program (gitReason; sandboxed anyway, refused as a second layer).
// - apply_patch (Edit / Write): every file the patch adds, updates, deletes or moves to
//   resolves inside <worktree>.
// - Anything else (MCP tools, unknown tools): refused.
// Exit 2 with the reason on stderr blocks the call (Codex hooks docs); a crash blocks too
// through `onFailure: "block"` and the `|| exit 2` of the rendered command.
import { readFileSync, realpathSync } from 'node:fs';
import { basename, dirname, resolve, sep } from 'node:path';
import { inRoot, literalCommands, literalSafe, reason } from './worker-push-guard.mjs';

const [, , worktree = '', , settingsFile = '', cdamux = ''] = process.argv.slice(2);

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
// Same list as cdamux CODEX_SECRET_PATHS (the sandbox denies reading them too).
const SECRETS = [
  ...['.ssh', '.gnupg', '.aws', '.config/gh', '.codex', '.git-credentials', '.netrc', '.config/git/credentials']
    .map((d) => HOME && resolve(HOME, d)),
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

// cdamux's network helpers, run by cdamux outside the sandbox on the worker's own branch;
// cdamux checks their arguments itself.
// (argv already normalized: the absolute cdamux path reads `cdamux`).
const isHelper = (w) => w[0] === 'cdamux' && w[1] === 'worker' && /^(push|fetch|pr-create)$/.test(w[2] ?? '');
const C = cdamux || 'cdamux';
// Network git / gh a Codex worker types, and the helper to use instead.
function networkReason([cmd, sub]) {
  if (cmd === 'git' && sub === 'push') return `git push does not run in a Codex worker: use ${C} worker push [--force-with-lease]`;
  if (cmd === 'git' && (sub === 'fetch' || sub === 'pull')) return `git ${sub} does not run in a Codex worker: use ${C} worker fetch`;
  if (cmd === 'gh' || cmd?.endsWith('/gh')) return `gh does not run in a Codex worker: use ${C} worker pr-create --title <t> --body-file <file>`;
  return null;
}

function bashReason(cmd, cwd) {
  if (!inRoot(realish(cwd))) return `commands run only from inside the worktree, not ${cwd}`;
  const typed = literalCommands(cmd.trim());
  if (!typed) return 'a Codex worker runs plain literal lines only: no $, backticks, redirects or heredocs';
  // cdamux only by its absolute path (the one the rules let out of the sandbox).
  const bare = typed.find((w) => w[0] !== cdamux && (w[0] === 'cdamux' || w[0].endsWith('/cdamux')));
  if (bare) return `type cdamux by its absolute path: ${C} ${bare.slice(1, 3).join(' ')} …`;
  const cmds = typed.map((w) => (cdamux && w[0] === cdamux ? ['cdamux', ...w.slice(1)] : w));
  cmd = cdamux ? cmd.split(cdamux).join('cdamux') : cmd;
  let rules;
  try {
    rules = JSON.parse(readFileSync(settingsFile, 'utf8')).permissions;
  } catch {
    return 'worker allowlist unreadable';
  }
  const [allow, denyRules] = [bashRules(rules?.allow), bashRules(rules?.deny)];
  const net = cmds.map(networkReason).find(Boolean);
  if (net) return net;
  // The push guard judges the line as typed; with a helper (whose name says "push") each
  // other command's plain argv instead (quoting dropped: it only refuses more).
  const anyHelper = cmds.some(isHelper);
  const whole = anyHelper ? null : reason(cmd, cwd);
  if (whole) return whole;
  for (const w of cmds) {
    if (isHelper(w)) continue;
    const line = w.join(' ');
    const r = anyHelper ? reason(line, cwd) : null;
    if (r) return r;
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
// Codex sends snake_case (`tool_name: "Bash"`), Grok Build camelCase (`toolName:
// "run_terminal_command"`, its name for Claude's Bash).
const rawTool = String(input?.tool_name ?? input?.toolName ?? '');
const tool = rawTool === 'run_terminal_command' ? 'Bash' : rawTool;
const toolInput = input?.tool_input ?? input?.toolInput;
// The tool's own working dir when the payload names one, resolved like Codex does (against
// the turn cwd); every check below runs from it.
const workdir = toolInput?.workdir ?? toolInput?.cwd;
const cwd = resolve(String(input?.cwd || process.cwd()), typeof workdir === 'string' ? workdir : '.');
const command = toolInput?.command;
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
