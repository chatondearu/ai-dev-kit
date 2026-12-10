#!/usr/bin/env node
// kiss — SessionStart (Claude) / sessionStart (Cursor) hook.
// Injects the active-level ruleset + orientation (graphify pointer or cheap
// repo map) as hidden session context.
// Fresh session → default level; "off" drops the ruleset (routing stays); compact keeps the live level.
const { buildKissContext, writeHookOutput, setHost } = require('./lib');

function activate(source) {
  try { writeHookOutput('SessionStart', buildKissContext(source)); } catch (e) { /* EPIPE at exit */ }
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
