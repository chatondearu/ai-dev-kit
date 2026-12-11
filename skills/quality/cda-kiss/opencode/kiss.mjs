// kiss — OpenCode plugin, thin (PRD-533 Q3a). Injects the KISS ruleset into every chat's
// system prompt at the active level and toggles the level on /kiss, both through
// `cda-hook kiss opencode-system|opencode-mode` (the text comes from ../SKILL.md, one
// source of truth). Adapted from ponytail (https://github.com/DietrichGebert/ponytail, MIT).
// Fail-open: no cda-hook, no text.
//
// Enable in opencode.json:  { "plugins": ["./kiss.mjs"] }  (or drop it in
// ~/.config/opencode/plugin/). install.sh links it there for you.

import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

// Resolve the REAL path first: opencode loads this via a symlink from its plugin dir, and
// `..` must resolve against the kit, not the symlink location.
const SKILL = path.join(path.dirname(fs.realpathSync(fileURLToPath(import.meta.url))), '..', 'SKILL.md');
// The cda-hook install.sh resolved (or built), else CDA_HOOK, else PATH.
const KIT_BIN = path.join(process.env.XDG_STATE_HOME || path.join(os.homedir(), '.local', 'state'), 'cda', 'bin', 'cda-hook');
const CDA_HOOK = fs.existsSync(KIT_BIN) ? KIT_BIN : (process.env.CDA_HOOK || 'cda-hook');

function kiss(args) {
  try {
    const r = spawnSync(CDA_HOOK, ['kiss', ...args], { encoding: 'utf8', timeout: 5000 });
    return r.status === 0 ? r.stdout : '';
  } catch (e) {
    return '';
  }
}

// Routing stays on when the KISS level is off. Orchestrator: routing only.
const systemText = () => kiss(['opencode-system', SKILL]);
// Bare /kiss turns it on (or keeps the level); /kiss <level|off> sets it.
const persistMode = (args) => { kiss(['opencode-mode', String(args == null ? '' : args)]); };

function addRuleset(event) {
  const text = systemText();
  if (text) event.system.push({ type: 'text', text });
}

export default {
  id: 'kiss',

  async setup(ctx) {
    await ctx.command.transform((editor) => {
      editor.add({
        name: 'kiss',
        description: 'Toggle the KISS code-attitude level (lite|full|ultra|off).',
        execute: async ({ sessionID, prompt, delivery }) => {
          persistMode(prompt.text);
          await ctx.session.prompt({ ...prompt, sessionID, text: prompt.text, delivery });
        },
      });
    });
    await ctx.session.hook('context', addRuleset);
    await ctx.session.hook('compaction', addRuleset);
  },

  // OpenCode V1 fallback.
  async server() {
    return {
      'experimental.chat.system.transform': async (_input, output) => {
        const instructions = systemText();
        if (!instructions) return;
        if (output.system.length > 0) output.system[output.system.length - 1] += '\n\n' + instructions;
        else output.system.push(instructions);
      },
      'command.execute.before': async (input) => {
        if (input && input.command === 'kiss') persistMode(input.arguments);
      },
    };
  },
};
