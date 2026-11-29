// The Databases page against the scratch MariaDB: start, create, open tools, Adminer login, drop.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('databases');
const DB = `e2e_${Date.now().toString(36)}`;

step('Start MySQL from the page', async (k) => {
  await k.go('Databases');
  await k.click('Start MySQL', { timeout: 15000 });
  await k.waitFor(/Port 3307, logged in as root/, { timeout: 60000 });
  await noPageErrors(k, 'Databases');
});

step('Create a database', async (k) => {
  await k.fill('New database name', DB);
  await k.click('Create');
  await k.waitFor(() => `[...document.querySelectorAll('main *')].some((e) => e.childElementCount === 0 && e.innerText?.trim() === ${JSON.stringify(DB)})`);
  const st = await k.invoke('list_databases', { engine: 'mysql' });
  assert.ok(st.databases.some((d) => d.name === DB), 'not listed');
});

step('HeidiSQL and DBeaver open on that database', async (k) => {
  const before = k.launches().length;
  await k.click('HeidiSQL', { near: DB });
  const hasDbeaver = await k.eval(`[...document.querySelectorAll('main button')].some((b) => b.innerText.trim() === 'DBeaver')`);
  if (hasDbeaver) await k.click('DBeaver', { near: DB });
  const got = k.launches().slice(before);
  assert.ok(got[0]?.program.toLowerCase().endsWith('heidisql.exe'), JSON.stringify(got));
  assert.ok(got[0].args.includes(`--databases=${DB}`), JSON.stringify(got[0].args));
  if (hasDbeaver) assert.ok(got[1]?.args.at(-1).includes(`database=${DB}`), JSON.stringify(got));
});

step('Adminer says why it cannot open, and logs in over HTTP', async (k) => {
  const why = await k.eval(`[...document.querySelectorAll('main button')].find((b) => b.innerText.trim() === 'Adminer')?.title ?? ''`);
  assert.match(why, /hosts file|web server/);
  await k.invoke('start_service', { name: 'apache' });
  await k.waitService('apache');
  const jar = {};
  const login = await k.http('adminer.test', `/?pilotlight=server&host=127.0.0.1%3A3307&user=root&db=${DB}`, { cookies: jar });
  assert.equal(login.status, 303);
  const page = await k.http('adminer.test', `/${login.headers.location}`, { cookies: jar });
  assert.equal(page.status, 200);
  assert.ok(page.body.includes(DB), 'Adminer shows the database');
});

step('Drop it (a backup is made first)', async (k) => {
  await k.click('Drop', { near: DB });
  await k.waitFor(`Type ${DB} to confirm`);
  await k.fill('dialog[open] input:not([type=checkbox])', DB);
  await k.click('Drop database', { within: 'dialog[open]' });
  await k.waitFor(() => `!document.querySelector('dialog[open]')`, { timeout: 30000 });
  const st = await k.invoke('list_databases', { engine: 'mysql' });
  assert.ok(!st.databases.some((d) => d.name === DB), 'still listed');
  const dumps = fs.readdirSync(path.join(k.home, 'backups', 'db'));
  assert.ok(dumps.some((f) => f.startsWith(`${DB}-`) && f.endsWith('-before-drop.sql')), dumps.join(', '));
  await noPageErrors(k, 'Databases');
});
