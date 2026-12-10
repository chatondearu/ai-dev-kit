#!/usr/bin/env node
// Grok PreToolUse: inject KISS once per session. SessionStart systemMessage
// does not reach the model on Grok 1.0.106; additionalContext on PreToolUse does.
// shortcut: first tool call only, upgrade when Grok delivers SessionStart context
const fs = require('fs');
const path = require('path');
const os = require('os');
const { buildKissContext, writeHookOutput } = require('./lib');

const CAP = 9000;

function claim(session) {
  const safe = String(session || '').replace(/[^A-Za-z0-9._-]/g, '').slice(0, 120);
  if (!safe) return true;
  const dir = path.join(os.homedir(), '.grok', 'kiss-seen');
  const file = path.join(dir, safe);
  try {
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(file, '1', { flag: 'wx' });
    return true;
  } catch (e) {
    if (e.code === 'EEXIST') return false;
    return true;
  }
}

function inject(session) {
  if (!process.env.GROK_HOOK_EVENT) return;
  if (!claim(session)) return;
  let out = buildKissContext('');
  if (out.length > CAP) out = buildKissContext('', { map: false });
  if (out.length > CAP) out = out.slice(0, CAP);
  try { writeHookOutput('PreToolUse', out); } catch (e) { /* EPIPE */ }
}

let input = '', done = false;
function finish() {
  if (done) return; done = true;
  let session = process.env.GROK_SESSION_ID || '';
  try {
    const payload = JSON.parse(input.replace(/^\uFEFF/, ''));
    session = session || payload.session_id || payload.sessionId || '';
  } catch (e) { /* no payload */ }
  inject(session);
}
process.stdin.setEncoding('utf8');
process.stdin.on('data', c => { input += c; });
process.stdin.on('end', () => { finish(); process.exit(0); });
process.stdin.on('error', () => { finish(); process.exit(0); });
setTimeout(() => { finish(); process.exit(0); }, 1000);
