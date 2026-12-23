// Screenshots for the user guide: `pnpm docs:shots [name ...]`.
//
// Boots the sandboxed app (default theme, 1240x800 window) on a demo stack whose site folders have
// friendly names, takes each shot below and saves it as docs/images/<name>.webp. The demo stack
// lives in <PILOTLIGHT_E2E_WORK>\docs-stack: `bin`, `data` and `etc\ssl` are junctions into the
// e2e template's stack and each site in `www` is a junction to one of its sites, so nothing large is
// copied. It is kept between runs and never deleted recursively (that would follow the junctions).
//
// `themes` shoots the running Dashboard in every built-in theme and puts them on one contact sheet,
// docs/images/themes.webp (docs/themes.md).
//
// With --text, the visible text of each page is saved next to its PNG in e2e/out/docs.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { EXE, makeHome, Pilotlight, REPO, TEMPLATE, WORK } from './lib/pilotlight.mjs';

const only = process.argv.slice(2).filter((a) => !a.startsWith('--'));
const withText = process.argv.includes('--text');
const OUT = path.join(REPO, 'e2e', 'out', 'docs');
const IMAGES = path.join(REPO, 'docs', 'images');

// ---- demo stack ------------------------------------------------------------------------------

const STACK = path.join(WORK, 'docs-stack');
const SITES = { blog: 'kl-wp', storefront: 'kl-sym', api: 'kl-slim', crm: 'kl-pg' };
const laravel = (app, db) => ({
  artisan: '#!/usr/bin/env php\n<?php\n',
  'composer.json': JSON.stringify({ name: `acme/${app}`, require: { php: '^8.3', 'laravel/framework': '^12.0' } }, null, 2),
  'package.json': JSON.stringify({ private: true, scripts: { dev: 'vite', build: 'vite build' } }, null, 2),
  'public/index.php': '<?php\n',
  // enough of an installed app that Doctor finds a few things to fix, not a broken site
  'vendor/autoload.php': '<?php\n',
  ...Object.fromEntries(['storage/logs', 'storage/framework/cache', 'storage/framework/sessions', 'storage/framework/views', 'bootstrap/cache'].map((d) => [`${d}/.gitignore`, '*\n'])),
  '.env': `APP_NAME=${app}\nAPP_KEY=base64:${'A'.repeat(43)}=\nAPP_URL=http://${app}.test\nDB_CONNECTION=mysql\nDB_HOST=127.0.0.1\nDB_PORT=3307\nDB_DATABASE=${db}\nDB_USERNAME=root\nDB_PASSWORD=\n`,
});
const DEMO_SITES = {
  blog: { 'index.php': '<?php\n', 'wp-config.php': '<?php\n' },
  api: { 'composer.json': JSON.stringify({ require: { 'slim/slim': '^4.14' } }, null, 2), 'public/index.php': '<?php\n' },
  crm: laravel('crm', 'crm'),
  storefront: laravel('storefront', 'storefront'),
};

function junction(link, target) {
  if (fs.existsSync(link)) return;
  fs.mkdirSync(path.dirname(link), { recursive: true });
  fs.symlinkSync(target, link, 'junction');
}

function demoStack() {
  const tpl = path.join(TEMPLATE, 'stack');
  // bin is a real folder of per-tool junctions, so tools installed for the docs (Mailpit) stay out
  // of the template
  for (const tool of fs.readdirSync(path.join(tpl, 'bin'))) {
    if (tool !== 'apache') junction(path.join(STACK, 'bin', tool), path.join(tpl, 'bin', tool));
  }
  // Apache is a real copy (43 MB): its httpd.conf names the stack's own folders, so it must point
  // at this stack rather than the template's
  const apache = path.join(STACK, 'bin', 'apache');
  if (!fs.existsSync(apache)) {
    fs.cpSync(path.join(tpl, 'bin', 'apache'), apache, { recursive: true });
    for (const v of fs.readdirSync(apache)) {
      const conf = path.join(apache, v, 'conf', 'httpd.conf');
      if (!fs.existsSync(conf)) continue;
      const fwd = (p) => p.replaceAll('\\', '/');
      fs.writeFileSync(conf, fs.readFileSync(conf, 'utf8').replaceAll(fwd(tpl), fwd(STACK)));
    }
  }
  junction(path.join(STACK, 'data'), path.join(tpl, 'data'));
  junction(path.join(STACK, 'etc', 'ssl'), path.join(tpl, 'etc', 'ssl'));
  fs.mkdirSync(path.join(STACK, 'tmp'), { recursive: true });
  // the Apache PHP wiring httpd.conf includes, pointed at this stack
  fs.mkdirSync(path.join(STACK, 'etc', 'pilotlight', 'sites'), { recursive: true });
  junction(path.join(STACK, 'etc', 'pilotlight', 'modules'), path.join(tpl, 'etc', 'pilotlight', 'modules'));
  const phpConf = path.join(STACK, 'etc', 'pilotlight', 'apache-php.conf');
  if (!fs.existsSync(phpConf)) {
    const fwd = (p) => p.replaceAll('\\', '/');
    const text = fs.readFileSync(path.join(tpl, 'etc', 'pilotlight', 'apache-php.conf'), 'utf8');
    fs.writeFileSync(phpConf, text.replaceAll(fwd(tpl), fwd(STACK)).replaceAll(tpl, STACK));
  }
  // small stand-in projects named for the screenshots (never served)
  for (const [name, files] of Object.entries(DEMO_SITES)) {
    for (const [file, text] of Object.entries(files)) {
      const f = path.join(STACK, 'www', name, file);
      fs.mkdirSync(path.dirname(f), { recursive: true });
      fs.writeFileSync(f, text);
    }
  }
  return STACK;
}

// ---- privacy -----------------------------------------------------------------------------------

// The pages show real paths (the user's PATH, home folder, PC name). Before each shot every text
// node and input value is rewritten so the images show a generic install instead.
const user = os.userInfo().username;
const SCRUB = [
  [EXE, 'C:\\Users\\you\\AppData\\Local\\Pilotlight\\pilotlight.exe'],
  [STACK, 'C:\\pilotlight'],
  [path.join(TEMPLATE, 'stack'), 'C:\\pilotlight'],
  [path.join(WORK, 'docs', 'home'), 'C:\\Users\\you\\AppData\\Local\\Pilotlight'],
  [`C:\\Users\\${user}`, 'C:\\Users\\you'],
  [os.hostname(), 'MY-PC'],
  // other installs on the maintainer's PATH (Setup's "on PATH" lines): a neutral folder, not the stack's
  ['C:\\laragon', 'C:\\tools'],
  // the template's own databases
  ['kl_wp', 'wordpress'],
  ['uidemo', 'shop'],
  ...Object.entries(SITES).map(([name, site]) => [site, name]),
];
// each rule also in its forward-slash spelling (Apache paths)
const RULES = SCRUB.flatMap(([from, to]) => [
  [from, to],
  [from.replaceAll('\\', '/'), to.replaceAll('\\', '/')],
]);

/** Runs in the page: rewrites text nodes, input values, titles and placeholders by `rules`. */
function scrubPage(rules) {
  const esc = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const res = rules.map(([f, t]) => [new RegExp(esc(f), 'gi'), t]);
  const fix = (s) => res.reduce((acc, [r, t]) => acc.replace(r, t), s);
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const v = fix(n.nodeValue);
    if (v !== n.nodeValue) n.nodeValue = v;
  }
  for (const el of document.querySelectorAll('input, textarea')) if (el.value) el.value = fix(el.value);
  for (const el of document.querySelectorAll('[title]')) el.title = fix(el.title);
  for (const el of document.querySelectorAll('[placeholder]')) el.placeholder = fix(el.placeholder);
  return true;
}
const SCRUB_JS = `(${scrubPage.toString()})(${JSON.stringify(RULES)})`;

/** A user-facing path or name the scrub missed, if any (checked after scrubbing). Covers what a
 *  screenshot can show besides text: input values and placeholders, which innerText leaves out. */
async function leak(k) {
  const text = await k.eval(`[
    document.body.innerText,
    ...[...document.querySelectorAll('input, textarea')].flatMap((el) => [el.value, el.placeholder]),
    ...[...document.querySelectorAll('[title]')].map((el) => el.title),
  ].join('\\n')`);
  return [user, os.hostname(), 'pilotlight-e2e', 'pilotlight-live-tpl', 'pilotlight-target', 'OneDrive'].find((w) => text.toLowerCase().includes(w.toLowerCase()));
}

// ---- the shots ---------------------------------------------------------------------------------

const settle = (ms = 700) => new Promise((r) => setTimeout(r, ms));

/** Opens the page, waits for it to load, and drops focus so no button shows a focus ring. */
async function page(k, label, waitText) {
  await k.go(label);
  if (waitText) await k.waitFor(waitText, { timeout: 20000 });
  await k.eval('document.activeElement?.blur?.(), true');
  await settle();
}

const SHOTS = [
  ['dashboard-first-run', async (k) => page(k, 'Dashboard', 'Get set up')],
  ['setup', async (k) => page(k, 'Setup', 'Stack')],
  ['php', async (k) => page(k, 'PHP', 'Versions')],
  ['sites', async (k) => page(k, 'Sites', 'storefront')],
  [
    'new-site',
    async (k) => {
      await page(k, 'Sites', 'storefront');
      await k.click('New site');
      await k.waitFor(() => `!document.body.innerText.includes('Checking what this PC can build')`, { timeout: 60000 });
      await k.fill('input', 'shop');
      await settle();
    },
    async (k) => k.press('Escape'),
  ],
  [
    'stack-running',
    async (k) => {
      await k.eval(`localStorage.setItem('pilotlight.checklist.dismissed', '1'), location.reload(), true`);
      await k.ready();
      if (!fs.existsSync(path.join(STACK, 'bin', 'mailpit', 'mailpit.exe'))) await k.invoke('install_tool', { tool: 'mailpit', version: null }, { busyWait: 300000 });
      await k.invoke('list_services'); // re-reads the manifests, so a fresh Mailpit can start
      for (const s of ['apache', 'mysql', 'mailpit', 'redis']) {
        await k.invoke('start_service', { name: s });
        await k.waitService(s);
      }
      await page(k, 'Dashboard', 'in use by Pilotlight');
      await settle(1500);
    },
  ],
  [
    'site-tools',
    async (k) => {
      await page(k, 'Sites', 'crm.test');
      await k.click('Tools', { near: 'crm.test' });
      await settle(1200);
      await k.eval('document.activeElement?.blur?.(), true');
    },
  ],
  ['databases', async (k) => page(k, 'Databases', 'crm')],
  ['mail', async (k) => page(k, 'Mail', 'Mailpit')],
  ['actions', async (k) => page(k, 'Actions')],
  ['schedules', async (k) => page(k, 'Schedules')],
  ['config', async (k) => page(k, 'Config', 'httpd.conf')],
  [
    'monitor',
    async (k) => {
      await page(k, 'Monitor');
      await settle(8000); // a few samples for the sparklines
    },
  ],
  [
    'logs',
    async (k) => {
      await page(k, 'Logs');
      // the first log with several lines in it, the web server's before the others'
      const ids = await k.eval(`[...document.querySelectorAll('main select optgroup')]
        .sort((a, b) => /apache/i.test(b.label) - /apache/i.test(a.label))
        .flatMap((g) => [...g.children].map((o) => o.value))`);
      let found = false;
      for (const id of ids) {
        await k.eval(`(() => {
          const sel = document.querySelector('main select');
          sel.value = ${JSON.stringify(id)};
          sel.dispatchEvent(new Event('change', { bubbles: true }));
          return true;
        })()`);
        await settle(1000);
        const lines = await k.eval(`Number(/All \\((\\d+)\\)/.exec(document.querySelector('main').innerText)?.[1] ?? 0)`);
        if ((found = lines >= 3)) break;
      }
      if (!found) throw new Error('no log has any lines');
    },
  ],
  [
    'doctor',
    async (k) => {
      await page(k, 'Doctor');
      await k.waitFor('Check again', { timeout: 60000 });
      await settle(1500);
    },
  ],
  ['certificates', async (k) => page(k, 'Certificates', 'CA bundle')],
  ['settings', async (k) => page(k, 'Settings', 'Stack root')],
  [
    'agents',
    async (k) => {
      await k.invoke('set_prefs', { patch: { agentAccess: true } });
      await k.eval('location.reload(), true');
      await k.ready();
      await page(k, 'Settings', 'claude mcp add');
      // scroll the page area only: scrollIntoView would also shift the whole window
      await k.eval(`(() => {
        const main = document.querySelector('main');
        main.scrollTop += document.getElementById('agent-h').getBoundingClientRect().top - main.getBoundingClientRect().top - 24;
        return true;
      })()`);
      await settle();
    },
    async (k) => {
      await k.invoke('set_prefs', { patch: { agentAccess: false } });
      await k.eval('location.reload(), true');
      await k.ready();
    },
  ],
  [
    'palette',
    async (k) => {
      await page(k, 'Dashboard');
      await k.eval(`window.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', ctrlKey: true })), true`);
      await settle(300);
      await k.fill('input[role=combobox]', 'php');
      await settle();
    },
    async (k) => k.press('Escape'),
  ],
  ['help', async (k) => page(k, 'Help')],
];

// ---- run ---------------------------------------------------------------------------------------

const home = makeHome('docs');
const cfgFile = path.join(home, 'pilotlight.json');
const cfg = JSON.parse(fs.readFileSync(cfgFile, 'utf8'));
cfg.root = demoStack();
cfg.prefs = { ...cfg.prefs, theme: 'soot', sitesHttps: false, webServer: 'apache' };
fs.writeFileSync(cfgFile, JSON.stringify(cfg, null, 2));
// the template gives Nginx Apache's port; a stopped Nginx would show as a port conflict
const nginxToml = path.join(home, 'services', 'nginx.toml');
if (fs.existsSync(nginxToml)) fs.writeFileSync(nginxToml, fs.readFileSync(nginxToml, 'utf8').replace(/^port = 8089$/m, 'port = 8080'));

fs.mkdirSync(OUT, { recursive: true });
fs.mkdirSync(IMAGES, { recursive: true });
const k = await Pilotlight.boot({ name: 'docs', home });
await k.invoke('apply_sites').catch(() => {}); // writes the vhosts; the hosts file is refused in sandbox mode
await k.invoke('ensure_apache_include').catch((e) => console.log(`(Apache include: ${e.message})`));
const taken = [];
/** [png, theme name] for the contact sheet. */
let themeShots = [];

/** The Dashboard (stack running) in each built-in theme, in Settings' order; puts the default back. */
async function shootThemes(k) {
  const list = (await k.invoke('list_themes')).themes.filter((t) => t.builtin);
  const shots = [];
  try {
    for (const t of list) {
      await k.invoke('set_prefs', { patch: { theme: t.id } });
      await k.eval('location.reload(), true');
      await k.ready();
      await page(k, 'Dashboard');
      await settle(800);
      await k.eval(SCRUB_JS);
      const leaked = await leak(k);
      if (leaked) throw new Error(`theme ${t.id}: the page still shows "${leaked}" after scrubbing; not saving it`);
      shots.push([await k.shot(path.join(OUT, `theme-${t.id}.png`)), t.name]);
    }
  } finally {
    await k.invoke('set_prefs', { patch: { theme: 'soot' } });
  }
  return shots;
}

try {
  for (const [name, take, after] of SHOTS) {
    if (only.length && !only.includes(name) && !(name === 'stack-running' && only.some((o) => ['databases', 'mail', 'monitor', 'logs', 'doctor', 'themes'].includes(o)))) continue;
    process.stdout.write(`${name} ... `);
    try {
      await take(k);
      fs.rmSync(path.join(OUT, `FAILED-${name}.png`), { force: true }); // an earlier run's
    } catch (e) {
      await k.shot(path.join(OUT, `FAILED-${name}.png`));
      throw e;
    }
    await k.eval(SCRUB_JS);
    const leaked = await leak(k);
    if (leaked) throw new Error(`${name}: the page still shows "${leaked}" after scrubbing; not saving it`);
    const png = await k.shot(path.join(OUT, `${name}.png`));
    if (withText) fs.writeFileSync(path.join(OUT, `${name}.txt`), await k.eval('document.body.innerText'));
    if (after) await after(k);
    taken.push(png);
    console.log('ok');
  }
  if (!only.length || only.includes('themes')) {
    process.stdout.write('themes ... ');
    themeShots = await shootThemes(k);
    console.log(`ok (${themeShots.length})`);
  }
} finally {
  await k.close();
}

// PNG -> WebP (Pillow): small enough to bundle, sharp enough for UI text
const py = `import sys
from PIL import Image
for src in sys.argv[2:]:
    name = src.replace('\\\\', '/').rsplit('/', 1)[1].rsplit('.', 1)[0]
    Image.open(src).convert('RGB').save(sys.argv[1] + '/' + name + '.webp', 'WEBP', quality=84, method=6)
`;
if (taken.length) execFileSync('python', ['-c', py, IMAGES, ...taken], { stdio: 'inherit' });

// the themes on one sheet: three across, each a third of the window with its name under it
const sheet = `import sys, json
from PIL import Image, ImageDraw, ImageFont
shots = json.loads(sys.argv[2])
cols, w, pad, label = 3, 400, 16, 30
thumbs = [(Image.open(p).convert('RGB'), n) for p, n in shots]
h = round(thumbs[0][0].height * w / thumbs[0][0].width)
rows = (len(thumbs) + cols - 1) // cols
out = Image.new('RGB', (pad + cols * (w + pad), pad + rows * (h + label + pad)), (24, 22, 20))
draw = ImageDraw.Draw(out)
try:
    font = ImageFont.truetype('segoeui.ttf', 17)
except OSError:
    font = ImageFont.load_default()
for i, (img, name) in enumerate(thumbs):
    x, y = pad + (i % cols) * (w + pad), pad + (i // cols) * (h + label + pad)
    out.paste(img.resize((w, h), Image.LANCZOS), (x, y))
    draw.text((x, y + h + 6), name, fill=(236, 230, 222), font=font)
out.save(sys.argv[1], 'WEBP', quality=80, method=6)
`;
if (themeShots.length) {
  execFileSync('python', ['-c', sheet, path.join(IMAGES, 'themes.webp'), JSON.stringify(themeShots)], { stdio: 'inherit' });
  console.log(`themes.webp: ${themeShots.length} themes (${Math.round(fs.statSync(path.join(IMAGES, 'themes.webp')).size / 1024)} KB)`);
}
const total = taken.reduce((n, f) => n + fs.statSync(path.join(IMAGES, `${path.basename(f, '.png')}.webp`)).size, 0);
console.log(`${taken.length} images in docs/images (${Math.round(total / 1024)} KB)`);
