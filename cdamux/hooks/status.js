#!/usr/bin/env node
// cdamux — status adapter for Claude / Cursor / Codex hooks (ADR-011 §3 + §4, ADR-018).
// Maps lifecycle events → `cdamux state append agents <id> {"status":…,"turn":…}`.
// `turn` (`running` from prompt submit / permission request, `ended` at turn end) is never
// sticky: `cdamux msg` types its wake line only into a pane whose turn ended.
// Message bodies never reach a pane: a Claude turn end with unread messages blocks the
// stop and hands them over as the reason; a prompt submit injects them; both ack them.
// A Claude orchestrator gets them only on the wake line: any other prompt (human, `say`)
// gets one unacked digest line, and its turn end hands over only `ask` / `error` (ADR-023
// rules 2–3, `turn_kind` on the record). Workers are unchanged.
// Other clients on these events (codex) keep the unacked digest: `msg read --ack` is theirs.
// A turn end holds `done` / `report` lines that are not due yet (`cdamux msg due`).
// Only the pane's top-level CLI has effects: a nested `claude -p` (tool call) inherits the
// agent id and must not take the parent's inbox nor flip its status / turn.
// Turn end of an orchestrator also records its reply in the events feed (docs/events.md;
// a tool-only stop with no assistant prose becomes a `status` item, never a `reply`),
// and pastes the next queued `cdamux say` prompt (docs/say.md).
// Hand-over decisions go to the production hook log `$CDAMUX_HOME/logs/hooks.log`.
// Fail-open, local, fast; no-op without CDAMUX_AGENT_ID / @cdamux_id or without
// `cdamux` on PATH. Stickiness: done/error/blocked stay until the next `working`.
//
// Cursor: sessionStart/sessionEnd → idle (`turn: exited` on sessionEnd);
// beforeSubmitPrompt and pre-exec permission hooks → working/`turn: running` when
// fired (cannot inject context — see docs); stop → idle + followup_message digest
// (`turn` stays running when a followup is queued; ended when the turn ends).
// Print-mode (`cursor-agent -p`) may omit beforeSubmitPrompt — pre-exec still marks
// running when tools fire. postToolUse lifts idle → working and `turn` to `running`.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');
const {
  setAgentState,
  readAgentStatus,
  readAgentField,
  recordReply,
  drainSay,
  resolveAgentId,
  unreadDigest,
  takeUnread,
  formatMessages,
  hookLog,
  inboxDue,
  isTopLevelHook,
  readUnreadMessages,
  takeStopBlock,
  turnKind,
  digestLine,
  logToolCall,
  stateDir,
} = require('./ledger');

const MAP = {
  UserPromptSubmit: 'working',
  beforeSubmitPrompt: 'working',
  PreInvocation: 'working',
  Stop: 'idle',
  stop: 'idle',
  PostInvocation: 'idle',
  SessionStart: 'idle',
  sessionStart: 'idle',
  SessionEnd: 'idle',
  sessionEnd: 'idle',
  PermissionRequest: 'needs_input',
};

// Cursor has no Trust/Auto-review hook (docs: permission events are preToolUse /
// beforeShellExecution / beforeMCPExecution / beforeReadFile). needs_input stays
// the pane heuristic. The hook never answers `allow` for the user. "No opinion" is no
// output + exit 1: the docs define no neutral answer, exit 0 with no output is undefined
// (Agents Window: a malformed response blocks; terminal UI: exit 0 allows), and a
// non-zero exit other than 2 is "hook failed, action proceeds" in both
// (docs.grok.com/build/agents-window/hooks, /build/features/hooks; `failClosed` unset).
// Only a cdamux worker gets a `deny` (+ exit 2), see workerDenial.
const CURSOR_PERM = /^(preToolUse|beforeShellExecution|beforeMCPExecution|beforeReadFile)$/;
// Files a worker never reads (same as the Claude worker deny list, ADR-019).
const SECRET_DIRS = ['.ssh', '.gnupg', '.aws', '.config/gh'];

let event = '';
let answered = false;
let antigravity = false;
let denied = false;

// Synchronous: printed before any slower step, so a hook killed later still hands it over.
function writeJson(obj) {
  answered = true;
  fs.writeSync(1, JSON.stringify(obj) + '\n');
}

// What each client expects from a hook that does nothing.
function writeNoop(name) {
  if (name === 'beforeSubmitPrompt') writeJson({ continue: true });
  else if (name === 'Stop' && antigravity) writeJson({ decision: 'allow' });
  else if (/^(stop|sessionStart|sessionEnd|postToolUse|postToolUseFailure)$/.test(name)) writeJson({});
}

// `working` only from idle / unset: sticky done/error/blocked (open ask) must survive.
// `turn` is not sticky; written only when it changes (postToolUse fires per tool).
function liftIdle() {
  const id = resolveAgentId(process.env);
  const cur = readAgentStatus(process.env, id);
  const status = !cur || cur === 'idle' ? 'working' : null;
  const turn = readAgentField(process.env, id, 'turn') === 'running' ? null : 'running';
  setAgentState(process.env, status, turn);
}

// Best-effort guard of a Cursor worker (ADR-019 amendment 2026-12-07 (b); not a boundary:
// the worker can rewrite its record or these files): why this pre-exec event is denied,
// or null (no opinion). A cdamux worker's shell commands go through the push guard with
// the arguments `worker spawn` wrote to `settings/<host>.guard.json`; MCP tools and secret
// dirs are refused, and tools named *web* unless spawned with web. Once the session is
// known to be a worker, any failure denies. Runs before the top-level check: a nested CLI
// of a worker inherits its agent id and is guarded too.
function workerDenial(input) {
  const id = resolveAgentId(process.env);
  if (!id) return null;
  let rec;
  try {
    rec = JSON.parse(fs.readFileSync(path.join(stateDir(process.env, 'agents'), `${id}.json`), 'utf8'));
  } catch (e) {
    return null; // shortcut: no readable record, not known as a worker; fails open
  }
  if (!rec || rec.role !== 'worker') return null;
  try {
    if (event === 'beforeMCPExecution') return 'MCP tools are not on the worker allowlist';
    if (event === 'beforeReadFile') {
      const p = path.resolve(String(input.file_path || ''));
      // A link in the worktree to ~/.ssh is still ~/.ssh: compare real paths too.
      const real = (f) => {
        try {
          return fs.realpathSync(f);
        } catch (e) {
          return f; // missing: judge the path as given
        }
      };
      const homes = [os.homedir(), real(os.homedir())];
      const secret = [p, real(p)].some((f) => homes.some((h) => SECRET_DIRS.some((d) => f.startsWith(path.join(h, d) + path.sep))));
      return secret ? `${p} is outside what a worker may read` : null;
    }
    if (event === 'preToolUse') {
      if (rec.web !== true && /web/i.test(String(input.tool_name || ''))) {
        return 'web tools are off for this worker (no --web)';
      }
      // A shell tool seen here too: guarded even if beforeShellExecution never fires.
      const cmd = input.tool_input && input.tool_input.command;
      return typeof cmd === 'string' ? guardShell(rec, cmd, input.cwd) : null;
    }
    return guardShell(rec, input.command, input.cwd);
  } catch (e) {
    return 'worker guard failed to run';
  }
}

// The push guard's verdict on shell command `cmd` of worker `rec` (throws when it cannot
// be judged: the caller denies).
function guardShell(rec, cmd, cwd) {
  if (typeof cmd !== 'string' || !cmd.trim()) return 'worker guard: no command in the hook payload';
  const host = String(rec.host || '');
  if (!host || host.includes('/')) return 'worker guard: no host on the agent record';
  const g = JSON.parse(fs.readFileSync(path.join(stateDir(process.env, 'settings'), `${host}.guard.json`), 'utf8'));
  // `argv`: `<cda-hook> push-guard <own> <default> <worktree> <kit>` (absolute binary path).
  if (!Array.isArray(g.argv) || typeof g.argv[0] !== 'string' || !path.isAbsolute(g.argv[0])) {
    return 'worker guard: no guard argv in the guard file';
  }
  const payload = { tool_name: 'Bash', tool_input: { command: cmd }, cwd: cwd || process.cwd() };
  const r = spawnSync(g.argv[0], g.argv.slice(1).map(String), { input: JSON.stringify(payload), encoding: 'utf8', timeout: 4000 });
  if (r.status === 0) return null;
  return (r.stderr || '').trim() || 'worker push guard failed to run';
}

function deny(why) {
  denied = true;
  writeJson({ permission: 'deny', user_message: why, agent_message: why });
  process.stderr.write(`${why}\n`);
  hookLog(process.env, resolveAgentId(process.env), 'worker_guard_deny', { event });
}

function main() {
  const input = JSON.parse(fs.readFileSync(0, 'utf8'));
  event = input.hook_event_name || input.hookEventName || input.event || '';
  antigravity = Boolean(input.hookEventName) && !input.hook_event_name;
  if (CURSOR_PERM.test(event)) {
    const why = workerDenial(input);
    // Exit now: a hook killed at Cursor's timeout fails open.
    if (why) return deny(why);
  }
  // Claude fires this before every tool call in every session: leave non-cdamux panes
  // before the tmux / ps walk of isTopLevelHook.
  if (event === 'PreToolUse' && !process.env.CDAMUX_AGENT_ID) return;
  if (!isTopLevelHook(process.env)) {
    writeNoop(event);
    return;
  }
  if (event === 'PreToolUse') {
    logToolCall(process.env, input.tool_name, input.tool_input);
    return;
  }
  let status = MAP[event];
  if (event === 'postToolUse' || event === 'postToolUseFailure' || CURSOR_PERM.test(event)) {
    if (event === 'postToolUse') logToolCall(process.env, input.tool_name, input.tool_input);
    liftIdle();
    writeNoop(event);
    return;
  }
  // Claude also fires Notification as `idle_prompt` ~60 s after a turn ends; only a
  // permission prompt means needs_input (older payloads have no type: match the text).
  if (event === 'Notification') {
    const type = input.notification_type;
    const perm = type ? type === 'permission_prompt' : /permission/i.test(input.message || '');
    if (perm) status = 'needs_input';
  }
  const id = resolveAgentId(process.env);
  const claude = readAgentField(process.env, id, 'client') === 'claude';
  // Claude turn end with unread messages: keep the turn going and hand them over (Q21).
  // Taken (acked) before `turn: ended` is written, so nothing typed lands mid-turn; a line
  // appended after this read is left to the `msg wake` backstop. At most MAX_STOP_BLOCKS
  // in a row; then the turn ends and the rest waits for the wake line.
  // Wake policy per kind (ADR-018 amendment 2026-12-07): a turn end whose unread lines are
  // only `done` / `report` not due yet hands nothing over, so they start no turn of their
  // own; the `msg wake` backstop types the wake line once they are due.
  // A Claude orchestrator's turn started by a human or `say` prompt (ADR-023 rule 3) hands
  // over only when an `ask` / `error` is unread (then the whole inbox rides, one cursor);
  // every other kind waits for the waker, due or not. Workers, a wake turn, an unknown kind
  // and other clients keep the per-kind wake policy above.
  const owner = claude && readAgentField(process.env, id, 'role') === 'orchestrator';
  const turnEnd = event === 'Stop' || event === 'stop';
  const pending = turnEnd ? readUnreadMessages(process.env, id) : [];
  const lastKind = event === 'Stop' && owner ? readAgentField(process.env, id, 'turn_kind') : null;
  const ownerTurn = lastKind === 'human' || lastKind === 'say';
  const urgent = (m) => m.kind === 'ask' || m.kind === 'error';
  const held = pending.length > 0
    && (ownerTurn ? !pending.some(urgent) : !inboxDue(process.env, id, pending));
  if (held) {
    hookLog(process.env, id, 'handover_held', { unread: pending.length, ...(ownerTurn && { turn_kind: lastKind }) });
  }
  const unread = event === 'Stop' && claude && !held ? pending.length : 0;
  if (unread && !takeStopBlock(process.env, !!input.stop_hook_active)) {
    hookLog(process.env, id, 'stop_block_cap', { unread });
  } else if (unread) {
    const msgs = takeUnread(process.env);
    if (msgs.length) {
      writeJson({ decision: 'block', reason: formatMessages(msgs) });
      hookLog(process.env, id, 'stop_handover', { ids: msgs.map((m) => m.id) });
      recordReply(process.env, input);
      return;
    }
    hookLog(process.env, id, 'handover_ack_failed', { unread });
  }
  const digest = (event === 'stop' || !claude) && !held ? unreadDigest(process.env) : '';
  if (event === 'stop' && digest && (Number(input.loop_count) || 0) === 0) {
    liftIdle();
    status = null;
  }
  let turn = null;
  if (status === 'working' || status === 'needs_input') turn = 'running';
  if (status === 'idle' && /^(Stop|stop)$/.test(event)) turn = 'ended';
  // The CLI exited; its pane may be a shell now: never type into it.
  if (/^(SessionEnd|sessionEnd)$/.test(event)) turn = 'exited';
  const kind = event === 'UserPromptSubmit' && owner ? turnKind(input.prompt) : null;
  setAgentState(process.env, status, turn, kind && { turn_kind: kind });
  if (event === 'Stop' || event === 'stop') recordReply(process.env, input);
  // Not when a Cursor stop queued a followup (status null): that turn is still running.
  if (status === 'idle' && (event === 'Stop' || event === 'stop')) drainSay(process.env);

  if (event === 'beforeSubmitPrompt') {
    // Cursor cannot inject additional_context here (continue / user_message only).
    writeJson({ continue: true });
    return;
  }
  if (event === 'UserPromptSubmit' || (event === 'Stop' && !claude && !antigravity && !input.stop_hook_active)) {
    // Claude: bodies injected and acked; an orchestrator gets them only on the wake line,
    // any other prompt one digest line that acks nothing (ADR-023 rule 2). Other clients
    // keep the unacked digest.
    const msgs = claude && (!owner || kind === 'wake') ? takeUnread(process.env) : [];
    const own = owner ? digestLine(readUnreadMessages(process.env, id)) : digest;
    const context = msgs.length ? formatMessages(msgs) : own;
    if (context) {
      writeJson({ hookSpecificOutput: { hookEventName: event, additionalContext: context } });
      if (msgs.length) hookLog(process.env, id, 'prompt_handover', { event, ids: msgs.map((m) => m.id) });
      else hookLog(process.env, id, 'digest', { event, ...(kind && { turn_kind: kind }) });
    }
    return;
  }
  if (event === 'Stop') {
    // Antigravity Stop requires `decision`; any value other than continue allows stop.
    if (antigravity) writeJson({ decision: 'allow' });
    return;
  }
  if (event === 'stop') {
    // Cursor stop: followup_message continues the turn. Cap at first auto-loop.
    const loop = Number(input.loop_count) || 0;
    if (digest && loop === 0) {
      writeJson({ followup_message: digest });
      hookLog(process.env, id, 'followup_digest');
    } else {
      writeJson({});
    }
    return;
  }
  if (event === 'sessionStart' || event === 'sessionEnd') {
    writeJson({});
  }
}

try { main(); } catch (e) { /* fail-open */ }
if (!answered) writeNoop(event);
// Cursor pre-exec: exit 2 blocks whatever it makes of the JSON; exit 1 is "no opinion".
process.exit(denied ? 2 : CURSOR_PERM.test(event) ? 1 : 0);
