// The Doctor page: it finds what is wrong with a Laravel site without changing it, and its fix
// button repairs it. The sites folder is a scratch one of its own.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { WORK } from '../lib/pilotlight.mjs';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const sitesDir = path.join(WORK, 'doctor-sites');
const blog = path.join(sitesDir, 'blog');
const envFile = path.join(blog, '.env');
const ENV = 'APP_KEY=base64:e2e\nAPP_URL=http://localhost\nDB_CONNECTION=sqlite\nMAIL_MAILER=log\n';

fs.rmSync(sitesDir, { recursive: true, force: true });
for (const d of ['public', 'vendor', 'storage/logs', 'storage/framework/cache', 'storage/framework/sessions', 'storage/framework/views', 'bootstrap/cache']) {
  fs.mkdirSync(path.join(blog, d), { recursive: true });
}
fs.writeFileSync(path.join(blog, 'artisan'), '');
fs.writeFileSync(path.join(blog, 'composer.json'), '{"require":{"laravel/framework":"^12.0"}}');
fs.writeFileSync(path.join(blog, 'public', 'index.php'), '');
fs.writeFileSync(path.join(blog, 'vendor', 'autoload.php'), '');
fs.writeFileSync(envFile, ENV);

const { step } = usePilotlight('doctor', { prefs: { sitesDir } });

step('finds a wrong APP_URL and changes nothing by looking', async (k) => {
  await k.go('Doctor');
  await k.waitFor('blog.test has a different APP_URL', { timeout: 30000 });
  assert.equal(fs.readFileSync(envFile, 'utf8'), ENV);
  assert.deepEqual(fs.readdirSync(path.join(blog, 'storage', 'logs')), []);
  const { checks } = await k.invoke('run_doctor');
  assert.equal(new Set(checks.map((c) => c.id)).size, checks.length, 'ids are unique');
  assert.deepEqual(checks.filter((c) => c.id.startsWith('site:blog:')).map((c) => c.id), ['site:blog:url']);
  assert.ok(checks.some((c) => c.id === 'apply' && c.level === 'problem'), 'blog is not in the hosts file');
  await k.shot('doctor');
  await noPageErrors(k, 'Doctor');
});

step('Fix APP_URL repairs it, and the finding goes', async (k) => {
  await k.click('Fix APP_URL');
  await k.waitFor(() => `!document.querySelector('[data-check="site:blog:url"]') && !!document.querySelector('[data-check="laravel"][data-level="ok"]')`, { timeout: 30000 });
  assert.match(fs.readFileSync(envFile, 'utf8'), /^APP_URL=http:\/\/blog\.test$/m);
  await noPageErrors(k, 'Doctor');
});

step('Check again finds a deleted .env, and offers to set the site up', async (k) => {
  fs.rmSync(envFile);
  await k.click('Check again');
  await k.waitFor('blog.test has no .env', { timeout: 30000 });
  const label = await k.eval(`document.querySelector('[data-check="site:blog:env"] button')?.innerText.trim()`);
  assert.equal(label, 'Set up');
  await noPageErrors(k, 'Doctor');
});
