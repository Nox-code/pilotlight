// Builds the scratch template the e2e tests and docs screenshots copy their homes from
// (`PILOTLIGHT_E2E_TEMPLATE`, default C:\dev\pilotlight-live-tpl). It drives the sandboxed Pilotlight
// the way a person would: a new stack folder, then Setup's own installers (downloaded from the
// upstreams and checksummed), then spare ports so it never clashes with a stack you already run.
//
//   pnpm e2e:setup            PHP, Apache, Nginx, MariaDB, Composer, HeidiSQL, Adminer (~400 MB)
//   pnpm e2e:setup --extras   also PostgreSQL, Redis, Memcached and cloudflared (~+250 MB)
//
// Ports: Apache and Nginx 8089, MariaDB 3307 (PostgreSQL keeps 5432). Refuses a template folder that
// already has files in it: delete it first to rebuild.
import fs from 'node:fs';
import path from 'node:path';
import { Pilotlight, TEMPLATE } from './lib/pilotlight.mjs';

const extras = process.argv.includes('--extras');
const TOOLS = ['php', 'apache', 'nginx', 'mariadb', 'composer', 'heidisql', 'adminer'];
const EXTRAS = ['postgresql', 'redis', 'memcached', 'cloudflared'];
const PORTS = { apache: 8089, nginx: 8089, mysql: 3307 };

const home = path.join(TEMPLATE, 'home');
const stack = path.join(TEMPLATE, 'stack');

function fail(msg) {
  console.error(`e2e:setup: ${msg}`);
  process.exit(1);
}

if (fs.existsSync(TEMPLATE) && fs.readdirSync(TEMPLATE).length) {
  fail(`${TEMPLATE} already has files in it. Delete it to rebuild, or set PILOTLIGHT_E2E_TEMPLATE to another folder.`);
}
// Apache and PHP need the Visual C++ runtime; Setup installs it with winget, which the sandbox refuses
if (!fs.existsSync(path.join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'vcruntime140.dll'))) {
  fail('the Visual C++ runtime is missing. Install it first: winget install Microsoft.VCRedist.2015+.x64');
}

/** Replaces `from` (a regex matching whole lines) in a file, and insists it matched. */
function edit(file, from, to) {
  const text = fs.readFileSync(file, 'utf8');
  if (!from.test(text)) fail(`${file}: no line matches ${from}`);
  fs.writeFileSync(file, text.replace(from, to));
}

function setPorts(cfg) {
  for (const [svc, port] of Object.entries(PORTS)) {
    edit(path.join(home, 'services', `${svc}.toml`), /^port = \d+(\r?)$/m, `port = ${port}$1`);
  }
  const bin = path.join(stack, 'bin');
  edit(path.join(bin, 'apache', cfg.versions.apache, 'conf', 'httpd.conf'), /^Listen 80(\r?)$/m, `Listen ${PORTS.apache}$1`);
  edit(path.join(bin, 'mysql', cfg.versions.mysql, 'my.ini'), /^port=3306(\r?)$/gm, `port=${PORTS.mysql}$1`);
}

function writeSites() {
  const www = path.join(stack, 'www');
  fs.writeFileSync(path.join(www, 'index.php'), "<?php echo 'pilotlight-ok ', PHP_VERSION, ' ', extension_loaded('pdo_mysql') ? 'pdo' : 'nopdo';");
  // kl-slim: a small front-controller site (07-config pins its PHP and fetches it)
  const slim = path.join(www, 'kl-slim', 'public');
  fs.mkdirSync(slim, { recursive: true });
  fs.writeFileSync(path.join(slim, 'index.php'), "<?php\nheader('Content-Type: text/plain');\necho 'kl-slim on PHP ', PHP_VERSION, ' ', $_SERVER['REQUEST_URI'];\n");
}

fs.mkdirSync(home, { recursive: true });
// root names the stack folder before it exists; create_root makes it below
fs.writeFileSync(
  path.join(home, 'pilotlight.json'),
  JSON.stringify({ root: stack, prefs: { closeToTray: false, startOnLaunch: false, launchAtLogin: false, notifyCrash: false, webServer: 'apache' } }, null, 2),
);

// keep: true always. Without it close() deletes the home's parent, which is the template itself.
let k = await Pilotlight.boot({ name: 'template-setup', home, keep: true });
try {
  await k.invoke('create_root', { root: stack });
  for (const tool of extras ? [...TOOLS, ...EXTRAS] : TOOLS) {
    const t = Date.now();
    process.stdout.write(`installing ${tool}... `);
    const r = await k.invoke('install_tool', { tool, version: null }, { busyWait: 600000 });
    console.log(`${r.version} (${Math.round((Date.now() - t) / 1000)} s)`);
    for (const w of r.warnings ?? []) console.log(`  warning: ${w}`);
  }
  const cfg = JSON.parse(fs.readFileSync(path.join(home, 'pilotlight.json'), 'utf8'));
  setPorts(cfg);
  writeSites();
} finally {
  await k.close({ keep: true });
}

// boot again so Pilotlight reads the new ports, then prove the stack serves
k = await Pilotlight.boot({ name: 'template-setup', home, keep: true });
try {
  await k.invoke('start_service', { name: 'apache' });
  await k.waitService('apache');
  const r = await k.waitHttp('localhost', '/index.php');
  if (!r.body.startsWith('pilotlight-ok')) fail(`http://localhost:${PORTS.apache}/index.php answered ${r.status}: ${r.body.slice(0, 200)}`);
  console.log(`Apache on ${PORTS.apache}: ${r.body}`);
  await k.invoke('start_service', { name: 'mysql' });
  await k.waitService('mysql');
  console.log(`MariaDB on ${PORTS.mysql}: running`);
} finally {
  await k.close({ keep: true });
}
for (const d of ['logs', 'downloads', 'backups']) fs.rmSync(path.join(home, d), { recursive: true, force: true });
console.log(`\nTemplate ready in ${TEMPLATE}. Run the end-to-end tests with: pnpm e2e`);
