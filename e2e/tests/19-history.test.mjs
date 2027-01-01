// The History page: every config file Pilotlight changed, what an older version would change, and
// restoring one (with the Config page's syntax check where there is one).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { after } from 'node:test';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('history');

// the stack is shared between test files: whatever happens, httpd.conf goes back
let conf = null;
let original = null;
after(() => {
  if (conf) fs.writeFileSync(conf, original);
});

const httpd = async (k) => (await k.invoke('list_configs')).find((f) => f.id === 'apache');
const versions = async (k, file) =>
  (await k.invoke('list_backups')).groups.find((g) => g.path.toLowerCase() === file.toLowerCase())?.versions ?? [];

const openHistory = async (k) => {
  await k.go('Config');
  await k.click(/^httpd\.conf/, { within: 'nav[aria-label="Config files"]' });
  await k.click('History', { within: 'main' });
};

step('A file Pilotlight has not changed has no versions yet', async (k) => {
  await openHistory(k);
  await k.waitFor('No earlier versions of this file yet');
  assert.match(await k.text('nav[aria-label="Main"] [aria-current="page"]'), /Config/);
});

step('History on the Config page opens that file, with what changed', async (k) => {
  const f = await httpd(k);
  conf = f.path;
  original = fs.readFileSync(conf);
  const text = await k.invoke('read_config', { id: 'apache' });
  await k.invoke('save_config', { id: 'apache', text: `${text.text}\n# history e2e\n`, modified: text.modified });
  await openHistory(k);
  await k.waitFor('Before an edit on the Config page');
  await k.waitFor(/Taken out:\s*# history e2e/);
  await k.waitFor(/\d+ lines unchanged/);
  await k.shot('history');
  await noPageErrors(k, 'History');
});

step('Restoring puts the exact file back and keeps the version it replaced', async (k) => {
  const edited = fs.readFileSync(conf);
  await k.click('Restore this version');
  await k.click(/^Restore$/);
  await k.waitFor('httpd.conf restored', { timeout: 30000 });
  assert.deepEqual(fs.readFileSync(conf), original, 'byte for byte');
  const [newest] = await versions(k, conf);
  assert.equal(newest.reason, 'restoring an older version');
  assert.deepEqual(fs.readFileSync(path.join(k.home, 'backups', newest.id)), edited);
  await k.waitFor('Before restoring an older version');
});

step('A version Apache rejects is not restored', async (k) => {
  const before = fs.readFileSync(conf);
  const [newest] = await versions(k, conf);
  fs.appendFileSync(path.join(k.home, 'backups', newest.id), '\nThisIsNotADirective on\n');
  await openHistory(k);
  await k.waitFor(/Put back:\s*ThisIsNotADirective on/);
  await k.click('Restore this version');
  await k.click(/^Restore$/);
  await k.waitFor('httpd -t found a problem', { timeout: 30000 });
  assert.deepEqual(fs.readFileSync(conf), before);
});

step('Ids outside the index are refused', async (k) => {
  for (const id of ['index.jsonl', '..\\pilotlight.json', 'nope.1.bak'])
    await assert.rejects(k.invoke('restore_backup', { id }), /no backup/);
  await k.clearErrors();
});
