// Site processes with "Restart when these change": saving a file that matches a pattern restarts the
// running process (its root PID changes); a file that does not match leaves it alone.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('restart-on-change');
const SITE = 'kl-slim';
const ID = 'e2e-watch';
const KEY = `site:${SITE}:${ID}`;

async function waitUntil(fn, ms, what) {
  const end = Date.now() + ms;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > end) throw new Error(`timed out waiting for ${what}`);
    await new Promise((r) => setTimeout(r, 250));
  }
}

step('restarts a running site process only when a matching file changes', async (k) => {
  const cfg = await k.invoke('get_config');
  const siteDir = path.join(cfg.root, 'www', SITE);
  const watched = path.join(siteDir, 'e2e-restart.txt');
  const ignored = path.join(siteDir, 'e2e-other.txt');
  fs.writeFileSync(watched, 'one');
  fs.writeFileSync(ignored, 'one');

  try {
    await k.invoke('add_site_proc', { site: SITE, label: 'E2E watch', command: 'ping -n 300 127.0.0.1 >nul', withStartAll: false });
    await k.invoke('set_site_proc_restart_on', { site: SITE, id: ID, patterns: ['e2e-restart.txt', '  '] });
    const sites = await k.invoke('list_sites');
    const proc = sites.sites.find((s) => s.name === SITE).procs.find((p) => p.id === ID);
    assert.deepEqual(proc.restartOn, ['e2e-restart.txt']);

    await k.invoke('start_service', { name: KEY });
    await k.waitService(KEY, 'running');
    const first = (await k.service(KEY)).pid;
    assert.ok(first, 'the process has a PID');

    // other patterns see other files, which is not a change to a file
    await new Promise((r) => setTimeout(r, 3000)); // a scan with the first patterns
    await k.invoke('set_site_proc_restart_on', { site: SITE, id: ID, patterns: ['e2e-restart.txt', 'composer.json'] });

    // a file the patterns do not name: no restart
    fs.writeFileSync(ignored, 'two, longer');
    await new Promise((r) => setTimeout(r, 7000));
    assert.equal((await k.service(KEY)).pid, first, 'neither new patterns nor an unmatched file may restart it');

    // a matching file: one restart, to a new PID, running again
    fs.writeFileSync(watched, 'two, longer');
    const second = await waitUntil(async () => {
      const s = await k.service(KEY);
      return s && s.state === 'running' && s.pid && s.pid !== first ? s.pid : null;
    }, 45000, 'the restart');
    assert.notEqual(second, first);
  } finally {
    await k.invoke('stop_service', { name: KEY }).catch(() => {});
    await k.invoke('remove_site_proc', { site: SITE, id: ID }).catch(() => {});
    fs.rmSync(watched, { force: true });
    fs.rmSync(ignored, { force: true });
  }
});
