// Agent access: the Settings switch, and `pilotlight.exe mcp` as an agent would run it.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';
import { EXE } from '../lib/pilotlight.mjs';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('agent-access');

/** Runs the MCP server, sends the requests one by one, and returns the results by order. */
async function mcp(k, requests) {
  const p = spawn(EXE, ['mcp'], { env: { ...process.env, PILOTLIGHT_HOME: k.home, PILOTLIGHT_SANDBOX: path.join(k.home, 'mcp-launches.txt') }, stdio: ['pipe', 'pipe', 'inherit'] });
  const exited = new Promise((r) => p.on('exit', r));
  const lines = readline.createInterface({ input: p.stdout })[Symbol.asyncIterator]();
  const out = [];
  for (const r of requests) {
    p.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', ...r })}\n`);
    if (r.id === undefined) continue;
    const answer = JSON.parse((await lines.next()).value);
    assert.equal(answer.id, r.id);
    out.push(answer.result ?? answer.error);
  }
  p.stdin.end();
  assert.equal(await exited, 0, 'ends when the agent closes its input');
  return out;
}

const hello = [
  { id: 0, method: 'initialize', params: { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'e2e-agent', version: '1' } } },
  { method: 'notifications/initialized' },
];
const tool = (id, name, args) => ({ id, method: 'tools/call', params: { name, arguments: args } });
const agentFile = (k) => path.join(k.home, 'agent.json');
const box = `document.querySelector('section[aria-labelledby=agent-h] input')`;
/** Clicks the switch and waits for the save (the page shows the change before it is saved). */
async function toggle(k, on) {
  await k.eval(`${box}.click()`);
  await k.waitFor(() => `${box}.checked === ${on} && !${box}.disabled`);
}

step('is off until it is switched on', async (k) => {
  assert.equal(fs.existsSync(agentFile(k)), false);
  const [, status] = await mcp(k, [...hello, tool(1, 'status')]);
  assert.equal(status.isError, true);
  assert.match(status.content[0].text, /Agent access/);
});

step('the switch starts it, and shows the command to add it', async (k) => {
  await k.go('Settings');
  await k.waitFor('Let AI agents on this PC read this setup');
  await toggle(k, true);
  await k.waitFor(() => `/^claude mcp add --scope user pilotlight -- ".*pilotlight\\.exe" mcp$/i.test(document.querySelector('[data-agent-command]')?.textContent ?? '')`);
  assert.equal(k.config().prefs.agentAccess, true);
  assert.ok(fs.existsSync(agentFile(k)));
  await k.eval(`document.querySelector('#agent-h').scrollIntoView()`);
  await k.shot('agent-access');
  await noPageErrors(k, 'Settings');
});

step('an agent reads the setup, with secrets hidden', async (k) => {
  fs.appendFileSync(path.join(k.home, 'pilotlight.log'), '2026-12-01 14:03:24 ERROR e2e boom DB_PASSWORD=hunter2\n');
  const names = ['status', 'list_sites', 'php', 'list_logs', 'doctor'];
  const [init, list, log, ...rest] = await mcp(k, [
    ...hello,
    { id: 1, method: 'tools/list' },
    tool(2, 'read_log', { id: 'pilotlight:log', search: 'E2E boom' }),
    ...names.map((n, i) => tool(3 + i, n)),
  ]);
  assert.equal(init.protocolVersion, '2025-06-18');
  assert.ok(list.tools.every((t) => t.annotations.readOnlyHint));
  assert.equal(log.content[0].text, '2026-12-01 14:03:24 ERROR e2e boom DB_PASSWORD=[hidden]');
  const read = Object.fromEntries(names.map((n, i) => [n, rest[i]]));
  for (const n of names) assert.equal(read[n].isError, false, `${n}: ${read[n].content[0].text}`);
  const data = Object.fromEntries(names.map((n) => [n, JSON.parse(read[n].content[0].text)]));
  assert.ok(data.status.services.some((s) => s.name === 'apache' && s.state === 'stopped'));
  assert.equal(data.php.filter((v) => v.inUse).length, 1);
  assert.ok(data.list_logs.some((l) => l.id === 'pilotlight:log'));
  assert.ok(Array.isArray(data.doctor.findings) && data.doctor.ok.length);
  assert.match(fs.readFileSync(path.join(k.home, 'pilotlight.log'), 'utf8'), /agent: e2e-agent read doctor/);
});

step('switching it off cuts agents off', async (k) => {
  await toggle(k, false);
  await k.waitFor(() => `!document.querySelector('[data-agent-command]')`);
  assert.equal(fs.existsSync(agentFile(k)), false);
  const [, status] = await mcp(k, [...hello, tool(1, 'status')]);
  assert.equal(status.isError, true);
  await noPageErrors(k, 'Settings');
});
