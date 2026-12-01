#!/usr/bin/env node
// Worker push guard (ADR-019): Claude Code PreToolUse hook on Bash, wired by the rendered
// worker --settings file as `node worker-push-guard.mjs <own> <default> <worktree> <kit>`.
// Strict whitelist, no shell parsing (owner decision 2026-11-24: every tokenizer had
// bypasses). A command whose text mentions push / send-pack / receive-pack (quotes and
// backslashes removed, any case) runs only as one plain line without shell metacharacters:
//   git push [-u|--set-upstream] [--force-with-lease[=refs/heads/<own>[:<40-hex sha>]]]
//     origin HEAD:refs/heads/<own>
//   only (an explicit destination: no refmap, symref or upstream picks it), and only with
//   no push-redirecting git state (pushStateReason, fail closed).
// Repo tooling with a shell, node or a command runner in it (`bash|sh|./|scripts/<file>`,
// `node <file>`, `mise exec --` / `nix develop [.#<attr>] -c` + cargo, make, just, npm|pnpm run …)
// follows the same plain-line rule, files inside the worktree; read-only kit scripts run
// only in their listed forms, flake maintenance (`nix flake update|lock|check`,
// `nix build|eval .#<attr>`) only in its listed forms from the worktree. Git with $,
// backticks, globs, xargs or eval, git alias / config-env / include, `gh` outside its
// allowlist (ghReason: no merge, alias, extension, api write…), `rg --pre|--hostname-bin`,
// `git --output` and `git format-patch` are refused. Exit 2 with the reason on stderr.
// Literal fast path (owner GO 2026-12-01): a line of literal words only (no expansion,
// redirect, heredoc or comment) whose every command is a listed reader or a listed git / gh /
// cdamux subcommand is judged by its argv, not by words inside its arguments; push
// detection above it stays text-only, and any other line keeps the text rules.
// Text is not a sandbox: a script the worker writes can still push; branch protection is
// the real guard.
import { spawnSync } from 'node:child_process';
import { readFileSync, realpathSync, statSync } from 'node:fs';
import { resolve, sep } from 'node:path';

const [own = '', dflt = '', worktree = '', kit = ''] = process.argv.slice(2);
let root = '';
try {
  root = worktree && realpathSync(worktree);
} catch {
  root = ''; // unknown worktree: no script may run
}

// Any of these makes a line more than one plain command.
const META = /[$`'"\\;&|<>(){}#\n\r\t]/;
const DST = `HEAD:refs/heads/${own}`;
const LEASE = `--force-with-lease[=refs/heads/${own}[:<40-hex sha>]]`;
const PUSH_FORM = `git push [-u] [${LEASE}] origin ${DST}`;

// Run git in `cwd`: { status, out }; status -1 when git cannot run or its output overflows.
const gitRun = (cwd, ...a) => {
  const opts = { cwd, encoding: 'utf8', maxBuffer: 64 << 20, stdio: ['ignore', 'pipe', 'ignore'] };
  const r = spawnSync('git', a, opts);
  return { status: r.error ? -1 : r.status, out: (r.stdout ?? '').trim() };
};

// Git state that can still redirect an explicit `HEAD:refs/heads/<own>` push, or that the
// guard does not model: any `push.*` but `push.default` simple/current/upstream,
// `remote.pushDefault`, `remote.*.push*` (refmap, pushurl), `remote.*.mirror`,
// `branch.*.pushRemote`, `url.*.insteadOf` / `pushInsteadOf`, `submodule.recurse`,
// `core.sshCommand`, `remote.*.vcs` / `receivepack`, `protocol.ext.allow`, a credential
// helper other than a stock one, and a symbolic `refs/heads/<own>`. Fails closed: outside
// a git worktree, or when git config cannot be read in full (status other than 0 or 1),
// the push is refused.
const PUSH_CONFIG = '^(push\\.|remote\\.pushdefault$|remote\\..*\\.(push|mirror)'
  + '|branch\\..*\\.pushremote$|url\\..*\\.(push)?insteadof$|submodule\\.recurse$'
  + '|core\\.sshcommand$|credential\\..*helper$|remote\\..*\\.(vcs|receivepack)$'
  + '|protocol\\.ext\\.allow$)';
const MODELED = [
  /^push\.default (simple|current|upstream)$/i,
  /^credential\.helper (osxkeychain|manager|manager-core|libsecret|wincred|cache|store)$/i,
];
function pushStateReason(cwd) {
  if (gitRun(cwd, 'rev-parse', '--is-inside-work-tree').out !== 'true') {
    return 'push from inside the worktree';
  }
  const { status, out } = gitRun(cwd, 'config', '--get-regexp', PUSH_CONFIG);
  if (status !== 0 && status !== 1) return 'git config could not be read in full; push refused';
  const bad = out && out.split('\n').find((l) => !MODELED.some((m) => m.test(l.trim())));
  if (bad) return `git config ${bad.split(' ')[0]} can redirect a push; push refused`;
  if (gitRun(cwd, 'symbolic-ref', '-q', `refs/heads/${own}`).status !== 1) {
    return `refs/heads/${own} is a symbolic ref (or unreadable); push refused`;
  }
  return null;
}

// Reason a line that mentions a push is refused, or null.
function pushReason(t, cwd) {
  if (!own || own === dflt || /^([+-]|(refs|heads|tags|remotes)\/)/.test(own)) {
    return 'this worker may not push (no own branch)';
  }
  if (META.test(t)) return `a push must be one plain line: ${PUSH_FORM}`;
  const [git, sub, ...rest] = t.split(/ +/);
  if (git !== 'git' || sub !== 'push') return `a push must be one plain line: ${PUSH_FORM}`;
  const seen = new Set();
  const pos = [];
  for (const a of rest) {
    let flag = null;
    if (a === '-u' || a === '--set-upstream') {
      flag = 'u';
    } else if (a === '--force-with-lease') {
      flag = 'lease';
    } else if (a.startsWith('--force-with-lease=')) {
      const [ref, sha, ...more] = a.slice('--force-with-lease='.length).split(':');
      const badSha = sha !== undefined && !/^[0-9a-f]{40}$/.test(sha);
      if (ref !== `refs/heads/${own}` || more.length || badSha) {
        return `lease ${a} is not allowed: ${LEASE}`;
      }
      flag = 'lease';
    } else if (a.startsWith('-')) {
      return `git push ${a} is not allowed: ${PUSH_FORM}`;
    } else {
      pos.push(a);
    }
    if (flag && seen.has(flag)) return `git push ${a} repeated`;
    if (flag) seen.add(flag);
  }
  // Only an explicit refs/heads destination: refmaps and symrefs cannot redirect it.
  if (pos.length !== 2 || pos[0] !== 'origin' || pos[1] !== DST) {
    return `push only with an explicit destination: ${PUSH_FORM}`;
  }
  return pushStateReason(cwd);
}

// Read-only kit scripts a worker may run by absolute path, with exactly these arguments
// (doc-hygiene may add the worktree path).
const KIT_FORMS = [
  ['skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh', '--check'],
  ['skills/core/cda-doc-hygiene/scripts/doc-hygiene.sh', '--report'],
  ['skills/core/cda-kanban/scripts/foam-board.sh', 'list-ready'],
  ['skills/core/cda-kanban/scripts/foam-board.sh', 'list-ready', '--json'],
  ['skills/core/cda-kanban/scripts/foam-board.sh', 'reconcile'],
];
const kitForm = (args) => Boolean(kit) && KIT_FORMS.some(([p, ...a]) => args[0] === `${kit}/${p}`
  && [a, p.endsWith('doc-hygiene.sh') ? [...a, worktree] : null]
    .some((f) => f && f.join(' ') === args.slice(1).join(' ')));

const TOOL_FORM = 'run repo tooling as one plain line, no pipe/redirect/$/quotes: cargo …, '
  + 'make|just …, npm|pnpm run …, node <file>, bash|sh|./|scripts/<script> …, optionally '
  + 'behind mise exec -- or nix develop [.#<attr>] -c';

const inRoot = (real) => Boolean(root) && (real === root || real.startsWith(root + sep));

// Reason `p` is not a file inside the worktree (relative, symlinks resolved, no `..`).
function pathReason(p, cwd) {
  if (!p || p.startsWith('-') || p.startsWith('/')) {
    return `name a file of the worktree by relative path: ${p}`;
  }
  if (p.split('/').includes('..')) return `path ${p} contains ..`;
  let real;
  try {
    real = realpathSync(resolve(cwd, p));
    if (!statSync(real).isFile()) throw new Error('not a file');
  } catch {
    return `${p} is not a file`;
  }
  return inRoot(real) ? null : `${p} is outside the worktree`;
}

// Flake maintenance (nix-beam bumps) on the worktree flake: no run/shell/profile/copy, no
// --override-input / --commit-lock-file / --option, no remote flake ref.
const NIX_FORM = 'nix flake update <input> | nix flake lock --update-input <input> | '
  + 'nix build .#<attr> [--no-link] [-L] [--dry-run] | nix eval .#<attr> [--raw|--json] | '
  + 'nix flake check, one plain line from the worktree';
const NIX_INPUT = /^[A-Za-z_][\w-]*$/;
const NIX_ATTR = /^\.#\w[\w.+-]*$/; // the only word that may hold a `#`
const NIX_FLAGS = { build: ['--no-link', '-L', '--dry-run'], eval: ['--raw', '--json'] };

// Reason the words of a `nix …` line (not `nix develop`) are not a listed flake form, or null.
function nixReason(w, cwd) {
  if (w.some((a) => !NIX_ATTR.test(a) && META.test(a))) return NIX_FORM;
  let real = '';
  try {
    real = realpathSync(cwd);
  } catch {
    return NIX_FORM;
  }
  if (!inRoot(real)) return `${NIX_FORM} (cwd outside the worktree)`;
  const [, sub, ...a] = w;
  const [first, ...flags] = a;
  let ok = false;
  if (sub === 'flake') {
    ok = (first === 'update' && a.length === 2 && NIX_INPUT.test(a[1]))
      || (first === 'lock' && a.length === 3 && a[1] === '--update-input' && NIX_INPUT.test(a[2]))
      || (first === 'check' && a.length === 1);
  } else if (Object.hasOwn(NIX_FLAGS, sub)) {
    ok = NIX_ATTR.test(first ?? '') && flags.every((f) => NIX_FLAGS[sub].includes(f))
      && new Set(flags).size === flags.length && (sub !== 'eval' || flags.length <= 1);
  }
  return ok ? null : NIX_FORM;
}

// npm / pnpm subcommands a worker may run (no exec/dlx: they run any package).
const NPM_SUBS = {
  npm: ['run', 'test', 'ci', 'install'],
  pnpm: ['install', 'run', 'test', 'build', 'lint', 'typecheck'],
};

// Reason the words of one plain line are not a repo tool run, or null. `mise exec --` and
// `nix develop [.#<attr>] -c|--command` may wrap one tool (not each other): they run
// anything else.
function toolReason(w, cwd, wrapped = false) {
  const [cmd = '', ...args] = w;
  if (!wrapped && cmd === 'mise' && args[0] === 'exec' && args[1] === '--') {
    return toolReason(args.slice(2), cwd, true);
  }
  const c = NIX_ATTR.test(args[1] ?? '') ? 2 : 1; // index of -c after an optional .#<attr>
  const nixDevelop = cmd === 'nix' && args[0] === 'develop' && ['-c', '--command'].includes(args[c]);
  if (!wrapped && nixDevelop) {
    return toolReason(args.slice(c + 1), cwd, true);
  }
  if (cmd === 'cargo') return args.includes('install') ? 'cargo install is not allowed' : null;
  if (cmd === 'make' || cmd === 'just') return null;
  if (Object.hasOwn(NPM_SUBS, cmd)) {
    const global = args.some((a) => /^(-g$|--global|--prefix|--location)/.test(a));
    const ok = NPM_SUBS[cmd].includes(args[0]) && !global;
    return ok ? null : `${cmd} ${args[0] ?? ''} is not allowed`;
  }
  if (cmd === 'node') return pathReason(args[0], cwd);
  if ((cmd === 'bash' || cmd === 'sh') && args[0] === '-n') {
    // -n parses without running anything: a read-only syntax check of the named file.
    const ok = args.length > 1 && args.slice(1).every((a) => !a.startsWith('-'));
    return ok ? null : `${cmd} -n <file> only`;
  }
  if (cmd === 'bash' || cmd === 'sh') return kitForm(args) ? null : pathReason(args[0], cwd);
  if (cmd.startsWith('./') || cmd.startsWith('scripts/')) return pathReason(cmd, cwd);
  return TOOL_FORM;
}

// Simple commands (argv lists) of `t` when it is only literal words: unquoted [\w./:@%+,=-],
// '…', and "…" without $, ` or a live \, joined by spaces, ;, &&, || or |. bash runs exactly
// these argvs. Null for any other line.
function literalCommands(t) {
  const cmds = [[]];
  const OP = /&&|\|\||[;|]/y;
  let word = null;
  const end = () => {
    if (word !== null) cmds.at(-1).push(word);
    word = null;
  };
  for (let i = 0; i < t.length;) {
    const c = t[i];
    OP.lastIndex = i;
    const op = OP.exec(t)?.[0];
    if (c === ' ' || op) {
      end();
      if (op && !cmds.at(-1).length) return null;
      if (op) cmds.push([]);
      i += op ? op.length : 1;
    } else if (c === "'" || c === '"') {
      const j = t.indexOf(c, i + 1);
      const s = j < 0 ? null : t.slice(i + 1, j);
      if (s === null || (c === '"' && /[$`]|\\([$`"\\\n]|$)/.test(s))) return null;
      word = (word ?? '') + s;
      i = j + 1;
    } else if (/[\w./:@%+,=-]/.test(c)) {
      word = (word ?? '') + c;
      i += 1;
    } else {
      return null;
    }
  }
  end();
  return cmds.at(-1).length ? cmds : null;
}

// Commands the literal fast path accepts: they read or report and start no other program in
// these forms (rg --pre/--hostname-bin, find -exec/-delete/-fprint, sed scripts other than
// `Np`, git --output do); gh commands are checked by ghReason first.
const READ_ONLY = new Set(['cat', 'grep', 'head', 'jq', 'ls', 'shellcheck', 'tail', 'wc']);
const GIT_SAFE = new Set(['add', 'commit', 'diff', 'log', 'ls-files', 'merge-base', 'mv', 'restore',
  'rev-parse', 'rm', 'show', 'status']);
const FIND_RUNS = /^-(exec|execdir|ok|okdir|delete|fprint|fprint0|fprintf|fls)$/;
// `gh api` arguments that send a write: a field or input (POST by default) or a method other
// than GET. Short flags are read as pflag clusters (`-iXPOST`, `-ftitle=x`); every word is
// checked, so a value that looks like a flag only refuses more.
function ghApiWrite(a) {
  return a.some((x, i) => {
    if (/^--(field|raw-field|input)(=|$)/.test(x)) return true;
    let m = null;
    if (/^--method(=|$)/.test(x)) m = x.includes('=') ? x.slice('--method='.length) : a[i + 1];
    for (let j = 1; m === null && /^-[^-]/.test(x) && j < x.length; j++) {
      if ('fF'.includes(x[j])) return true;
      if (x[j] === 'X') m = x.slice(j + 1).replace(/^=/, '') || a[i + 1];
      else if ('Hpqt'.includes(x[j])) break; // the rest is that flag's value
    }
    return m !== null && String(m).toUpperCase() !== 'GET';
  });
}

// gh is an allowlist: these subcommands, `gh search …` and a read-only `gh api`. Aliases
// (`gh alias import` can map `up` to `release upload`, `!` aliases run a shell), extensions
// and every other subcommand are refused. Reason the `gh …` argv is refused, or null.
const GH_ALLOW = new Set(['pr view', 'pr create', 'pr checks', 'pr list', 'pr diff', 'pr status',
  'issue view', 'issue list', 'repo view', 'release view', 'release list', 'release download',
  'run view', 'run list', 'run watch', 'auth status']);
const isGh = (x) => /(^|\/)gh$/.test(x);
function ghReason([, group = '', sub = '', ...rest]) {
  if (group === 'search') return null;
  if (group === 'api') {
    return ghApiWrite([sub, ...rest]) ? 'gh api is read-only: GET, no fields or --input' : null;
  }
  if (!GH_ALLOW.has(`${group} ${sub}`)) {
    return `gh ${group} ${sub} is not allowed: gh ${[...GH_ALLOW].join(' | ')} | search | api (GET)`;
  }
  if (sub === 'download' && rest.some((x) => /^--(dir|output)(=|$)|^-[^-]*[DO]/.test(x))) {
    return 'gh release download writes only into the current directory';
  }
  if (group === 'auth' && rest.some((x) => /^--show-token$|^-[^-]*t/.test(x))) {
    return 'gh auth status --show-token is not allowed';
  }
  return null;
}

function literalSafe([cmd, ...a]) {
  if (READ_ONLY.has(cmd)) return true;
  if (cmd === 'rg') return !a.some((x) => /^--(pre|hostname-bin)(=|$)/.test(x));
  if (cmd === 'find') return !a.some((x) => FIND_RUNS.test(x));
  if (cmd === 'sed') {
    return a[0] === '-n' && /^(\d+|\$)(,(\d+|\$))?p$/.test(a[1] ?? '')
      && a.slice(2).every((x) => !x.startsWith('-'));
  }
  if (cmd === 'git') return GIT_SAFE.has(a[0]) && !a.some((x) => /^--ou(t|=|$)/.test(x));
  if (isGh(cmd)) return true; // ghReason accepted it
  if (cmd === 'cdamux') return a[0] === 'msg' || (a[0] === 'state' && a[1] === 'get');
  return false;
}

// Reason the command text is refused, or null.
function reason(cmd, cwd) {
  const t = cmd.trim();
  const flat = t.replace(/['"\\]/g, ''); // pu''sh, p"u"sh, pu\sh
  const git = /\bgit\b/i.test(flat);
  if (git && /alias\.|--config-env|include\.?path|includeif/i.test(flat)) {
    return 'git aliases, --config-env and config includes are not allowed';
  }
  if (/push|send-pack|receive-pack/i.test(flat)) return pushReason(t, cwd);
  const cmds = literalCommands(t);
  // Every `gh` word starts a gh argv (`xargs gh …`, `-exec gh …`); a line that is not literal
  // is split on spaces and shell operators, so its following words only refuse more.
  for (const w of cmds ?? [flat.split(/[\s;&|()<>`{}]+/)]) {
    const g = w.map((x, i) => (isGh(x) ? ghReason(w.slice(i)) : null)).find(Boolean);
    if (g) return g;
  }
  if (cmds?.every(literalSafe)) return null;
  if (git && (/[$`*?[]/.test(t) || /\b(xargs|eval)\b/.test(flat))) {
    return 'git with $, backticks, globs, xargs or eval cannot be checked';
  }
  if (/\brg\b/.test(flat) && /\s--(pre|hostname-bin)(=|\s|$)/.test(flat)) {
    return 'rg --pre / --hostname-bin run a command';
  }
  // format-patch writes where -o (also inside -ko, -so/x) or format.outputDirectory says.
  if (git && /\s--ou(t|=|\s|$)|\bformat-patch\b/.test(flat)) {
    return 'git --output and git format-patch write files anywhere';
  }
  // A shell, a runner or node anywhere, or a `./` / `scripts/` path at a command start.
  if (/(^|[^\w.-])(bash|sh|zsh|dash|ksh|node|mise|nix)\b/.test(flat)
    || /(^|[;&|(){}\n`]\s*)(\.\.?\/|scripts\/)/.test(t)) {
    const w = t.split(/ +/);
    if (w[0] === 'nix' && w[1] !== 'develop') return nixReason(w, cwd);
    // `nix develop .#<attr> -c …`: the devShell attr is the only word that may hold a `#`.
    const attr = w[0] === 'nix' && NIX_ATTR.test(w[2] ?? '') ? 2 : -1;
    return w.some((a, i) => i !== attr && META.test(a)) ? TOOL_FORM : toolReason(w, cwd);
  }
  return null;
}

let input;
try {
  input = JSON.parse(readFileSync(0, 'utf8'));
} catch {
  process.exit(0); // no hook payload: nothing to judge
}
const cmd = input?.tool_name === 'Bash' ? String(input?.tool_input?.command ?? '') : '';
const r = cmd && reason(cmd, String(input?.cwd || process.cwd()));
if (r) {
  process.stderr.write(`worker push guard: ${r} (ADR-019). A denied command is an escalation `
    + 'to the maintainer through the orchestrator; never work around it.\n');
  process.exit(2);
}
