// Updating Pilotlight itself: sandbox mode pretends GitHub has 99.0.0 (PILOTLIGHT_SANDBOX_UPDATE), so
// nothing is downloaded. The automatic check finds it, the banner offers it, "Not now" hides it,
// Settings finds it again, and installing is recorded as a launch instead of run.
import assert from 'node:assert/strict';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const VERSION = '99.0.0';
const { step } = usePilotlight('app-updates', { env: { PILOTLIGHT_SANDBOX_UPDATE: VERSION } });

const bannerShown = () => `!!document.querySelector('[data-update-banner]')`;

step('The automatic check offers the new version in a banner', async (k) => {
  await k.go('Dashboard');
  await k.waitFor(`Pilotlight ${VERSION} is available`, { timeout: 20000 });
  assert.match(await k.text(), /Installing closes Pilotlight for a few seconds/);
});

step('Not now hides the banner', async (k) => {
  await k.click('Not now');
  await k.waitFor(() => `!${bannerShown()}`);
});

step('Settings checks on request and brings the banner back', async (k) => {
  await k.go('Settings');
  await k.click('Check for updates');
  await k.waitFor(`Pilotlight ${VERSION} is available. Install it from the banner at the top.`);
  await k.waitFor(bannerShown);
});

step('Install and restart hands the version to the installer', async (k) => {
  const before = k.launches().length;
  await k.click('Install and restart');
  await k.waitFor(() => `document.querySelector('[data-update-banner] button:last-child')?.disabled === false`);
  const got = k.launches().slice(before);
  assert.deepEqual(got.map((l) => [l.program, l.args]), [['pilotlight-update', [VERSION]]]);
  await noPageErrors(k, 'Settings');
});

step('Turning automatic checks off is saved', async (k) => {
  // the label's name includes its description line, so find the box by its label's first words
  const box = `[...document.querySelectorAll('label')].find((l) => l.innerText.startsWith('Check for updates automatically'))?.querySelector('input')`;
  await k.eval(`${box}.click()`);
  await k.waitFor(() => `${box}?.checked === false && !${box}?.disabled`);
  assert.equal((await k.invoke('get_config')).prefs.checkForUpdates, false);
  assert.equal(k.config().prefs.checkForUpdates, false, 'saved to pilotlight.json');
});
