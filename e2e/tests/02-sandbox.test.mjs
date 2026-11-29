// Sandbox mode holds: nothing outside the scratch home and stack changes, launches are recorded.
import assert from 'node:assert/strict';
import { usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('sandbox');

step('Sites Apply cannot write the hosts file', async (k) => {
  const report = await k.invoke('apply_sites');
  assert.match(JSON.stringify(report), /the hosts file was not updated: sandbox mode: writing the hosts file is blocked/);
});

step('Opening a folder is recorded, not started', async (k) => {
  await k.invoke('open_path', { target: k.home });
  const last = k.launches().at(-1);
  assert.match(last.program, /explorer\.exe$/i);
  assert.equal(last.args.at(-1), k.home);
});

step('Stopping a Windows service is refused', async (k) => {
  await assert.rejects(k.invoke('stop_os_service', { name: 'Spooler' }), /sandbox mode/);
});
