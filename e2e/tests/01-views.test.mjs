// Every view renders without page errors, in the order of the navigation.
import assert from 'node:assert/strict';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('views');

const VIEWS = ['Dashboard', 'Sites', 'Databases', 'Mail', 'Actions', 'Schedules', 'Monitor', 'Logs', 'Doctor', 'PHP', 'Setup', 'Certificates', 'Settings'];

for (const v of VIEWS) {
  step(`${v} renders`, async (k) => {
    await k.go(v);
    const text = await k.waitFor(() => `(document.querySelector('main')?.innerText.trim().length ?? 0) > 20 && document.querySelector('main').innerText`);
    assert.ok(text.length > 20, `${v} is empty`);
    await new Promise((r) => setTimeout(r, 400)); // let its first refresh land
    await k.shot(v.toLowerCase());
    await noPageErrors(k, v);
  });
}

step('Monitor folds services that are not running', async (k) => {
  await k.go('Monitor');
  await k.waitFor(/Not running \(\d+\)/, { timeout: 20000 });
  const before = await k.eval(`!!document.getElementById('idle-list')`);
  await k.click(/^Not running \(\d+\)$/);
  await k.waitFor(() => `${before ? '!' : '!!'}document.getElementById('idle-list')`);
  // stays as left across a page change
  await k.go('Dashboard');
  await k.go('Monitor');
  await k.waitFor(() => `${before ? '!' : '!!'}document.getElementById('idle-list')`);
  await k.click(/^Not running \(\d+\)$/);
  await noPageErrors(k, 'Monitor');
});

step('command palette opens and closes', async (k) => {
  await k.click(/^Commands/); // the button also shows its shortcut, Ctrl K
  await k.waitFor(() => `!!document.querySelector('dialog[open], [role=dialog]')`);
  await k.press('Escape');
  await k.waitFor(() => `!document.querySelector('dialog[open], [role=dialog]')`);
  await noPageErrors(k, 'the palette');
});
