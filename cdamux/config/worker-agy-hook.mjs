#!/usr/bin/env node
// Antigravity worker hook (ADR-019 amendment 2026-12-08 (e)): the `PreToolUse` hook of a cdamux
// `agy` worker, rendered into the worker's own ~/.gemini/config/hooks.json (read-only in the
// cdamux OS sandbox) as
//   node worker-agy-hook.mjs <web 0|1> <guard argv: node worker-codex-guard.mjs …>
// It answers on stdout with {"decision": "allow" | "deny", "reason"} (antigravity.google/docs/
// hooks.md); every path that is not a clear allow is a deny.
// - run_command: the command goes through the worker guard (the Claude allowlist + push
//   guard); a guard that fails or times out denies;
// - web tools: only with --web; file tools: allowed (the sandbox confines them);
// - anything else (MCP, terminal input, browser, unknown): denied.
// UNVERIFIED against a live agy (docs of 2026-12-08): the args field names of run_command,
// the web fetch tool name, and what agy does when this hook crashes (fail-open assumed:
// settings.json repeats the allowlist as `command(…)` rules).
import { readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';

const [web, ...guard] = process.argv.slice(2);
const FILE_TOOLS = new Set(['read_file', 'write_file', 'edit_file', 'view_file', 'view_file_outline', 'view_code_item',
  'list_dir', 'grep_search', 'find_by_name', 'codebase_search', 'write_to_file', 'replace_file_content',
  'multi_replace_file_content', 'command_status', 'invoke_subagent']);
const WEB_TOOLS = new Set(['search_web', 'read_url', 'read_url_content', 'view_content_chunk']);

// Why the call `name(args)` from `cwd` may not run, or null.
function reason(name, args, cwd) {
  if (name === 'run_command') {
    const command = args?.command ?? args?.CommandLine ?? args?.commandLine;
    if (typeof command !== 'string' || !command.trim()) return 'no command in the run_command call';
    const workdir = args?.cwd ?? args?.Cwd ?? args?.workdir;
    const input = JSON.stringify({ tool_name: 'Bash', tool_input: { command, workdir }, cwd: String(cwd || process.cwd()) });
    if (!guard.length) return 'no worker guard';
    const r = spawnSync(guard[0], guard.slice(1), { input, encoding: 'utf8', timeout: 25000 });
    return r.status === 0 ? null : String(r.stderr || r.stdout || r.error || 'worker guard failed').trim();
  }
  if (WEB_TOOLS.has(name)) return web === '1' ? null : `${name} needs --web`;
  return FILE_TOOLS.has(name) ? null : `${name || 'this tool'} is not available to workers`;
}

let why;
try {
  const input = JSON.parse(readFileSync(0, 'utf8'));
  const call = input?.toolCall ?? {};
  why = reason(String(call.name ?? ''), call.args, input?.cwd);
} catch {
  why = 'no hook payload';
}
process.stdout.write(`${JSON.stringify(why ? { decision: 'deny', reason: `cdamux worker guard: ${why}` } : { decision: 'allow' })}\n`);
