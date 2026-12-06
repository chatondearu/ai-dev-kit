#!/usr/bin/env node
// kiss — SessionStart (Claude) / sessionStart (Cursor) hook.
// Injects the active-level ruleset + orientation (graphify pointer or cheap
// repo map) as hidden session context.
// Fresh session → default level; "off" drops the ruleset (routing stays); compact keeps the live level.
const { readMode, setMode, getInstructions, buildSessionMap, buildRouting, writeHookOutput, setHost, DEFAULT_MODE } = require('./lib');

function activate(source) {
  const live = readMode();
  const mode = live || (source === 'compact' ? 'off' : DEFAULT_MODE);
  // Routing is not part of the KISS level: "stop kiss" keeps it.
  // Orchestrator is a dispatcher: ORCH_ROUTING only, never the KISS skill.
  let out = buildRouting();
  if (mode !== 'off' && process.env.CDA_ROLE !== 'orchestrator') {
    setMode(mode);
    out = [out, getInstructions(mode)].filter(Boolean).join('\n\n');
    if (process.env.KISS_MAP !== '0') {
      const map = buildSessionMap();
      if (map) out += '\n\n' + map;
    }
  }
  try { writeHookOutput('SessionStart', out); } catch (e) { /* EPIPE at exit */ }
}

let input = '', done = false;
function finish() {
  if (done) return; done = true;
  let source = '';
  try {
    const payload = JSON.parse(input.replace(/^﻿/, ''));
    source = payload.source;
    if (payload.hookEventName && !payload.hook_event_name) setHost('antigravity');
  } catch (e) { /* fresh */ }
  activate(source);
}
// Decode as UTF-8 across chunk boundaries: a split BOM broke JSON.parse (ponytail ebd8654).
process.stdin.setEncoding('utf8');
process.stdin.on('data', c => { input += c; });
process.stdin.on('end', () => { finish(); process.exit(0); });
process.stdin.on('error', () => { finish(); process.exit(0); });
setTimeout(() => { finish(); process.exit(0); }, 1000);
