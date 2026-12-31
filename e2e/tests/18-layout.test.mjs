// The shell fits its window, down to the smallest size it can have, and its buttons keep their size.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('layout');

/** [width, height] of the first element matching `selector`. */
const size = (k, selector) =>
  k.eval(`(() => { const b = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return [Math.round(b.width), Math.round(b.height)]; })()`);

const resize = async (k, width, height) => {
  await k.cdp('Emulation.setDeviceMetricsOverride', { width, height, deviceScaleFactor: 1, mobile: false });
  await k.waitFor(() => `innerHeight === ${height}`);
};

// the default window (src-tauri/src/lib.rs) and the smallest one
for (const [w, h] of [[1240, 800], [960, 600]]) {
  step(`everything can be reached at ${w}x${h}`, async (k) => {
    await resize(k, w, h);
    for (const view of ['Dashboard', 'Settings', 'Help']) {
      await k.go(view);
      const m = await k.eval(`(() => {
        const box = (s) => document.querySelector(s).getBoundingClientRect();
        const current = box('nav[aria-label="Main"] [aria-current="page"]');
        return { page: [document.documentElement.scrollWidth, document.documentElement.scrollHeight], main: box('main').bottom, top: current.top, bottom: current.bottom };
      })()`);
      assert.deepEqual(m.page, [w, h], `${view}: the page itself never scrolls`);
      assert.ok(m.main <= h, `${view}: the page's own scroll area ends inside the window (${m.main})`);
      assert.ok(m.top >= 0 && m.bottom <= h, `${view}: its sidebar entry is in sight (${m.top}-${m.bottom})`);
    }
    await k.shot(`shell-${w}x${h}`);
  });
}

step('the whole sidebar fits the default window', async (k) => {
  await resize(k, 1240, 800);
  assert.ok(await k.eval(`(() => { const n = document.querySelector('nav[aria-label="Main"]'); return n.scrollHeight <= n.clientHeight; })()`));
});

step('icon buttons are as tall as the other buttons, in both densities', async (k) => {
  await k.go('Settings');
  assert.deepEqual(await size(k, 'header [title="Notifications"]'), [36, 36]);
  assert.deepEqual(await size(k, 'header [title="Help for this page"]'), [36, 36]);
  await k.click(/^Compact$/);
  assert.deepEqual(await size(k, 'header [title="Notifications"]'), [30, 30]);
  assert.equal((await size(k, 'nav[aria-label="Main"] button'))[1], 30);
  await k.shot('settings-compact');
  await k.go('Sites');
  await k.waitFor('kl-slim');
  await k.shot('sites-compact');
  await k.go('Settings');
  await k.click(/^Comfortable$/);
  assert.deepEqual(await size(k, 'header [title="Notifications"]'), [36, 36]);
});

step('a theme that is hard to read says so', async (k) => {
  const dir = path.join(k.home, 'themes');
  fs.mkdirSync(dir, { recursive: true });
  const colors = { surface: '#131110', card: '#221e1b', fg: '#ece5dc', accent: '#f2a14b', ok: '#86cfae', danger: '#ec6b55', faint: '#554d47' };
  fs.writeFileSync(path.join(dir, 'dim.json'), JSON.stringify({ name: 'Too dim', colors }));
  await k.click(/^Reload$/);
  await k.click(/^Too dim/);
  await k.waitFor(/Too dim is hard to read in places\. faint on card-hi is 1\.\d:1.* \(needs 4\.5:1\)/);
  await k.click(/^Soot and glaze/);
  await k.waitFor(() => `!document.querySelector('main').innerText.includes('is hard to read')`);
  await noPageErrors(k, 'Settings');
});
