// Pilotlight's own log on the Logs page: pilotlight.log as a source, the rotated pilotlight.log.1
// once it exists, levels coloured and filtered, the palette entry and the Help link.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('app-log');

step('pilotlight.log is a source; read_log only allows the declared files', async (k) => {
  const sources = await k.invoke('app_log_sources');
  assert.deepEqual(sources.map((s) => s.id), ['pilotlight:log']);
  assert.equal(sources[0].path.toLowerCase(), path.join(k.home, 'pilotlight.log').toLowerCase());
  await assert.rejects(k.invoke('read_log', { sourceId: 'pilotlight:../../secret', offset: null, maxBytes: null }));
});

step('the Logs page shows it under Pilotlight, with levels', async (k) => {
  fs.appendFileSync(path.join(k.home, 'pilotlight.log'), '2026-12-01 14:03:22 WARN  e2e marker warning\n2026-12-01 14:03:23 INFO  e2e marker info\n');
  fs.writeFileSync(path.join(k.home, 'pilotlight.log.1'), '2026-11-30 09:00:00 ERROR e2e previous run\n');
  await k.go('Logs');
  await k.waitFor('pilotlight.log.1 (previous)'); // the source list asked again, now that the old file exists
  await k.eval(`(() => { const s = document.querySelector('select'); s.value = 'pilotlight:log'; s.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`);
  await k.waitFor('e2e marker warning');
  // the WARN line counts as a warning (the app may have logged its own too)
  await k.waitFor(() => `/Warnings and errors [(][1-9]/.test(document.body.innerText)`);
  const sources = await k.invoke('app_log_sources');
  assert.deepEqual(sources.map((s) => s.id), ['pilotlight:log', 'pilotlight:log.1']);
  const chunk = await k.invoke('read_log', { sourceId: 'pilotlight:log.1', offset: null, maxBytes: null });
  assert.match(chunk.text, /e2e previous run/);
  await noPageErrors(k, 'Logs');
});

step('the palette and Help open it', async (k) => {
  await k.go('Dashboard');
  await k.eval(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true })), true`);
  await k.fill('input[role=combobox]', "Pilotlight's own log");
  await k.press('Enter');
  await k.waitFor('e2e marker warning');
  await k.go('Help');
  await k.click("Pilotlight's own log");
  await k.waitFor('e2e marker warning');
  await noPageErrors(k, 'Help');
});
