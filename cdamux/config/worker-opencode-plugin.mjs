// OpenCode worker plugin (ADR-019 amendment 2026-12-08 (d)), rendered by cdamux into
// $CDAMUX_HOME/sandbox/<host>/guard/opencode-plugin/ (readable, not writable in the sandbox)
// and loaded through the worker's OPENCODE_CONFIG `plugins`. The cdamux OS sandbox confines
// writes, reads and network; this plugin adds the command allowlist and the status hooks:
// - shell: every call spawns the worker guard (`cda-hook codex-guard`: the Claude allowlist +
//   push guard); a guard that fails, times out or is missing denies the call;
// - webfetch / websearch: only with --web; any tool not listed below (MCP, unknown): denied;
// - session events: the cdamux status hooks, through the sandbox broker.
// UNVERIFIED against a live OpenCode (docs and `dev` source of 2026-12-08, v2.4.6): the
// plugin shape `{ id, setup(ctx) }` (`Plugin.define` from "@opencode/plugin" returns it),
// a throw in `execute.before` rejecting the call, the event and payload field names.
import { spawnSync } from 'node:child_process';

const GUARD = __GUARD_ARGV__;
const CDAMUX = __CDAMUX__;
const WEB = __WEB__;
const SHELL = new Set(['shell', 'bash']);
const WEB_TOOLS = new Set(['webfetch', 'websearch']);
// Built-in tools the sandbox confines (reads, sub-agents that load this same plugin).
const ALLOWED = new Set(['read', 'glob', 'grep', 'list', 'question', 'skill', 'subagent', 'task', 'todowrite', 'todoread']);
// Writes go through the guard too (worktree only, Fluffmind mapped folder: ADR-019 amendment
// 2026-12-16). Arg names UNVERIFIED (OpenCode `filePath` / `patchText`): a call naming no
// path or patch is denied.
const WRITE = new Set(['edit', 'write']);
const PATCH = new Set(['patch', 'apply_patch']);

// The worker guard's verdict on a Claude-shaped call: null when it exits 0.
function guard(toolName, toolInput, cwd) {
  const input = JSON.stringify({ tool_name: toolName, tool_input: toolInput, cwd: String(cwd || process.cwd()) });
  const r = spawnSync(GUARD[0], GUARD.slice(1), { input, encoding: 'utf8', timeout: 30000 });
  return r.status === 0 ? null : String(r.stderr || r.stdout || r.error || 'worker guard failed').trim();
}

// Why the call of `tool` with `args` (working dir `cwd`) may not run, or null.
export function reason(tool, args, cwd) {
  const name = String(tool ?? '').toLowerCase();
  if (SHELL.has(name)) {
    const command = args?.command;
    if (typeof command !== 'string' || !command.trim()) return 'no command in the shell call';
    return guard('Bash', { command, workdir: args?.workdir ?? args?.cwd }, cwd);
  }
  if (WRITE.has(name)) {
    const file = args?.filePath ?? args?.file_path ?? args?.path;
    if (typeof file !== 'string' || !file) return `no file path in the ${name} call`;
    return guard('Write', { file_path: file }, cwd);
  }
  if (PATCH.has(name)) {
    const patch = args?.patchText ?? args?.patch ?? args?.input;
    if (typeof patch !== 'string' || !patch.trim()) return `no patch in the ${name} call`;
    return guard('apply_patch', { command: patch }, cwd);
  }
  if (WEB_TOOLS.has(name)) return WEB ? null : `${name} needs --web`;
  return ALLOWED.has(name) ? null : `${name || 'this tool'} is not available to workers`;
}

// The cdamux session hook `name` (`cda-hook status|session-start` through the broker) with a
// Claude-shaped payload (best effort).
function status(name, payload) {
  spawnSync(CDAMUX, ['worker', 'broker-hook', name], { input: JSON.stringify(payload), encoding: 'utf8', timeout: 5000 });
}

// Status hook call for an OpenCode event, or null: top-level session only.
export function statusCall(event, mainId) {
  const p = event?.properties ?? event?.data ?? {};
  const id = p.sessionID ?? p.info?.id;
  switch (event?.type) {
    case 'session.created':
      return p.info?.parentID ? null : ['session-start', { hook_event_name: 'SessionStart', session_id: id }];
    case 'session.status':
      return id === mainId && p.status?.type === 'busy' ? ['status', { hook_event_name: 'UserPromptSubmit', session_id: id }] : null;
    case 'session.idle':
    case 'session.execution.failed':
    case 'session.execution.interrupted':
      return id === mainId ? ['status', { hook_event_name: 'Stop', session_id: id }] : null;
    case 'permission.asked':
      return ['status', { hook_event_name: 'Notification', session_id: id }];
    default:
      return null;
  }
}

export default {
  id: 'cdamux-worker-guard',
  async setup(ctx) {
    ctx.tool.hook('execute.before', async (event) => {
      const why = reason(event?.tool ?? event?.name ?? event?.toolID, event?.input ?? event?.args, event?.cwd);
      if (why) throw new Error(`cdamux worker guard: ${why}`);
    });
    const stop = new AbortController();
    (async () => {
      let mainId;
      const types = ['session.created', 'session.status', 'session.idle', 'session.execution.failed',
        'session.execution.interrupted', 'permission.asked'];
      try {
        for await (const event of ctx.event.subscribe({ types, signal: stop.signal })) {
          const info = event?.properties?.info ?? event?.data?.info;
          if (event?.type === 'session.created' && !info?.parentID && !mainId) mainId = info?.id;
          const call = statusCall(event, mainId);
          if (call) status(...call);
        }
      } catch {
        // Status is best effort; the guard above does not depend on it.
      }
    })();
    return () => stop.abort();
  },
};
