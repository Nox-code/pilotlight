// A first run (empty home, no stack) lands on Setup.
import assert from 'node:assert/strict';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('first-run', { empty: true });

step('Opens on Setup', async (k) => {
  await k.waitFor(() => `document.querySelector('nav[aria-label="Main"] [aria-current="page"]')?.innerText.trim() === 'Setup'`);
  const t = await k.text('main');
  assert.ok(t.length > 20);
  await k.shot('first-run');
  await noPageErrors(k, 'Setup');
});
