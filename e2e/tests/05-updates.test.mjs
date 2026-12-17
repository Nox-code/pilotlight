// Staying up to date: "available" badges on Setup, an in-place update of a single-copy tool, and
// the CA bundle check. Needs the network (nodejs.org, getcomposer.org, curl.se).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after } from 'node:test';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('updates');

/** Undo list: everything this file changed in the shared scratch stack. */
const undo = [];
after(() => {
  for (const f of undo.reverse()) f();
});

async function stackBin(k) {
  const cfg = await k.invoke('get_config');
  return path.join(cfg.root, 'bin');
}

step('An old Node on the 22 line gets an "available" badge', async (k) => {
  const nodejs = path.join(await stackBin(k), 'nodejs');
  const dir = path.join(nodejs, 'node-v22.0.0-win-x64');
  assert.ok(!fs.existsSync(dir), `${dir} is already there`);
  const made = fs.mkdirSync(dir, { recursive: true }); // the first folder it created
  undo.push(() => fs.rmSync(made ?? dir, { recursive: true, force: true }));
  fs.writeFileSync(path.join(dir, 'node.exe'), ''); // a folder with node.exe counts as installed

  const updates = await k.invoke('check_updates', { refresh: true });
  const node = updates.find((u) => u.tool === 'node');
  assert.ok(node, `no Node update in ${JSON.stringify(updates)}`);
  assert.equal(node.current, '22.0.0');
  assert.match(node.version, /^22\./);
  assert.equal(node.inPlace, false);

  await k.go('Setup');
  await k.waitFor(`${node.version} available`);
  await k.waitFor('You have 22.0.0. Installs next to it');
  assert.ok((await k.text()).includes(`Install ${node.version}`));
  await noPageErrors(k, 'Setup');
});

step('Composer updates in place, with a backup', async (k) => {
  const phar = path.join(await stackBin(k), 'composer', 'composer.phar');
  const original = fs.readFileSync(phar);
  undo.push(() => fs.writeFileSync(phar, original));
  fs.writeFileSync(phar, "<?php\nclass Composer { public const VERSION = '2.0.0'; }\n");

  const updates = await k.invoke('check_updates', {});
  const c = updates.find((u) => u.tool === 'composer');
  assert.ok(c, `no Composer update in ${JSON.stringify(updates)}`);
  assert.deepEqual([c.current, c.inPlace], ['2.0.0', true]);

  await k.go('Setup');
  await k.click('Check again'); // the page picks up the stand-in
  await k.waitFor(`Update to ${c.version}`);
  await k.click(`Update to ${c.version}`);
  await k.waitFor(`Updated Composer to ${c.version}`, 120000);
  await k.waitFor('The old copy is backed up at');

  // the new phar is the real one, the stand-in is in the backups, no .old left behind
  assert.ok(fs.readFileSync(phar).includes(Buffer.from(`const VERSION = '${c.version}'`)));
  assert.ok(!fs.existsSync(`${phar}.old`));
  const backups = fs.readdirSync(path.join(k.home, 'backups')).filter((f) => f.startsWith('composer.phar.'));
  assert.equal(backups.length, 1);
  assert.match(fs.readFileSync(path.join(k.home, 'backups', backups[0]), 'utf8'), /VERSION = '2\.0\.0'/);
  // and the badge is gone
  assert.ok(!(await k.invoke('check_updates', {})).some((u) => u.tool === 'composer'));
  await noPageErrors(k, 'Setup after the update');
});

step('The CA bundle checks against curl.se', async (k) => {
  const before = await k.invoke('check_cacert', {});
  assert.equal(before.exists, true);
  assert.equal(before.checkedAt, null); // the sandbox skips the startup check
  await k.go('Setup');
  await k.waitFor('not checked yet');
  await k.click('Certificates', { within: 'main' });
  await k.waitFor('Not checked yet');
  await k.click('Check curl.se now');
  await k.waitFor('then monthly', { timeout: 60000 });
  const st = await k.invoke('check_cacert', {});
  assert.ok(st.checkedAt > 0);
  assert.ok(fs.readFileSync(st.path, 'utf8').includes('-----BEGIN CERTIFICATE-----'));
  // the bundle is built from curl.se's copy
  const certs = await k.invoke('certificates_state');
  assert.ok(certs.upstreamCount > 100 && certs.total >= certs.upstreamCount);
  await k.go('Setup');
  await k.waitFor('checked against curl.se');
  await noPageErrors(k, 'the CA check');
});

