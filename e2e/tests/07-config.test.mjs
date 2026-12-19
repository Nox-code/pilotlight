// The Config page (edit with a syntax check and rollback, Apache modules), the PHP pool
// behind Nginx (several php-cgi processes, replaced after their request count, a second PHP
// version for a pinned site) and a pinned site's PHP under Apache. Everything it changes in the shared scratch stack is put back.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { after } from 'node:test';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('config');

const undo = [];
after(() => {
  for (const f of undo.reverse()) {
    try {
      f();
    } catch (e) {
      console.error('undo failed:', e);
    }
  }
});

/** Remembers a file's bytes and puts them back when the file is done. */
function keep(file) {
  const bytes = fs.readFileSync(file);
  undo.push(() => fs.writeFileSync(file, bytes));
  return bytes.toString('utf8');
}

/** Starts a service unless it already runs, and waits for it. */
async function up(k, name) {
  if ((await k.service(name))?.state !== 'running') await k.invoke('start_service', { name });
  await k.waitService(name);
}

async function configFile(k, id) {
  const files = await k.invoke('list_configs');
  const f = files.find((x) => x.id === id);
  assert.ok(f, `no ${id} in ${files.map((x) => x.id).join(', ')}`);
  return f;
}

step('The Config page lists each service config file', async (k) => {
  await k.go('Config');
  for (const label of ['httpd.conf', 'nginx.conf', 'my.ini']) await k.waitFor(label);
  await k.waitFor(/php\.ini \(php-/);
  await noPageErrors(k, 'Config');
});

step('A broken httpd.conf is refused by httpd -t and the old file stays', async (k) => {
  const f = await configFile(k, 'apache');
  const original = keep(f.path);
  await k.click(/^httpd\.conf/, { within: 'nav[aria-label="Config files"]' });
  await k.waitFor('Saving runs httpd -t first');
  await k.waitFor(() => `document.querySelector('#config-text')?.value.length > 100`);
  await k.fill('#config-text', `${original.replace(/\r\n/g, '\n')}\nThisIsNotADirective on\n`);
  await k.click('Save');
  await k.waitFor('httpd -t found a problem', { timeout: 30000 });
  assert.equal(fs.readFileSync(f.path, 'utf8'), original, 'the file on disk is unchanged');
  await k.click('Discard changes');
});

step('A good edit saves with CRLF kept and a backup', async (k) => {
  const f = await configFile(k, 'apache');
  const original = fs.readFileSync(f.path, 'utf8');
  await k.fill('#config-text', `${original.replace(/\r\n/g, '\n')}\n# pilotlight e2e\n`);
  await k.click('Save');
  await k.waitFor('Saved', { timeout: 30000 });
  const now = fs.readFileSync(f.path, 'utf8');
  assert.ok(now.includes('# pilotlight e2e'));
  if (original.includes('\r\n')) assert.ok(!/[^\r]\n/.test(now), 'line endings stay CRLF');
  const backups = fs.readdirSync(path.join(k.home, 'backups')).filter((b) => b.startsWith('httpd.conf.'));
  assert.ok(backups.length >= 1, 'a backup was made');
  await k.shot('config-saved');
});

step('An Apache module turns on and off, restarting Apache', async (k) => {
  await up(k, 'apache');
  const mods = (await k.invoke('apache_modules')).modules;
  const m = mods.find((x) => !x.enabled && x.exists && ['info_module', 'status_module', 'speling_module', 'vhost_alias_module'].includes(x.name));
  assert.ok(m, `no harmless module that is off: ${mods.filter((x) => !x.enabled).map((x) => x.name).join(', ')}`);
  const short = m.name.replace(/_module$/, '');
  await k.click('Modules');
  await k.waitFor('modules on');
  await k.click(short, { role: 'label' });
  await k.waitFor(`${m.name} on; Apache restarted`, { timeout: 60000 });
  assert.ok((await k.invoke('apache_modules')).modules.find((x) => x.name === m.name).enabled);
  await k.waitService('apache');
  await k.click(short, { role: 'label' });
  await k.waitFor(`${m.name} off; Apache restarted`, { timeout: 60000 });
  await k.shot('config-modules');
  await k.invoke('stop_service', { name: 'apache' });
  await k.waitService('apache', 'stopped');
  await noPageErrors(k, 'Config modules');
});

step('Nginx runs a pool of PHP processes that are replaced after their request count', async (k) => {
  await k.invoke('set_web_server', { server: 'nginx' });
  undo.push(() => {}); // the home (and its pilotlight.json) is thrown away with the run
  const pool = await k.invoke('set_php_pool', { processes: 3, maxRequests: 4 });
  assert.deepEqual(pool.groups[0].ports, [9001, 9002, 9004], 'Xdebug 9003 is skipped');
  await up(k, 'php-fcgi');
  await up(k, 'nginx');
  await k.waitHttp('localhost', '/index.php');
  // 40 requests: every process exits several times along the way
  for (let i = 0; i < 40; i++) {
    const r = await k.http('localhost', '/index.php');
    assert.equal(r.status, 200, `request ${i}: ${r.status} ${r.body.slice(0, 200)}`);
    assert.match(r.body, /pilotlight-ok/);
  }
  assert.equal((await k.service('php-fcgi')).state, 'running');
  await k.go('PHP');
  await k.waitFor('PHP processes for Nginx');
  await k.waitFor('9001, 9002, 9004');
  await k.shot('php-pool');
});

step('A site pinned to another PHP gets its own processes under Nginx', async (k) => {
  const cfg = await k.invoke('get_config');
  const phpRoot = path.join(cfg.root, 'bin', 'php');
  const main = fs.readdirSync(phpRoot)[0];
  const alt = path.join(phpRoot, 'php-alt-e2e');
  assert.ok(!fs.existsSync(alt));
  execFileSync('cmd', ['/c', 'mklink', '/J', alt, path.join(phpRoot, main)]);
  undo.push(() => fs.rmdirSync(alt)); // removes the junction only

  await k.invoke('set_site_php', { name: 'kl-slim', folder: 'php-alt-e2e' });
  const pool = await k.invoke('php_pool_state');
  const g = pool.groups.find((x) => x.folder === 'php-alt-e2e');
  assert.ok(g && !g.shared, JSON.stringify(pool.groups));
  assert.deepEqual(g.ports, [9005, 9006, 9007]);
  assert.deepEqual(g.sites, ['kl-slim']);
  await k.waitService('php-fcgi');
  const conf = fs.readFileSync(path.join(cfg.root, 'etc', 'pilotlight', 'nginx', '00-pilotlight.kl-slim.test.conf'), 'utf8');
  assert.match(conf, /fastcgi_pass pilotlight_php_php_alt_e2e;/);
  const r = await k.waitHttp('kl-slim.test', '/');
  assert.ok(r.status < 500, `kl-slim answered ${r.status}`);
  await k.invoke('set_site_php', { name: 'kl-slim', folder: null });
  for (const n of ['nginx', 'php-fcgi']) await k.invoke('stop_service', { name: n });
  await k.invoke('set_web_server', { server: 'apache' });
  await noPageErrors(k, 'PHP pool');
});

step('A site pinned to another PHP gets it under Apache, even with the includes out of order', async (k) => {
  const cfg = await k.invoke('get_config');
  const phpRoot = path.join(cfg.root, 'bin', 'php');
  const alt = path.join(phpRoot, 'php-alt-e2e');
  if (!fs.existsSync(alt)) {
    const main = fs.readdirSync(phpRoot).find((f) => f !== 'php-alt-e2e');
    execFileSync('cmd', ['/c', 'mklink', '/J', alt, path.join(phpRoot, main)]);
    undo.push(() => fs.rmdirSync(alt)); // removes the junction only
  }
  const probe = path.join(cfg.root, 'www', 'kl-slim', 'public', 'which.php');
  fs.writeFileSync(probe, '<?php echo PHP_BINARY;');
  undo.push(() => fs.rmSync(probe));

  // The include that loads mod_fcgid after the site files, as an older Pilotlight could leave it:
  // Apache then skipped the pinned site's <IfModule fcgid_module> lines without a word.
  const httpd = path.join(cfg.root, 'bin', 'apache', cfg.versions.apache, 'conf', 'httpd.conf');
  const text = keep(httpd);
  const eol = text.includes('\r\n') ? '\r\n' : '\n';
  const lines = text.split(/\r?\n/);
  const at = lines.findIndex((l) => /^IncludeOptional ".*\/etc\/pilotlight\/apache-php\.conf"$/.test(l));
  assert.ok(at >= 0, 'httpd.conf includes apache-php.conf');
  const [phpLine] = lines.splice(at, 1);
  fs.writeFileSync(httpd, [...lines.filter((l) => l !== ''), phpLine, ''].join(eol));
  const order = () => {
    const t = fs.readFileSync(httpd, 'utf8');
    return t.indexOf('etc/pilotlight/apache-php.conf') < t.indexOf('etc/pilotlight/sites/');
  };
  assert.ok(!order(), 'the test starts from the bad order');

  await up(k, 'apache');
  await k.invoke('set_site_php', { name: 'kl-slim', folder: 'php-alt-e2e' });
  assert.ok(order(), 'apache-php.conf is included before the site files again');
  await k.waitService('apache');
  const pinned = await k.waitHttp('kl-slim.test', '/which.php');
  assert.match(pinned.body, /php-alt-e2e/, `kl-slim ran ${pinned.body}`);
  const other = await k.http('localhost', '/index.php');
  assert.match(other.body, /pilotlight-ok/);

  await k.invoke('set_site_php', { name: 'kl-slim', folder: null });
  await k.invoke('stop_service', { name: 'apache' });
  await k.waitService('apache', 'stopped');
  await noPageErrors(k, 'Apache pinned PHP');
});
