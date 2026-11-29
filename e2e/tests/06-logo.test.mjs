// The sidebar logo: still while nothing runs, lit (flame rises and flickers, core breathes, glow) while a service runs,
// paused while the window is unfocused.
import assert from 'node:assert/strict';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('logo');

/** What the logo's flame, pilot core and glow are doing. */
const logo = (k) =>
  k.eval(`(() => {
    const t = document.querySelector('[data-lit]');
    const a = (el, pseudo) => { const s = getComputedStyle(el, pseudo); return { name: s.animationName, state: s.animationPlayState }; };
    return { lit: t.dataset.lit, flame: a(t.querySelector('.flame')), glow: a(t, '::before'), core: a(t.querySelector('.core')) };
  })()`);

step('Still while nothing runs', async (k) => {
  await k.cdp('Emulation.setFocusEmulationEnabled', { enabled: true }); // the page counts as focused
  await k.go('Dashboard');
  const l = await logo(k);
  assert.equal(l.lit, 'false');
  assert.deepEqual([l.flame.name, l.glow.name, l.core.name], ['none', 'none', 'none']);
});

step('Lit while MySQL runs', async (k) => {
  await k.invoke('start_service', { name: 'mysql' });
  await k.waitService('mysql');
  await k.waitFor(() => `document.querySelector('[data-lit]')?.dataset.lit === 'true'`);
  const l = await logo(k);
  for (const [part, want] of [['flame', /flicker/], ['glow', /glow/], ['core', /breathe/]]) {
    assert.match(l[part].name, want, `${part}: ${JSON.stringify(l[part])}`);
    assert.equal(l[part].state, 'running', `${part} should run while focused`);
  }
  await noPageErrors(k, 'Dashboard');
});

step('Paused while the window is unfocused, running again on focus', async (k) => {
  // the window loses focus: hasFocus() says so, then the blur event arrives
  await k.eval(`(document.hasFocus = () => false, window.dispatchEvent(new Event('blur')))`);
  await k.waitFor(() => `getComputedStyle(document.querySelector('[data-lit] .flame')).animationPlayState === 'paused'`);
  const l = await logo(k);
  assert.deepEqual([l.flame.state, l.glow.state, l.core.state], ['paused', 'paused', 'paused']);
  // and back
  await k.eval(`(delete document.hasFocus, window.dispatchEvent(new Event('focus')))`);
  await k.waitFor(() => `getComputedStyle(document.querySelector('[data-lit] .flame')).animationPlayState === 'running'`);
});

step('Still again once it stops', async (k) => {
  await k.invoke('stop_service', { name: 'mysql' });
  await k.waitService('mysql', 'stopped');
  await k.waitFor(() => `document.querySelector('[data-lit]')?.dataset.lit === 'false'`);
  assert.equal((await logo(k)).flame.name, 'none');
  await noPageErrors(k, 'Dashboard');
});
