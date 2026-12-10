#!/usr/bin/env node
// Worker push guard (ADR-019): Claude Code PreToolUse hook on Bash, wired by the rendered
// worker --settings file as `node worker-push-guard.mjs <own> <default> <worktree> <kit>`.
// Strict whitelist, no shell parsing (owner decision 2026-11-24: every tokenizer had
// bypasses). A command whose text mentions push / send-pack / receive-pack (quotes and
// backslashes removed, any case) runs only as one plain line without shell metacharacters:
//   git push [-u|--set-upstream] [--force-with-lease[=refs/heads/<own>[:<40-hex sha>]]]
//     origin HEAD:refs/heads/<own> | <own>
//   only, and only with no push-redirecting git state (pushStateReason, fail closed). The
//   short `<own>` form also needs git state that cannot send it elsewhere (shortFormReason).
// `git apply` runs only as a plain line inside the worktree's own repo (applyReason).
// Extra `--allow=<prefix>` arguments (cdamux `[worker.projects]`) let one plain line starting
// with that prefix past the runner and tool-form rules, after the push and gh rules.
// Repo tooling with a shell, node or a command runner in it (`bash|sh|./|scripts/<file>`,
// `node <file>`, `mise exec --` / `nix develop [.#<attr>] -c` + cargo, make, just, npm|pnpm run …)
// follows the same plain-line rule, files inside the worktree (`mise ls-remote|registry|install`
// only in their listed forms); read-only kit scripts run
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
import { dirname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

const [own = '', dflt = '', worktree = '', kit = '', ...extra] = process.argv.slice(2);
// Command prefixes the user opted this project into; cdamux validates them. Other extra
// arguments (the Codex guard has its own) are ignored.
const OPT_INS = extra.filter((a) => a.startsWith('--allow='))
  .map((a) => a.slice('--allow='.length)).filter(Boolean);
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
const PUSH_FORM = `git push [-u] [${LEASE}] origin ${DST} (or origin ${own})`;

// Run git in `cwd`: { status, out }; status -1 when git cannot run or its output overflows.
const gitRun = (cwd, ...a) => {
  const opts = { cwd, encoding: 'utf8', maxBuffer: 64 << 20, stdio: ['ignore', 'pipe', 'ignore'] };
  const r = spawnSync('git', a, opts);
  return { status: r.error ? -1 : r.status, out: (r.stdout ?? '').trim() };
};

// Git state that can still redirect an explicit `HEAD:refs/heads/<own>` push, or that the
// guard does not model: any `push.*` but `push.default` simple/current/upstream and
// `push.autoSetupRemote` (it only changes a push that names no refspec),
// `remote.pushDefault`, `remote.*.push*` (refmap, pushurl), `remote.*.mirror`,
// `branch.*.pushRemote`, `url.*.insteadOf` / `pushInsteadOf`, `submodule.recurse`,
// `core.sshCommand`, `remote.*.vcs` / `receivepack`, `protocol.ext.allow`, a credential
// helper other than a stock one or what `gh auth setup-git` writes, and a symbolic
// `refs/heads/<own>`. Fails closed: outside
// a git worktree, or when git config cannot be read in full (status other than 0 or 1),
// the push is refused.
const PUSH_CONFIG = '^(push\\.|remote\\.pushdefault$|remote\\..*\\.(push|mirror)'
  + '|branch\\..*\\.pushremote$|url\\..*\\.(push)?insteadof$|submodule\\.recurse$'
  + '|core\\.sshcommand$|credential\\..*helper$|remote\\..*\\.(vcs|receivepack)$'
  + '|protocol\\.ext\\.allow$)';
// Matched against `key\nvalue` (`git config -z`), so a value cannot pose as part of a key.
const MODELED = [
  /^push\.default\n(simple|current|upstream)$/i,
  /^push\.autosetupremote\n(true|false)$/i,
  /^credential\.helper\n(osxkeychain|manager|manager-core|libsecret|wincred|cache|store)$/i,
  // `gh auth setup-git`, URL-scoped: the empty reset line, or gh by absolute path with no
  // shell metacharacter (git runs the value through a shell).
  /^credential\.[^\n]+\.helper\n(!(\/[\w.+@-]+)*\/(gh|\.gh-wrapped) auth git-credential)?$/,
];
function pushStateReason(cwd) {
  if (gitRun(cwd, 'rev-parse', '--is-inside-work-tree').out !== 'true') {
    return 'push from inside the worktree';
  }
  const { status, out } = gitRun(cwd, 'config', '-z', '--get-regexp', PUSH_CONFIG);
  if (status !== 0 && status !== 1) return 'git config could not be read in full; push refused';
  const bad = out.split('\0').find((e) => e && !MODELED.some((m) => m.test(e)));
  if (bad) return `git config ${bad.split('\n')[0]} can redirect a push; push refused`;
  if (gitRun(cwd, 'symbolic-ref', '-q', `refs/heads/${own}`).status !== 1) {
    return `refs/heads/${own} is a symbolic ref (or unreadable); push refused`;
  }
  return null;
}

// `origin <own>` names no destination. git then updates the same ref, except that
// `push.default=upstream` sends it to `branch.<own>.merge` (which may be the default
// branch), and a tag of that name competes as the source. Fails closed.
function shortFormReason(cwd) {
  const has = (ref) => gitRun(cwd, 'show-ref', '--verify', '-q', ref).status;
  if (has(`refs/heads/${own}`) !== 0) return `no local branch ${own}; use ${DST}`;
  if (has(`refs/tags/${own}`) !== 1) return `a tag may be named ${own}; use ${DST}`;
  const mode = gitRun(cwd, 'config', '--get', 'push.default');
  if (mode.status === 1) return null; // unset: git's `simple`
  if (mode.status !== 0) return `git config could not be read; use ${DST}`;
  if (mode.out.toLowerCase() !== 'upstream') return null;
  const merge = gitRun(cwd, 'config', '--get-all', `branch.${own}.merge`);
  const elsewhere = merge.status === 0
    ? merge.out.split('\n').some((m) => m !== `refs/heads/${own}`)
    : merge.status !== 1;
  return elsewhere ? `push.default=upstream sends ${own} to its upstream branch; use ${DST}` : null;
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
  // The own branch only: spelled as an explicit refs/heads destination, or by its name.
  if (pos.length !== 2 || pos[0] !== 'origin' || (pos[1] !== DST && pos[1] !== own)) {
    return `push only your own branch: ${PUSH_FORM}`;
  }
  return pushStateReason(cwd) ?? (pos[1] === own ? shortFormReason(cwd) : null);
}

// `git apply` writes whatever files the patch names under cwd, even outside a repository:
// only a plain line run inside the worktree's own repo, never --unsafe-paths (git accepts
// any unambiguous abbreviation, `--uns…`, and the shell expands a glob into it).
function applyReason(t, cwd) {
  const w = t.split(/ +/);
  if (META.test(t) || /[*?[]/.test(t) || w[0] !== 'git' || w[1] !== 'apply') {
    return 'run git apply as one plain line from the worktree: git apply <patch file>';
  }
  if (w.some((a) => a.startsWith('--uns'))) return 'git apply --unsafe-paths is not allowed';
  return ownRepo(cwd) ? null : 'git apply runs only from inside the worktree\'s own repo';
}

// One plain command that starts with an opted-in prefix, word for word.
function optedIn(t) {
  if (META.test(t)) return false;
  const line = `${t.split(/ +/).join(' ')} `;
  return OPT_INS.some((p) => line.startsWith(`${p} `));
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

// Reason `p` is not a file inside the worktree (relative unless `abs`, symlinks resolved,
// no `..`).
function pathReason(p, cwd, abs = false) {
  if (!p || p.startsWith('-') || (p.startsWith('/') && !abs)) {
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

// mise outside `exec --`: read-only registry queries anywhere, and `mise install` from the
// worktree (the tools its mise.toml pins, or named registry tools, into mise's own data
// dir). Words are plain tool names / versions: no flag, backend (`npm:`, `ubi:`) or path.
const MISE_FORM = 'mise ls-remote <tool> [<prefix>] | mise registry [<tool>] | '
  + 'mise install [<tool>[@<version>] …] (from the worktree), one plain line';
const MISE_WORD = /^[A-Za-z0-9][\w.@+-]*$/;
function miseReason([sub = '', ...a], cwd) {
  if (!a.every((x) => MISE_WORD.test(x))) return MISE_FORM;
  if (sub === 'ls-remote') return a.length >= 1 && a.length <= 2 ? null : MISE_FORM;
  if (sub === 'registry') return a.length <= 1 ? null : MISE_FORM;
  if (sub !== 'install') return MISE_FORM;
  try {
    return inRoot(realpathSync(cwd)) ? null : `${MISE_FORM} (cwd outside the worktree)`;
  } catch {
    return MISE_FORM;
  }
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
  if (!wrapped && cmd === 'mise') return miseReason(args, cwd);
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
    // -n parses without running anything: a syntax check of one worktree file.
    return args.length === 2 ? pathReason(args[1], cwd) : `${cmd} -n <file of the worktree>`;
  }
  if (cmd === 'bash' || cmd === 'sh') return kitForm(args) ? null : pathReason(args[0], cwd);
  if (cmd === 'source' || cmd === '.') return pathReason(args[0], cwd);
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
    if (/^--(field|raw-field|input|hostname)(=|$)|x-http-method-override/i.test(x)) return true;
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

// gh is an allowlist: these subcommands (after an optional -R/--repo), `gh search|help|version`
// and a read-only `gh api`. Aliases (`gh alias import` can map `up` to `release upload`, `!`
// aliases run a shell), extensions and every other subcommand are refused.
const GH_ALLOW = new Set(['pr view', 'pr create', 'pr checks', 'pr list', 'pr diff', 'pr status',
  'pr comment', 'pr edit', 'pr checkout', 'issue view', 'issue list', 'issue comment',
  'issue create', 'repo view', 'release view', 'release list', 'release download', 'run view',
  'run list', 'run watch', 'run download', 'auth status']);
const GH_FREE = ['search', 'help', 'version', '--version'];
// Writes: only from a literal fast-path line, on the worktree's own repo (no -R/--repo), with
// known flags only and files of the worktree (no exfiltration through --body-file / --attach).
// Flags per write, from gh 2.104 help, `[<short>:]<long>:<kind>`: v takes a value, f a file it
// posts, a an --attach `<file>[#alt]`, b a boolean. Any other flag is refused (fail closed:
// --worktree, --parent, --blocked-by, --delete-last, pr create --template …).
const flagTable = (spec) => Object.fromEntries(`${spec} help:b`.split(' ').flatMap((f) => {
  const names = f.split(':');
  const kind = names.pop();
  return names.map((n) => [n.length === 1 ? `-${n}` : `--${n}`, kind]);
}));
const COMMENT_FLAGS = flagTable('attach:a b:body:v F:body-file:f e:editor:b w:web:b');
const GH_WRITE_FLAGS = {
  'pr create': flagTable('a:assignee:v attach:a B:base:v b:body:v F:body-file:f d:draft:b dry-run:b '
    + 'e:editor:b f:fill:b fill-first:b fill-verbose:b H:head:v l:label:v m:milestone:v '
    + 'no-maintainer-edit:b p:project:v recover:f r:reviewer:v t:title:v w:web:b'),
  'pr comment': COMMENT_FLAGS,
  'pr edit': flagTable('add-assignee:v add-label:v add-project:v add-reviewer:v attach:a B:base:v '
    + 'b:body:v F:body-file:f m:milestone:v remove-assignee:v remove-label:v remove-milestone:b '
    + 'remove-project:v remove-reviewer:v t:title:v'),
  'pr checkout': flagTable('b:branch:v detach:b recurse-submodules:b'),
  'issue comment': COMMENT_FLAGS,
  'issue create': flagTable('a:assignee:v attach:a b:body:v F:body-file:f e:editor:b l:label:v '
    + 'm:milestone:v p:project:v recover:f T:template:v t:title:v type:v w:web:b'),
};
// Writes that take a target: a PR / issue number of the current repo, never a URL or branch.
const GH_NUMBER_TARGET = new Set(['pr comment', 'pr checkout', 'issue comment']);
// A gh write argv read like pflag: its targets, the files it posts, and `bad`, the first flag
// outside `table`. A value flag takes the next word whatever it is (`--title -t 305` targets
// 305); in a short cluster the first value letter (or `=`) takes the rest of the word (`-tF`
// is title "F"); words after `--` are positional.
function ghWriteArgs(rest, table) {
  const out = { targets: [], files: [], attach: [], bad: null };
  for (let i = 0; i < rest.length; i += 1) {
    const x = rest[i];
    if (x === '--') {
      out.targets.push(...rest.slice(i + 1));
      break;
    }
    if (x === '-' || !x.startsWith('-')) {
      out.targets.push(x);
      continue;
    }
    const flags = []; // [flag, inline value?]
    if (x.startsWith('--')) {
      const eq = x.indexOf('=');
      flags.push(eq < 0 ? [x] : [x.slice(0, eq), x.slice(eq + 1)]);
    } else {
      for (let j = 1; j < x.length; j += 1) {
        const f = `-${x[j]}`;
        const tail = x.slice(j + 1);
        if (table[f] === 'b' && !tail.startsWith('=')) {
          flags.push([f]);
        } else {
          flags.push([f, tail ? tail.replace(/^=/, '') : undefined]);
          break;
        }
      }
    }
    for (const [f, inline] of flags) {
      const kind = table[f];
      if (!kind) {
        out.bad = f;
        return out;
      }
      if (kind === 'b') continue;
      const v = inline ?? rest[++i] ?? '';
      // --attach '<file>#<alt>': one `#` at most, so the file part is unambiguous; the whole
      // value is kept too (gh uploads it as is when that path exists).
      if (kind === 'a') {
        out.files.push(v.split('#').length > 2 ? '' : v.split('#')[0]);
        out.attach.push(v);
      }
      if (kind === 'f') out.files.push(v);
    }
  }
  return out;
}
const isGh = (x) => /(^|\/)gh$/.test(x);

// Reason `gh release|run download` may write outside the worktree, or null: only from a
// literal fast-path line (no `cd` before it) run in the worktree, into a -D/--dir/-O/--output
// target whose deepest existing directory resolves (symlinks included) inside the worktree.
function downloadReason(rest, cwd, precise) {
  let real = '';
  try {
    real = realpathSync(cwd);
  } catch {
    real = '';
  }
  if (!precise || !inRoot(real)) return 'gh … download runs only as a plain read line from the worktree';
  const inside = (p) => {
    for (let d = resolve(real, p); ; d = dirname(d)) {
      try {
        return inRoot(realpathSync(d));
      } catch {
        if (d === dirname(d)) return false;
      }
    }
  };
  const bad = rest.some((x, i) => {
    const v = /^(-[DO]|--(dir|output))$/.test(rest[i - 1] ?? '') ? x
      : (/^--(dir|output)=(.*)$/.exec(x)?.[2] ?? /^-[DO](.+)$/.exec(x)?.[1]?.replace(/^=/, ''));
    return v !== undefined && !inside(v);
  });
  return bad ? 'gh … download writes only inside the worktree' : null;
}

// gh resolves its repo from the git repo around cwd: a bare repo or a `.git` file the worker
// writes inside the worktree would aim gh writes elsewhere. True only when, from cwd, both
// the top level and the git dir are the worktree's own (realpaths; false when git fails).
function ownRepo(cwd) {
  const real = (dir, flag) => {
    const { status, out } = gitRun(dir, 'rev-parse', flag);
    try {
      return status === 0 && out ? realpathSync(out) : '';
    } catch {
      return '';
    }
  };
  const top = real(cwd, '--show-toplevel');
  const gitDir = real(cwd, '--absolute-git-dir');
  return Boolean(root) && top === root && gitDir !== '' && gitDir === real(root, '--absolute-git-dir');
}

// Reason the `gh …` argv is refused, or null. `precise`: the line is literal fast-path
// commands only, so the argv is exactly what runs.
function ghReason([, ...args], cwd, precise) {
  let a = args;
  while (/^(-R|--repo)/.test(a[0] ?? '')) a = a.slice(/^(-R|--repo)$/.test(a[0]) ? 2 : 1);
  const [group = '', sub = '', ...rest] = a;
  if (GH_FREE.includes(group)) return null;
  if (group === 'api') {
    return ghApiWrite([sub, ...rest]) ? 'gh api is read-only: GET, no fields, --input, --hostname or method override' : null;
  }
  if (!GH_ALLOW.has(`${group} ${sub}`)) {
    return `gh ${group} ${sub} is not allowed: gh ${[...GH_ALLOW].join(' | ')} | ${GH_FREE.join(' | ')} | api (GET)`;
  }
  if (sub === 'download') return downloadReason(rest, cwd, precise);
  const table = GH_WRITE_FLAGS[`${group} ${sub}`];
  if (table) {
    if (!precise) return `gh ${group} ${sub} runs only as a literal line (no $, redirect or cd)`;
    if (!ownRepo(cwd)) return `gh ${group} ${sub} runs only from inside the worktree's own repo`;
    if (a.length < args.length || rest.some((x) => /^(-[^-]*R|--repo)/.test(x))) {
      return `gh ${group} ${sub} only on the worktree's own repo (no -R/--repo)`;
    }
    const { targets, files, attach, bad } = ghWriteArgs(rest, table);
    if (bad) return `gh ${group} ${sub} ${bad} is not allowed: ${Object.keys(table).join(' ')}`;
    const numberOk = GH_NUMBER_TARGET.has(`${group} ${sub}`) && targets.length <= 1;
    if (targets.length && !(numberOk && /^\d+$/.test(targets[0]))) {
      // pr edit stays on the worker's own PR: point at the form that works.
      if (sub === 'edit') return 'gh pr edit only edits this branch\'s PR: run gh pr edit --body-file <file> with no number';
      return `gh ${group} ${sub} targets only a number of the current repo (no URL, owner/repo or branch)`;
    }
    const exists = (p) => {
      try {
        return Boolean(statSync(p.startsWith('/') ? p : `${cwd}/${p}`)); // the OS resolves `..`
      } catch {
        return false;
      }
    };
    const f = [...files, ...attach.filter(exists)].map((p) => pathReason(p, cwd, true)).find(Boolean);
    if (f) return `gh ${group} ${sub} posts only files of the worktree: ${f}`;
  }
  if (group === 'auth' && rest.some((x) => /^--show-token(=|$)|^-[^-]*t/.test(x))) {
    return 'gh auth status --show-token is not allowed';
  }
  return null;
}

// Programs that run another command. A worker needs none of them (`mise exec --` and `nix
// develop -c` are judged by toolReason), so any of them as a command name refuses the line.
const WRAPPERS = new Set(['builtin', 'caffeinate', 'chrt', 'command', 'doas', 'env', 'eval', 'exec',
  'ionice', 'nice', 'nohup', 'parallel', 'script', 'setsid', 'stdbuf', 'sudo', 'taskset', 'time',
  'timeout', 'unbuffer', 'watch', 'xargs', 'export', 'declare', 'typeset', 'readonly', 'alias']);
const KEYWORDS = new Set(['!', 'if', 'then', 'else', 'elif', 'do', 'while', 'until']);
// The only variables a line may set (RUSTC_WRAPPER, PATH, GIT_*, GH_* … would pick the program).
const ENV_OK = new Set(['UPDATE_GOLDEN', 'CDAMUX_UPDATE_SNAPSHOTS']);
const INTERP = /^(python[\d.]*|perl|ruby|php|lua|osascript)$/;
// Reason a segment of `flat` (split on shell operators; quotes only split more) is refused:
// a VAR=value other than ENV_OK, a wrapper or variable builtin as the command, or cargo
// --config / -Z (a runner or linker runs any program). Null when none.
function segmentReason(flat) {
  for (const seg of flat.split(/[;&|(){}\n]+/)) {
    const w = seg.trim().split(/\s+/);
    let i = 0;
    for (; i < w.length && (KEYWORDS.has(w[i]) || /^[A-Za-z_]\w*=/.test(w[i])); i += 1) {
      const name = w[i].split('=')[0];
      if (!KEYWORDS.has(w[i]) && !ENV_OK.has(name)) return `${name}= is not allowed (only ${[...ENV_OK].join(', ')})`;
    }
    const cmd = (w[i] ?? '').split('/').pop();
    if (WRAPPERS.has(cmd)) return `${cmd} runs another command or sets variables and is not allowed`;
    if (cmd === 'cargo' && w.some((x) => /^--config(=|$)|^-Z/.test(x))) {
      return 'cargo --config / -Z are not allowed (a runner or linker runs any program)';
    }
    const next = w[i + 1] ?? '';
    if (INTERP.test(cmd) && w.slice(i + 1).some((x) => /^-[^-]*[ceE]/.test(x))) {
      return `${cmd} -c / -e runs inline code`;
    }
    if (/^(awk|gawk|mawk|nawk|sed|gsed)$/.test(cmd)) {
      return `${cmd} can run commands (system, e, w); only sed -n <N[,M]>p runs`;
    }
    if (/^(npx|pnpx|bunx)$/.test(cmd) || (/^(npm|pnpm|yarn|bun)$/.test(cmd) && /^(exec|dlx|x)$/.test(next))) {
      return `${cmd} ${next} runs any package`;
    }
    if (cmd === 'git' && next.startsWith('-') && !/^(--version|--help|--no-pager|-P)$/.test(next)) {
      return 'git global options (-c, -C, --exec-path, --git-dir …) are not allowed';
    }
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
  if (isGh(cmd)) return true; // ghReason judges it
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
  // A rewritten remote aims own-repo gh writes and `git push origin` at another repo (the
  // subcommand may follow options: `git remote -v set-url …`).
  if (git && (/\bremote\b[^;&|\n]*\b(add|set-url|rename|remove|rm|set-head|set-branches)\b/.test(flat)
    || /\bconfig\b.*\b(remote\.|url\.|branch\.\S*\.(remote|pushremote)\b)/i.test(flat))) {
    return 'git remote add|set-url|rename|remove and git config remote.* / url.* / '
      + 'branch.*.remote|pushRemote are not allowed';
  }
  if (/push|send-pack|receive-pack/i.test(flat)) return pushReason(t, cwd);
  const cmds = literalCommands(t);
  const precise = Boolean(cmds?.every(literalSafe));
  // `apply` is not a fast-path subcommand, so a precise line only mentions it.
  if (!precise && flat.split(/[;&|(){}\n]+/).some((s) => /^\s*(\S*\/)?git\s+apply(\s|$)/.test(s))) {
    return applyReason(t, cwd);
  }
  // Blunt refusals for any line off the literal fast path.
  if (!precise && /[$`]/.test(t)) return '$ and backticks run only on a literal read line';
  const opted = optedIn(t);
  const seg = precise || opted ? null : segmentReason(flat);
  if (seg) return seg;
  if (!precise && /(^|\s)-(exec|execdir|ok|okdir)(\s|$)/.test(flat)) {
    return 'find -exec / -execdir / -ok / -okdir are not allowed';
  }
  // Every `gh` word starts a gh argv. Unless the line is fast-path commands only, it is split
  // on every character outside [\w./-] (`G=gh`, `xargs gh …`, `runner=["gh","pr",…]`), so
  // the words after a `gh` only refuse more.
  for (const w of precise ? cmds : [flat.split(/[^\w./-]+/)]) {
    const g = w.map((x, i) => (isGh(x) ? ghReason(w.slice(i), cwd, precise) : null)).find(Boolean);
    if (g) return g;
  }
  if (precise || opted) return null;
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
  // A shell, a runner, node or `source` anywhere, or a `./` / `scripts/` path or `.` at a
  // command start.
  if (/(^|[^\w.-])(bash|sh|zsh|dash|ksh|node|mise|nix|source)\b/.test(flat)
    || /(^|[;&|(){}\n`]\s*)(\.\.?\/|scripts\/|\.(\s|$))/.test(t)) {
    const w = t.split(/ +/);
    if (w[0] === 'nix' && w[1] !== 'develop') return nixReason(w, cwd);
    // `nix develop .#<attr> -c …`: the devShell attr is the only word that may hold a `#`.
    const attr = w[0] === 'nix' && NIX_ATTR.test(w[2] ?? '') ? 2 : -1;
    return w.some((a, i) => i !== attr && META.test(a)) ? TOOL_FORM : toolReason(w, cwd);
  }
  return null;
}

// The Codex worker guard (worker-codex-guard.mjs) imports these with the same argv order.
export { inRoot, literalCommands, literalSafe, reason };

let main = false;
try {
  main = realpathSync(process.argv[1] ?? '') === realpathSync(fileURLToPath(import.meta.url));
} catch {
  main = false;
}
if (main) {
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
}
