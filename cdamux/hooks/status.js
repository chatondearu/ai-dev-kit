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
const crypto = require('crypto');
const fs = require('fs');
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
  kickTick,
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
// the pane heuristic. Empty or invalid output on these events blocks the action.
const CURSOR_PERM = /^(preToolUse|beforeShellExecution|beforeMCPExecution|beforeReadFile)$/;

let event = '';
let answered = false;
let antigravity = false;

// Synchronous: printed before any slower step, so a hook killed later still hands it over.
function writeJson(obj) {
  answered = true;
  fs.writeSync(1, JSON.stringify(obj) + '\n');
}

// What each client expects from a hook that does nothing.
function writeNoop(name) {
  if (name === 'beforeSubmitPrompt') writeJson({ continue: true });
  else if (CURSOR_PERM.test(name)) writeJson({ permission: 'allow' });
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

// One `tool` line per worker tool call: name plus a hash of the input, never the input
// itself. The stuck detector (cdamux `state tick`, ADR-023 guard 6b) counts identical
// consecutive ones; the kick makes it run while a looping worker is the only one active.
function logToolCall(input) {
  const id = resolveAgentId(process.env);
  if (!input.tool_name || readAgentField(process.env, id, 'role') !== 'worker') return;
  const sig = crypto.createHash('sha1')
    .update(`${input.tool_name}\0${JSON.stringify(input.tool_input ?? null)}`)
    .digest('hex')
    .slice(0, 12);
  hookLog(process.env, id, 'tool', { tool: String(input.tool_name).slice(0, 64), sig });
  kickTick(process.env);
}

function main() {
  const input = JSON.parse(fs.readFileSync(0, 'utf8'));
  event = input.hook_event_name || input.hookEventName || input.event || '';
  antigravity = Boolean(input.hookEventName) && !input.hook_event_name;
  // Claude fires this before every tool call in every session: leave non-cdamux panes
  // before the tmux / ps walk of isTopLevelHook.
  if (event === 'PreToolUse' && !process.env.CDAMUX_AGENT_ID) return;
  if (!isTopLevelHook(process.env)) {
    writeNoop(event);
    return;
  }
  if (event === 'PreToolUse') {
    logToolCall(input);
    return;
  }
  let status = MAP[event];
  if (event === 'postToolUse' || event === 'postToolUseFailure' || CURSOR_PERM.test(event)) {
    if (event === 'postToolUse') logToolCall(input);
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
process.exit(0);
