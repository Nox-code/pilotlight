// Help: the guides in docs/ inside the app. First a check of the docs themselves (every link,
// anchor, image and "Try it" action resolves), then the Help page, the ? button, doc links, Try it
// buttons, the palette's help search and the getting-started checklist.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { test } from 'node:test';
import { REPO } from '../lib/pilotlight.mjs';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const DOCS = path.join(REPO, 'docs');
const read = (f) => fs.readFileSync(f, 'utf8');
const mdFiles = fs.readdirSync(DOCS).filter((f) => f.endsWith('.md'));

/** GitHub's heading anchors for a Markdown file (same rules as src/lib/help/docs.ts). */
function anchors(source) {
  const seen = new Map();
  const out = new Set();
  let fenced = false;
  for (const line of source.split(/\r?\n/)) {
    if (/^\s*```/.test(line)) fenced = !fenced;
    const m = !fenced && /^(#{1,4})\s+(.+?)\s*#*$/.exec(line);
    if (!m) continue;
    const text = m[2].replace(/`/g, '').replace(/\[([^\]]+)\]\([^)]*\)/g, '$1');
    const base = text.trim().toLowerCase().replace(/<[^>]*>/g, '').replace(/[^\p{L}\p{N}\s_-]/gu, '').replace(/\s/g, '-');
    const n = seen.get(base);
    seen.set(base, (n ?? -1) + 1);
    out.add(n === undefined ? base : `${base}-${n + 1}`);
  }
  return out;
}

test('every link, anchor, image and Try it action in docs/ resolves', () => {
  const views = /VIEWS = \[([^\]]+)\]/.exec(read(path.join(REPO, 'src/lib/stores/nav.svelte.ts')))[1].match(/'([a-z]+)'/g).map((s) => s.slice(1, -1));
  const services = fs.readdirSync(path.join(REPO, 'src-tauri/defaults/services')).map((f) => f.replace(/\.toml$/, ''));
  const order = read(path.join(REPO, 'src/lib/help/docs.ts'));
  const problems = [];
  for (const file of mdFiles) {
    const src = read(path.join(DOCS, file));
    const slug = file.replace(/\.md$/, '');
    if (!order.includes(`'${slug}'`)) problems.push(`${file}: not listed in ORDER in src/lib/help/docs.ts`);
    const body = src.replace(/```[\s\S]*?```/g, '');
    for (const [, alt, href] of body.matchAll(/(!?)\[[^\]]*\]\(([^)\s]+)\)/g)) {
      const where = `${file}: ${href}`;
      if (alt === '!') {
        if (!fs.existsSync(path.join(DOCS, href))) problems.push(`${where}: image missing`);
      } else if (href.startsWith('pilotlight:')) {
        const [verb, arg] = href.slice(11).split('/');
        const ok =
          (verb === 'go' && views.includes(arg)) ||
          (verb === 'start' && (arg === 'stack' || services.includes(arg))) ||
          (verb === 'help' && mdFiles.includes(`${arg}.md`)) ||
          (['new-site', 'palette', 'terminal'].includes(verb) && arg === undefined);
        if (!ok) problems.push(`${where}: unknown Try it action`);
      } else if (!/^(https?:|mailto:|\.\.\/)/.test(href)) {
        const [target, anchor] = href.split('#');
        const targetFile = target === '' ? file : target.replace(/^\.\//, '');
        if (!mdFiles.includes(targetFile)) problems.push(`${where}: no such guide`);
        else if (anchor && !anchors(read(path.join(DOCS, targetFile))).has(anchor)) problems.push(`${where}: no such section`);
      }
    }
  }
  for (const img of fs.readdirSync(path.join(DOCS, 'images'))) {
    if (!mdFiles.some((f) => read(path.join(DOCS, f)).includes(`images/${img}`)) && !read(path.join(REPO, 'README.md')).includes(`images/${img}`)) {
      problems.push(`docs/images/${img}: not used by any guide`);
    }
  }
  assert.deepEqual(problems, []);
});

const { step } = usePilotlight('help');

const docPage = (k) => k.eval(`document.querySelector('[data-doc-page]')?.dataset.docPage ?? null`);
const heading = (k) => k.eval(`document.querySelector('header h1')?.textContent`);

step('Help lists every guide', async (k) => {
  await k.go('Help');
  await k.waitFor('Pilotlight documentation');
  const listed = await k.eval(`document.querySelectorAll('nav[aria-label="Guides"] button').length`);
  assert.equal(listed, mdFiles.length);
  assert.equal(await k.eval(`document.querySelectorAll('.doc img').length > 0`), true, 'the overview shows its screenshot');
});

step('The ? button opens the guide for the page you are on', async (k) => {
  await k.go('Sites');
  await k.click('Help for this page');
  await k.waitFor(() => `document.querySelector('[data-doc-page]')?.dataset.docPage === 'sites'`);
  assert.equal(await heading(k), 'Help');
});

step('A link to another guide opens it at the right section', async (k) => {
  await k.eval(`[...document.querySelectorAll('nav[aria-label="Guides"] button')].find((b) => b.textContent.trim() === 'Getting started').click(), true`);
  await k.waitFor(() => `document.querySelector('[data-doc-page]')?.dataset.docPage === 'getting-started'`);
  await k.eval(`document.querySelector('a[data-doc="sites#the-tools-panel"]').click(), true`);
  await k.waitFor(() => `document.querySelector('[data-doc-page]')?.dataset.docPage === 'sites'`);
  const top = await k.eval(`Math.round(document.getElementById('the-tools-panel').getBoundingClientRect().top)`);
  assert.ok(top >= 0 && top < 200, `the section is scrolled into view (top ${top})`);
});

step('Try it buttons do what they say', async (k) => {
  await k.eval(`[...document.querySelectorAll('nav[aria-label="Guides"] button')].find((b) => b.textContent.trim() === 'Overview').click(), true`);
  await k.waitFor('Quick start');
  await k.eval(`document.querySelector('a.try[data-try="go/setup"]').click(), true`);
  await k.waitFor(() => `document.querySelector('header h1')?.textContent === 'Setup'`);
  // New site from a guide opens the dialog on the Sites page
  await k.go('Help');
  await k.eval(`document.querySelector('a.try[data-try="new-site"]').click(), true`);
  await k.waitFor('Start from');
  assert.equal(await heading(k), 'Sites');
  await k.press('Escape');
});

step('The palette finds a section of a guide', async (k) => {
  await k.go('Dashboard');
  await k.eval(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true })), true`);
  await k.fill('input[role=combobox]', 'xdebug');
  await k.waitFor('PHP › PHP for Nginx');
  await k.press('Enter');
  await k.waitFor(() => `document.querySelector('[data-doc-page]')?.dataset.docPage === 'php'`);
  assert.equal(await docPage(k), 'php');
});

step('The checklist ticks itself off', async (k) => {
  // the palette was opened in the step above, so that item is done
  await k.go('Dashboard');
  await k.waitFor(() => `!!document.querySelector('[data-checklist]')`);
  const done = (id) => k.eval(`document.querySelector('[data-checklist] [data-item="${id}"]')?.dataset.done`);
  assert.equal(await done('palette'), 'true');
  assert.equal(await done('root'), 'true');
  assert.equal(await done('running'), 'false', 'nothing is running yet');
  await k.invoke('start_service', { name: 'apache' });
  await k.invoke('start_service', { name: 'mysql' });
  await k.waitFor(() => `document.querySelector('[data-checklist] [data-item="running"]')?.dataset.done === 'true'`, { timeout: 60000 });
  await k.invoke('stop_service', { name: 'apache' });
  await k.invoke('stop_service', { name: 'mysql' });
  // Hide takes it off the Dashboard
  await k.click('Hide');
  await k.waitFor(() => `!document.querySelector('[data-checklist]')`);
  await noPageErrors(k, 'Dashboard');
});

step('The Project links open Pilotlight’s GitHub pages', async (k) => {
  await k.go('Help');
  const before = k.launches().length;
  await k.click('Pilotlight on GitHub');
  await k.click('Releases and changes');
  await k.click('Report a problem');
  const urls = k.launches().slice(before).map((l) => l.args.at(-1));
  assert.deepEqual(urls, [
    'https://github.com/Nox-code/pilotlight',
    'https://github.com/Nox-code/pilotlight/releases',
    'https://github.com/Nox-code/pilotlight/issues/new/choose',
  ]);
  await noPageErrors(k, 'Help');
});

step('A web link in a guide opens in the browser', async (k) => {
  await k.go('Help');
  await k.click('Mail', { within: 'nav[aria-label="Guides"]' });
  await k.waitFor(() => `document.querySelector('[data-doc-page]')?.dataset.docPage === 'mail'`);
  const before = k.launches().length;
  await k.click('Mailpit', { within: 'article' });
  for (let i = 0; i < 50 && k.launches().length === before; i++) await new Promise((r) => setTimeout(r, 100));
  const urls = k.launches().slice(before).map((l) => l.args.at(-1));
  assert.deepEqual(urls, ['https://mailpit.axllent.org']);
  await noPageErrors(k, 'Help');
});
