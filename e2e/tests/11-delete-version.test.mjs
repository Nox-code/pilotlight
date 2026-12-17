// Setup's "Manage versions": the version in use can't be deleted, an unused one can (the sandbox
// stops short of the Recycle Bin). Runs on a scratch stack of its own with dummy Memcached
// folders, never on the shared template stack.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { WORK } from '../lib/pilotlight.mjs';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('delete-version', { empty: true });

const stack = path.join(WORK, 'delete-version', 'no-stack');
const OLD = 'memcached-1.6.1';
const NEW = 'memcached-1.6.2';

step('Setup lists the unused version as removable', async (k) => {
  for (const v of [OLD, NEW]) {
    fs.mkdirSync(path.join(stack, 'bin', 'memcached', v), { recursive: true });
    fs.writeFileSync(path.join(stack, 'bin', 'memcached', v, 'memcached.exe'), '');
  }
  const st = await k.invoke('setup_state');
  const row = st.tools.find((t) => t.tool === 'memcached');
  assert.deepEqual(row.installed, [NEW, OLD]);
  assert.deepEqual(row.removable, [OLD]);
  // single-copy tools never offer it
  assert.deepEqual(st.tools.find((t) => t.tool === 'mailpit').removable, []);
});

step('The version in use is refused', async (k) => {
  await assert.rejects(k.invoke('delete_tool_version', { tool: 'memcached', folder: NEW }), /in use/);
  await assert.rejects(k.invoke('delete_tool_version', { tool: 'memcached', folder: '..\\..' }), /not a version folder/);
  assert.ok(fs.existsSync(path.join(stack, 'bin', 'memcached', NEW)));
});

step('Manage versions shows In use and Delete; the sandbox keeps the folder', async (k) => {
  await k.go('Setup');
  await k.waitFor('Manage versions');
  await k.click('Manage versions');
  await k.waitFor('In use');
  await k.click(`Delete Memcached ${OLD}`);
  await k.waitFor('Move to Recycle Bin');
  await k.shot('manage-versions');
  await k.click('Move to Recycle Bin');
  await k.waitFor('sandbox mode: moving files to the Recycle Bin is blocked');
  assert.ok(fs.existsSync(path.join(stack, 'bin', 'memcached', OLD)), 'the sandbox must not delete');
  await k.click('Cancel');
  await noPageErrors(k, 'Setup');
});
