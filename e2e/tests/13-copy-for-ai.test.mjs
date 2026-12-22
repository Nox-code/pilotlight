// "Copy for AI" on the Logs page: the button on an entry puts Markdown on the clipboard, with the
// entry, what came before it and the versions, and without the secrets in it.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('copy-for-ai');

step('copies an entry as Markdown, with secrets hidden', async (k) => {
  fs.appendFileSync(
    path.join(k.home, 'pilotlight.log'),
    '2026-12-01 14:03:22 WARN  e2e came before\n2026-12-01 14:03:23 INFO  e2e noise\n2026-12-01 14:03:24 ERROR e2e boom DB_PASSWORD=hunter2\n    e2e detail line\n',
  );
  await k.go('Logs');
  await k.eval(`(() => { const s = document.querySelector('select'); s.value = 'pilotlight:log'; s.dispatchEvent(new Event('change', { bubbles: true })); return true; })()`);
  await k.waitFor('e2e boom');
  // catch what is written instead of reading the real clipboard (the user's own)
  await k.eval(`(() => { window.__copied = null; navigator.clipboard.writeText = async (t) => { window.__copied = t; }; return true; })()`);
  await k.waitFor(() => `(() => {
    const row = [...document.querySelectorAll('[role=log] .group')].find((r) => r.textContent.includes('e2e boom'));
    row?.querySelector('button[title^="Copy this entry"]')?.click();
    return window.__copied !== null;
  })()`);
  const text = await k.eval('window.__copied');
  assert.match(text, /^## Error from Pilotlight\n/);
  assert.match(text, /e2e boom DB_PASSWORD=\[hidden\]\n {4}e2e detail line/);
  assert.match(text, /Just before it in the same log:\n\n```text\n[^`]*e2e came before/);
  assert.doesNotMatch(text, /hunter2|e2e noise/);
  assert.match(text, /- PHP: \d+\.\d+/);
  assert.match(text, /run by Pilotlight \d+\.\d+\.\d+/);
  await k.waitFor('Copied for AI');
  await noPageErrors(k, 'Logs');
});
