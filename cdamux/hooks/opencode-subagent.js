// cdamux — opencode plugin, thin (PRD-533 Q3a): hands each session event and each tool call
// of a cdamux session to `cda-hook subagent opencode`, which writes the sub-agent ledger
// (cdamux/docs/subagents.md), the main session id (ADR-009), the status (ADR-011 §3), the
// `cdamux say` drain (docs/say.md) and the stuck-detector tool log (ADR-023 6b). This file
// only keeps the state that binary hands back between calls. ESM, as opencode loads plugins.
// Fail-open: errors are swallowed; local only.
// Enable: install.sh --cdamux-hooks (cdamux-hooks wire) links it into ~/.config/opencode/plugins/.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

// CDA_HOOK, else the `cda-hook` link next to the real file (cdamux-hooks wire / the Nix
// package put it there), else PATH.
const dir = path.dirname(fs.realpathSync(fileURLToPath(import.meta.url)));
const CDA_HOOK = process.env.CDA_HOOK || (fs.existsSync(path.join(dir, 'cda-hook')) ? path.join(dir, 'cda-hook') : 'cda-hook');
// opencode emits every streamed part as an event: spawn only for these.
const EVENTS = new Set(['session.created', 'session.status', 'session.idle', 'session.error', 'session.deleted']);

export const CdamuxSubagent = async () => {
  let state = {};
  const call = (payload) => {
    try {
      const r = spawnSync(CDA_HOOK, ['subagent', 'opencode'], { input: JSON.stringify({ ...payload, state }), encoding: 'utf8', timeout: 5000 });
      if (r.status === 0 && r.stdout.trim()) state = JSON.parse(r.stdout);
    } catch (e) { /* fail-open */ }
  };
  return {
    event: async ({ event } = {}) => {
      if (!event || !EVENTS.has(event.type)) return;
      // Keep the main id even if the call below times out (session id + status can be slow).
      const info = event.type === 'session.created' && event.properties && event.properties.info;
      if (info && info.id && !info.parentID) state = { ...state, main: info.id };
      call({ event });
    },
    'tool.execute.before': async (input, output) => {
      if (process.env.CDAMUX_AGENT_ID) call({ tool: input && input.tool, args: output && output.args });
    },
  };
};
