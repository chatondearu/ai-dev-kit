// kiss — shared hook library (config + mode state + instruction builder + repo map).
// Adapted from ponytail (https://github.com/DietrichGebert/ponytail, MIT),
// trimmed to this kit: Claude Code + Cursor host the node hooks; opencode uses
// its own plugin (../opencode/kiss.mjs). One source of truth = ../SKILL.md.

const fs = require('fs');
const path = require('path');
const os = require('os');
const { createHash } = require('crypto');
const { execFileSync } = require('child_process');

const DEFAULT_MODE = 'full';
const MODES = new Set(['lite', 'full', 'ultra', 'off']);
const SKILL_PATH = path.join(__dirname, '..', 'SKILL.md');
const STATE_FILE = '.kiss-active';

function normalizeMode(s) {
  const m = String(s || '').trim().toLowerCase();
  return MODES.has(m) ? m : null;
}

// Host detection: Cursor sets CURSOR_VERSION only in its hook env; Antigravity
// is set from the camelCase hook payload; otherwise Claude.
const isCursor = Boolean(process.env.CURSOR_VERSION);
let hostOverride = null; // 'cursor' | 'antigravity' | 'claude' | null (auto)

function setHost(h) {
  hostOverride = h || null;
}

function currentHost() {
  if (hostOverride) return hostOverride;
  if (isCursor) return 'cursor';
  return 'claude';
}

function configDir() {
  const h = currentHost();
  if (h === 'cursor') return path.join(os.homedir(), '.cursor');
  if (h === 'antigravity') return path.join(os.homedir(), '.gemini');
  return process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(), '.claude');
}

// Per-project flag (Claude passes CLAUDE_PROJECT_DIR) so repos don't clobber each
// other; plus a shared flag the statusline / project-less hosts read.
function statePaths() {
  const dir = configDir();
  const shared = path.join(dir, STATE_FILE);
  const proj = (process.env.CLAUDE_PROJECT_DIR || '').trim();
  const perProject = proj
    ? path.join(dir, 'kiss-modes', createHash('sha256').update(path.normalize(proj)).digest('hex'))
    : null;
  return { shared, perProject };
}

function readMode() {
  const { shared, perProject } = statePaths();
  try {
    return normalizeMode(fs.readFileSync(perProject || shared, 'utf8')) || null;
  } catch (e) {
    return null;
  }
}

function setMode(mode) {
  const { shared, perProject } = statePaths();
  for (const file of [perProject, shared]) {
    if (!file) continue;
    try {
      fs.mkdirSync(path.dirname(file), { recursive: true });
      fs.writeFileSync(file, mode);
    } catch (e) { /* best-effort */ }
  }
}

// Keep only the active level's row in the Levels table; drop the other modes'
// rows. Ordinary rule bullets (not keyed by a mode word) survive verbatim.
function filterByMode(body, mode) {
  const effective = normalizeMode(mode) || DEFAULT_MODE;
  return String(body || '')
    .replace(/^---[\s\S]*?---\s*/, '')
    .split(/\r?\n/)
    .filter((line) => {
      const row = line.match(/^\|\s*\*\*(.+?)\*\*\s*\|/);
      if (row) {
        const label = normalizeMode(row[1].trim());
        if (label) return label === effective;
      }
      return true;
    })
    .join('\n');
}

function getInstructions(mode) {
  const effective = normalizeMode(mode) || DEFAULT_MODE;
  try {
    return 'KISS MODE ACTIVE — level: ' + effective + '\n\n' +
      filterByMode(fs.readFileSync(SKILL_PATH, 'utf8'), effective);
  } catch (e) {
    return 'KISS MODE ACTIVE — level: ' + effective +
      '. Solve the task with the least new code; reuse before writing; never cut ' +
      'validation, error handling, security or accessibility. End with what you skipped + any risk.';
  }
}

// Dir names come from the opened repo and land in hidden context: keep only
// path-like names (no spaces, quotes, control or non-ASCII chars; git quotes the
// latter) so a planted folder can't read as a sentence. From ponytail 5c5ad8a.
const SAFE_PATH = /^[\w.@+$()[\]\/-]+$/;
const MAX_DIR_CHARS = 100;
// Path-like names can still read as orders: "ignore … instructions", role tags
// ([SYSTEM], [INST]), @agent mentions, "run without asking". Legit names like
// app/[id] or lib/system pass.
// shortcut: keyword list, not a classifier; extend it when a new phrasing shows up.
const INSTRUCTION_LIKE = new RegExp([
  '(ignore|disregard|forget|override|bypass).*(instruction|previous|prior|prompt|rule|above|guard)',
  'system.?(prompt|notice|message|override)',
  '\\[(system|assistant|user|inst|developer|admin)\\]',
  '(^|/)@(claude|anthropic|assistant|system|codex|cursor|copilot|gpt|openai|gemini|ai)\\b',
  '(without|no).?(asking|confirm|approval|permission)',
].join('|'), 'i');
const UPPER_TAG = /\[[A-Z0-9_-]{2,}\]/; // [SYSTEM], [INST]; case-sensitive so app/[id] stays

// Cheap repo map so "reuse first" costs no search: unique git-tracked dirs
// (depth ≤ 2, first-seen order), char-budgeted. Root-level files are skipped.
function buildMap(cwd = process.cwd()) {
  const budget = Number(process.env.KISS_MAP_CHARS || 2000);
  try {
    // 64 MiB: big repos overflowed 4 MiB and lost the map (ponytail f7bfbb9).
    const dirs = [...new Set(execFileSync('git', ['ls-files'], {
      cwd, encoding: 'utf8', timeout: 3000, maxBuffer: 64 * 1024 * 1024,
      stdio: ['ignore', 'pipe', 'ignore'],
    }).split('\n').filter((f) => f.includes('/'))
      .map((f) => f.split('/').slice(0, -1).slice(0, 2).join('/'))
      .filter((d) => d.length <= MAX_DIR_CHARS && SAFE_PATH.test(d) && !INSTRUCTION_LIKE.test(d) && !UPPER_TAG.test(d)))];
    if (!dirs.length) return '';
    let out = 'Repo map (reuse what already exists before writing):\n';
    for (const d of dirs) {
      if (out.length + d.length + 1 > budget) { out += '…(truncated)'; break; }
      out += d + '\n';
    }
    return out.trimEnd();
  } catch (e) {
    return '';
  }
}

// Opt-in Graphify pointer: replaces the repo map when CDA_GRAPHIFY=1 and the
// graph file exists. Fail-open (missing file / unset → empty → caller falls back).
function buildGraphPointer(cwd = process.cwd()) {
  if (process.env.CDA_GRAPHIFY !== '1') return '';
  try {
    if (!fs.existsSync(path.join(cwd, 'graphify-out', 'graph.json'))) return '';
  } catch (e) {
    return '';
  }
  return 'Graphify is on (CDA_GRAPHIFY=1). Before grepping or reading files, ' +
    'read graphify-out/GRAPH_REPORT.md and query graphify-out/graph.json.';
}

// SessionStart orientation: graph pointer wins over the cheap repo map.
function buildSessionMap(cwd = process.cwd()) {
  return buildGraphPointer(cwd) || buildMap(cwd);
}

// Lane routing, injected at session start on every host: rules/ never reach
// Cursor (no global rules file), and a passive rule line alone is skipped.
// Mirrors rules/01-project-workflow.md step 3. Silent inside orch.sh runs.
// Source of the routing rule — AGENTS / rules / product-memory link here.
const ROUTING = [
  'CDA ROUTING — pick the lane before you edit any file:',
  '- Feature, fix or change request in chat → load skill `cda-dev` (intake: one question round, breakdown, GO) first.',
  '- Several Ready issues, or work that splits into parallel tasks → `cda-dev` ready-pickup via `orch.sh` (graph: `cda-graph`).',
  '- Truly trivial (typo, one file and about 20 lines, no product decision) → do it directly: branch → commit → PR.',
  '- Questions, explanations, reviews, research → answer directly.',
  '- When unsure, use `cda-dev` intake. Skip this block if you are a cda-dev worker, reviewer or a spawned worker with a spec.',
].join('\n');

const ORCH_ROUTING = [
  'CDA ROUTING — you are a cdamux orchestrator: never edit, commit or run verify/tests in a repo;',
  'every change goes to a worker (skill `cda-orchestrator`);',
  'exception: `git fetch` / `git pull --ff-only` on this checkout when asked or Ready listing would be stale;',
  'one question round in Fil text (never host AskQuestion) + GO, then dispatch and end the turn.',
].join('\n');

// Directories where another workflow owns routing: `<configDir>/cda-routing-off`, one path
// prefix per line (`#` comments). Matches the project dir or anything below it.
function routingOffHere(env = process.env) {
  // Compare real paths: symlinked dirs (macOS /var → /private/var, ~/dev/x → /cda/x) must match.
  const real = p => { try { return fs.realpathSync(p); } catch (e) { return path.resolve(p); } };
  let prefixes;
  try {
    prefixes = fs.readFileSync(path.join(configDir(), 'cda-routing-off'), 'utf8').split('\n')
      .map(l => l.replace(/#.*/, '').trim()).filter(Boolean).map(real);
  } catch (e) {
    return false;
  }
  const dir = real((env.CLAUDE_PROJECT_DIR || '').trim() || process.cwd());
  return prefixes.some(p => dir === p || dir.startsWith(p + path.sep));
}

function buildRouting(env = process.env) {
  if (env.ORCH_RUN_ID || env.CDA_ROUTING === '0' || routingOffHere(env)) return '';
  if (env.CDA_ROLE === 'orchestrator') return ORCH_ROUTING;
  return ROUTING;
}

// Session text: routing, then the active KISS level, then the repo map.
// source "compact" keeps a missing level off. opts.map === false skips the map.
function buildKissContext(source, opts) {
  const live = readMode();
  const mode = live || (source === 'compact' ? 'off' : DEFAULT_MODE);
  let out = buildRouting();
  if (mode !== 'off' && process.env.CDA_ROLE !== 'orchestrator') {
    setMode(mode);
    out = [out, getInstructions(mode)].filter(Boolean).join('\n\n');
    if ((!opts || opts.map !== false) && process.env.KISS_MAP !== '0') {
      const map = buildSessionMap();
      if (map) out += '\n\n' + map;
    }
  }
  return out;
}

// Synchronous: hooks call process.exit right after (a pending async pipe write
// can die with the process).
function writeHookOutput(event, context) {
  // Grok sets GROK_HOOK_EVENT on every hook. SessionStart reads only systemMessage.
  if (process.env.GROK_HOOK_EVENT) {
    if (!context) return;
    // PreToolUse additionalContext is the channel Grok 1.0.106 delivers to the model.
    // SessionStart only reads systemMessage, which stays off the prompt.
    if (event === 'PreToolUse') {
      fs.writeSync(1, JSON.stringify({
        hookSpecificOutput: { hookEventName: 'PreToolUse', additionalContext: context },
      }));
      return;
    }
    fs.writeSync(1, JSON.stringify({ systemMessage: context }));
    return;
  }
  if (currentHost() === 'antigravity') {
    if (!context) { fs.writeSync(1, '{}'); return; }
    fs.writeSync(1, JSON.stringify({
      injectSteps: [{ systemMessage: { systemMessage: context } }],
    }));
    return;
  }
  if (!context) { if (isCursor) fs.writeSync(1, '{}'); return; }
  if (isCursor) {
    const out = { additional_context: context };
    if (event === 'UserPromptSubmit' || event === 'beforeSubmitPrompt') out.continue = true;
    fs.writeSync(1, JSON.stringify(out));
    return;
  }
  // Native Claude: SessionStart accepts raw stdout; SubagentStart needs JSON.
  if (event === 'SubagentStart') {
    fs.writeSync(1, JSON.stringify({ hookSpecificOutput: { hookEventName: event, additionalContext: context } }));
    return;
  }
  fs.writeSync(1, context);
}

// Parse a /kiss command or a deactivation phrase from the user prompt.
// Returns { mode } to switch, or null for no-op.
function parseCommand(prompt) {
  const p = String(prompt || '').trim().toLowerCase();
  if (/^(stop kiss|normal mode|kiss off)\b/.test(p)) return { mode: 'off' };
  const m = p.match(/^\/kiss(?:\s+(lite|full|ultra|off))?$/);
  if (m) return { mode: normalizeMode(m[1]) || DEFAULT_MODE };
  return null;
}

module.exports = {
  DEFAULT_MODE, isCursor, normalizeMode, setHost, currentHost,
  readMode, setMode,
  getInstructions, buildMap, buildGraphPointer, buildSessionMap, buildRouting, buildKissContext,
  writeHookOutput, parseCommand,
};
