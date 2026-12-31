// A site's .nvmrc names the Node it wants: the Sites list shows the request, the Node Pilotlight would
// use, and whether they agree (a warning only when both are known and they do not match).
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('node-hint');
const SITE = 'kl-slim';

step('reads the Node a site asks for and says whether the installed one matches', async (k) => {
  const cfg = await k.invoke('get_config');
  const nvmrc = path.join(cfg.root, 'www', SITE, '.nvmrc');
  assert.ok(!fs.existsSync(nvmrc), 'the template site has no .nvmrc to start with');
  try {
    fs.writeFileSync(nvmrc, '99\n');
    const sites = await k.invoke('list_sites');
    const node = sites.sites.find((s) => s.name === SITE).node;
    assert.equal(node.wanted, '99');
    assert.equal(node.source, '.nvmrc');
    // with a readable installed version, 99 can never match; without one, nothing is judged
    if (node.installed) assert.equal(node.ok, false);
    else assert.equal(node.ok, null);
  } finally {
    fs.rmSync(nvmrc, { force: true });
  }
  const after = await k.invoke('list_sites');
  assert.equal(after.sites.find((s) => s.name === SITE).node, null, 'no request, no hint');
});
