// Boots the real Pilotlight (debug build, live Vite frontend) on a scratch PILOTLIGHT_HOME in sandbox mode and
// drives it over the Chrome DevTools Protocol. Used by e2e/tests/*.test.mjs and e2e/cli.mjs.
//
// Safety: PILOTLIGHT_SANDBOX makes Pilotlight refuse the hosts file, user Path, Run key, certificate store,
// winget and Windows services, and record (not start) the programs it would open. The scratch
// home is a copy of a template home whose stack must be a scratch stack too (never Laragon's).
import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import { request as httpRequest } from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');
export const TEMPLATE = process.env.PILOTLIGHT_E2E_TEMPLATE ?? 'C:\\dev\\pilotlight-live-tpl';
export const WORK = process.env.PILOTLIGHT_E2E_WORK ?? 'C:\\dev\\pilotlight-e2e';
/** Cargo's target folder, wherever this checkout's config (or CARGO_TARGET_DIR) puts it. */
function targetDir() {
  const manifest = path.join(REPO, 'src-tauri', 'Cargo.toml');
  const out = execFileSync('cargo', ['metadata', '--format-version', '1', '--no-deps', '--manifest-path', manifest], {
    cwd: path.dirname(manifest),
    encoding: 'utf8',
    maxBuffer: 64 * 1024 * 1024,
  });
  return JSON.parse(out).target_directory;
}
export const EXE = path.join(targetDir(), 'debug', 'pilotlight.exe');
const VITE = 'http://localhost:1420';

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Paths a scratch home or stack must never be in. */
function assertScratch(p, what) {
  const low = p.toLowerCase();
  for (const bad of ['laragon', 'onedrive', '\\appdata\\']) {
    if (low.includes(bad)) throw new Error(`e2e: refusing ${what} ${p} (contains ${bad})`);
  }
}

async function freePort() {
  return new Promise((res, rej) => {
    const s = net.createServer();
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => res(port));
    });
    s.on('error', rej);
  });
}

async function up(url) {
  try {
    await fetch(url, { signal: AbortSignal.timeout(1500) });
    return true;
  } catch {
    return false;
  }
}

async function until(fn, timeout, what) {
  const end = Date.now() + timeout;
  let last;
  while (Date.now() < end) {
    try {
      const v = await fn();
      if (v) return v;
    } catch (e) {
      last = e;
    }
    await sleep(150);
  }
  throw new Error(`timed out after ${timeout} ms waiting for ${what}${last ? `: ${last.message}` : ''}`);
}

/** `cargo build` of the debug exe (quick when nothing changed). */
export function build() {
  execFileSync('cargo', ['build', '--quiet', '--manifest-path', path.join(REPO, 'src-tauri', 'Cargo.toml')], { stdio: 'inherit' });
}

/** Starts Vite unless something already answers on 1420. Returns its pid when this call started it. */
export async function ensureVite() {
  if (await up(VITE)) return null;
  const log = fs.openSync(path.join(WORK, 'vite.log'), 'a');
  const vite = spawn(process.execPath, [path.join(REPO, 'node_modules', 'vite', 'bin', 'vite.js')], {
    cwd: REPO,
    detached: true,
    stdio: ['ignore', log, log],
    windowsHide: true,
  });
  vite.unref();
  await until(() => up(VITE), 30000, 'Vite on :1420');
  return vite.pid;
}

/**
 * Makes a scratch home: a copy of the template's home (or an empty one), with `prefs` merged into
 * pilotlight.json. Returns its path.
 */
export function makeHome(name, { empty = false, prefs = {}, versions = {} } = {}) {
  const home = path.join(WORK, name, 'home');
  assertScratch(home, 'home');
  fs.rmSync(path.dirname(home), { recursive: true, force: true });
  if (empty) {
    // a pilotlight.json naming an empty scratch folder: without one Pilotlight would pick C:\laragon
    fs.mkdirSync(home, { recursive: true });
    const root = path.join(path.dirname(home), 'no-stack');
    const prefs0 = { closeToTray: false, startOnLaunch: false, launchAtLogin: false, notifyCrash: false, ...prefs };
    fs.writeFileSync(path.join(home, 'pilotlight.json'), JSON.stringify({ root, versions, prefs: prefs0 }, null, 2));
    return home;
  }
  const src = path.join(TEMPLATE, 'home');
  fs.cpSync(src, home, { recursive: true, filter: (s) => !/[\\/](logs|downloads|backups)([\\/]|$)/.test(s.slice(src.length)) });
  const cfgFile = path.join(home, 'pilotlight.json');
  const cfg = JSON.parse(fs.readFileSync(cfgFile, 'utf8'));
  assertScratch(cfg.root, 'stack root');
  // never hide to the tray or start things on its own in a test run
  cfg.prefs = { ...cfg.prefs, closeToTray: false, startOnLaunch: false, launchAtLogin: false, notifyCrash: false, ...prefs };
  cfg.versions = { ...cfg.versions, ...versions };
  fs.writeFileSync(cfgFile, JSON.stringify(cfg, null, 2));
  return home;
}

export class Pilotlight {
  /**
   * Builds (unless `build: false`), starts Vite if needed, makes a scratch home and launches Pilotlight.
   * Options: name (folder under WORK), empty (first-run home), prefs, versions, build, home
   * (an existing home to reuse), keep (leave the home on close), env (extra environment variables).
   */
  static async boot(opts = {}) {
    const name = opts.name ?? `run-${Date.now()}`;
    fs.mkdirSync(WORK, { recursive: true });
    if (opts.build !== false && !process.env.PILOTLIGHT_E2E_BUILT) build();
    const vitePid = await ensureVite();
    const home = opts.home ?? makeHome(name, opts);
    assertScratch(home, 'home');
    const port = await freePort();
    const launches = path.join(home, 'sandbox-launches.jsonl');
    // Pilotlight writes its own pilotlight.log in the home; stdout and stderr (a debug build echoes
    // the log there, plus anything a crash prints) go to a file of their own.
    const log = fs.openSync(path.join(home, 'stderr.log'), 'a');
    const child = spawn(EXE, [], {
      cwd: home,
      detached: true,
      stdio: ['ignore', log, log],
      env: {
        ...process.env,
        PILOTLIGHT_HOME: home,
        PILOTLIGHT_SANDBOX: launches,
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
        ...opts.env,
      },
    });
    child.unref();
    const k = new Pilotlight({ pid: child.pid, port, home, vitePid, keep: !!opts.keep, name });
    try {
      await k.connect(40000);
      await k.ready();
      // the stack Pilotlight actually uses must be scratch too, or nothing else may run
      const cfg = await k.invoke('get_config');
      assertScratch(cfg.root ?? '', 'stack root');
    } catch (e) {
      await k.close({ keep: true });
      throw new Error(`${e.message}\n(pilotlight log: ${path.join(home, 'pilotlight.log')})`);
    }
    return k;
  }

  /** Attaches to a Pilotlight that is already running with CDP on `port` (see e2e/cli.mjs). */
  static async attach(session) {
    const k = new Pilotlight(session);
    await k.connect(5000);
    return k;
  }

  constructor({ pid, port, home, vitePid = null, keep = false, name = '' }) {
    Object.assign(this, { pid, port, home, vitePid, keep, name });
    this.out = path.join(REPO, 'e2e', 'out', name || 'session');
  }

  session() {
    const { pid, port, home, vitePid, keep, name } = this;
    return { pid, port, home, vitePid, keep, name };
  }

  // ---- CDP --------------------------------------------------------------------------------

  async connect(timeout) {
    const page = await until(async () => {
      const list = await (await fetch(`http://127.0.0.1:${this.port}/json`)).json();
      return list.find((t) => t.type === 'page' && t.url.startsWith(VITE));
    }, timeout, `Pilotlight's webview on CDP port ${this.port}`);
    this.ws = new WebSocket(page.webSocketDebuggerUrl);
    this.seq = 0;
    this.pending = new Map();
    this.ws.addEventListener('message', (e) => {
      const m = JSON.parse(e.data);
      const p = m.id && this.pending.get(m.id);
      if (p) {
        this.pending.delete(m.id);
        m.error ? p.rej(new Error(`${m.error.message}`)) : p.res(m.result);
      }
    });
    await new Promise((res, rej) => {
      this.ws.addEventListener('open', res, { once: true });
      this.ws.addEventListener('error', () => rej(new Error('CDP websocket failed')), { once: true });
    });
    // collects page errors where any later connection (the CLI) can read them
    const collector = `(() => { if (window.__e2e) return; window.__e2e = { errors: [] };
      const push = (kind, msg) => window.__e2e.errors.push({ kind, msg: String(msg).slice(0, 500), at: Date.now() });
      addEventListener('error', (e) => push('error', e.message));
      addEventListener('unhandledrejection', (e) => push('rejection', e.reason?.message ?? e.reason));
      const ce = console.error.bind(console);
      console.error = (...a) => { push('console', a.map((x) => x?.message ?? (typeof x === 'string' ? x : JSON.stringify(x))).join(' ')); ce(...a); };
    })()`;
    await this.cdp('Page.addScriptToEvaluateOnNewDocument', { source: collector });
    await this.cdp('Runtime.evaluate', { expression: collector });
  }

  cdp(method, params = {}) {
    const id = ++this.seq;
    return new Promise((res, rej) => {
      this.pending.set(id, { res, rej });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }

  /** Evaluates `js` (an expression; promises are awaited) in the page and returns its value. */
  async eval(js) {
    const r = await this.cdp('Runtime.evaluate', { expression: js, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) {
      const d = r.exceptionDetails;
      throw new Error(d.exception?.description ?? d.exception?.value ?? d.text);
    }
    return r.result.value;
  }

  /** Calls a Tauri command the way the frontend does. Rejects with Pilotlight's error; waits (up to
   *  `busyWait` ms) while another operation is running, as a person would. */
  async invoke(cmd, args = {}, { busyWait = 60000 } = {}) {
    const end = Date.now() + busyWait;
    let r;
    for (;;) {
      r = await this.eval(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})
        .then((v) => ({ ok: true, v }), (e) => ({ ok: false, e }))`);
      if (r.ok || r.e?.kind !== 'busy' || Date.now() > end) break;
      await sleep(250);
    }
    if (!r.ok) throw Object.assign(new Error(`${cmd}: ${typeof r.e === 'string' ? r.e : JSON.stringify(r.e)}`), { pilotlight: r.e });
    return r.v;
  }

  /** Waits until the app has mounted its navigation. */
  async ready(timeout = 30000) {
    await until(() => this.eval(`!!window.__TAURI_INTERNALS__ && !!document.querySelector('nav[aria-label="Main"] button')`), timeout, 'the app to mount');
  }

  // ---- reading and acting ----------------------------------------------------------------

  /** The visible text of the main area (or of `selector`). */
  text(selector = 'main') {
    return this.eval(`(document.querySelector(${JSON.stringify(selector)}) ?? document.body).innerText`);
  }

  /** Waits until `what` (a string to find in the page text, a RegExp, or a JS expression in a
   *  function `() => "js"`) holds. Returns the page text. */
  async waitFor(what, { timeout = 15000, selector = 'body' } = {}) {
    if (typeof what === 'function') {
      const js = what();
      return until(() => this.eval(js), timeout, js);
    }
    return until(async () => {
      const t = await this.text(selector);
      return (what instanceof RegExp ? what.test(t) : t.includes(what)) && t;
    }, timeout, `${what}`);
  }

  /** Goes to a view by its navigation label (Dashboard, Sites, Databases, ...). */
  async go(label) {
    await this.click(label, { within: 'nav[aria-label="Main"]' });
    await this.waitFor(() => `!!document.querySelector('nav[aria-label="Main"] button[aria-current="page"]')?.innerText.trim().startsWith(${JSON.stringify(label)})`);
  }

  /**
   * Finds a visible, enabled control whose text, aria-label or title matches `label` (exact after
   * trimming, else a RegExp), optionally inside `within` (a selector, or a text that the closest
   * enclosing row/card contains). Returns its centre, or throws listing what was there.
   */
  async locate(label, { within = null, near = null, role = 'button,a,[role=button],[role=tab],label,summary,input[type=checkbox],select', nth = 0 } = {}) {
    const lbl = label instanceof RegExp ? { re: label.source, flags: label.flags } : { s: label };
    const r = await this.eval(`(() => {
      const lbl = ${JSON.stringify(lbl)};
      const match = (t) => { t = (t ?? '').replace(/\\s+/g, ' ').trim(); return lbl.re ? new RegExp(lbl.re, lbl.flags).test(t) : t === lbl.s; };
      let scope = document;
      ${within ? `scope = document.querySelector(${JSON.stringify(within)}); if (!scope) return { err: 'no ' + ${JSON.stringify(within)} };` : ''}
      const visible = (el) => { const b = el.getBoundingClientRect(); return b.width > 0 && b.height > 0 && getComputedStyle(el).visibility !== 'hidden'; };
      let all = [...scope.querySelectorAll(${JSON.stringify(role)})].filter(visible);
      let hits = all.filter((el) => match(el.innerText) || match(el.getAttribute('aria-label')) || match(el.title) || match(el.value));
      ${near ? `// keep the controls whose smallest ancestor holding the text is smallest (that row, not the list)
      const depth = (el) => { for (let p = el.parentElement; p; p = p.parentElement) if (p.innerText?.includes(${JSON.stringify(near)})) return p.innerText.length; return Infinity; };
      const best = Math.min(...hits.map(depth));
      hits = best === Infinity ? [] : hits.filter((el) => depth(el) === best);
      all = all.filter((el) => depth(el) !== Infinity);` : ''}
      const el = hits[${nth}];
      if (!el) return { err: 'not found', seen: all.map((e) => (e.innerText || e.getAttribute('aria-label') || e.title || '').trim()).filter(Boolean).slice(0, 60) };
      if (el.disabled || el.getAttribute('aria-disabled') === 'true') return { err: 'disabled', why: el.title || '' };
      el.scrollIntoView({ block: 'center', inline: 'center' });
      const b = el.getBoundingClientRect();
      return { x: b.left + b.width / 2, y: b.top + b.height / 2 };
    })()`);
    if (r.err === 'disabled') throw new Error(`"${label}" is disabled${r.why ? ` (${r.why})` : ''}`);
    if (r.err) throw new Error(`no "${label}"${within ? ` in ${within}` : ''}${near ? ` near "${near}"` : ''}: ${r.err}${r.seen ? `; saw: ${r.seen.join(' | ')}` : ''}`);
    return r;
  }

  /** Clicks a control with real mouse events (see `locate` for the options). Retries until it
   *  appears, up to `timeout`. */
  async click(label, opts = {}) {
    const { timeout = 5000 } = opts;
    const at = await until(() => this.locate(label, opts), timeout, `a clickable "${label}"`).catch(async (e) => {
      // one last try for a clear error message
      await this.locate(label, opts);
      throw e;
    });
    for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) {
      await this.cdp('Input.dispatchMouseEvent', { type, x: at.x, y: at.y, button: 'left', clickCount: 1 });
    }
    await sleep(80);
  }

  /** Focuses the input matching `selector` (or labelled `selector`), clears it and types `text`. */
  async fill(selector, text) {
    const ok = await this.eval(`(() => {
      let el = document.querySelector(${JSON.stringify(selector)});
      if (!el) { const l = [...document.querySelectorAll('label')].find((l) => l.innerText.trim().startsWith(${JSON.stringify(selector)})); el = l?.control ?? l?.querySelector('input,textarea,select'); }
      if (!el) return false;
      el.focus(); el.select?.(); return true;
    })()`);
    if (!ok) throw new Error(`no input ${selector}`);
    await this.cdp('Input.dispatchKeyEvent', { type: 'keyDown', key: 'Delete', code: 'Delete', windowsVirtualKeyCode: 46 });
    await this.cdp('Input.dispatchKeyEvent', { type: 'keyUp', key: 'Delete', code: 'Delete', windowsVirtualKeyCode: 46 });
    await this.cdp('Input.insertText', { text });
  }

  /** Presses a key (Enter, Escape, Tab...). */
  async press(key) {
    const codes = { Enter: 13, Escape: 27, Tab: 9 };
    const p = { key, code: key, windowsVirtualKeyCode: codes[key] ?? 0 };
    await this.cdp('Input.dispatchKeyEvent', { type: 'keyDown', ...p, ...(key === 'Enter' ? { text: '\r' } : {}) });
    await this.cdp('Input.dispatchKeyEvent', { type: 'keyUp', ...p });
  }

  /** Saves a PNG of the webview to e2e/out/<run>/<name>.png and returns its path. */
  async shot(name) {
    const r = await this.cdp('Page.captureScreenshot', { format: 'png' });
    fs.mkdirSync(this.out, { recursive: true });
    const file = path.isAbsolute(name) ? name : path.join(this.out, name.endsWith('.png') ? name : `${name}.png`);
    fs.writeFileSync(file, Buffer.from(r.data, 'base64'));
    return file;
  }

  /** Page errors collected since the page loaded (or since the last `clearErrors`). */
  errors() {
    return this.eval('window.__e2e?.errors ?? []');
  }

  clearErrors() {
    return this.eval('(window.__e2e && (window.__e2e.errors = []), true)');
  }

  /** Programs Pilotlight would have opened (recorded by sandbox mode), oldest first. */
  launches() {
    const f = path.join(this.home, 'sandbox-launches.jsonl');
    if (!fs.existsSync(f)) return [];
    return fs.readFileSync(f, 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l));
  }

  /** pilotlight.json of the scratch home. */
  config() {
    return JSON.parse(fs.readFileSync(path.join(this.home, 'pilotlight.json'), 'utf8'));
  }

  /** A request to http://127.0.0.1:<port><path> with a Host header (a site, without the hosts
   *  file). Options: method, headers, body, cookies (a jar object updated from Set-Cookie). */
  http(host, urlPath = '/', { port = 8089, method = 'GET', headers = {}, body = null, cookies = null } = {}) {
    return new Promise((resolve, reject) => {
      const h = { Host: host, ...headers };
      if (cookies && Object.keys(cookies).length) h.Cookie = Object.entries(cookies).map(([k, v]) => `${k}=${v}`).join('; ');
      const req = httpRequest({ host: '127.0.0.1', port, path: urlPath, method, headers: h, timeout: 15000 }, (res) => {
        let data = '';
        res.setEncoding('utf8');
        res.on('data', (c) => (data += c));
        res.on('end', () => {
          if (cookies) for (const c of [res.headers['set-cookie'] ?? []].flat()) {
            const [kv] = c.split(';');
            const i = kv.indexOf('=');
            cookies[kv.slice(0, i).trim()] = kv.slice(i + 1);
          }
          resolve({ status: res.statusCode, headers: res.headers, body: data });
        });
      });
      req.on('timeout', () => req.destroy(new Error(`${host}${urlPath}: timed out`)));
      req.on('error', reject);
      if (body) req.write(body);
      req.end();
    });
  }

  /** Waits until `host` answers on the scratch web server (any HTTP status). */
  async waitHttp(host, urlPath = '/', opts = {}) {
    return until(() => this.http(host, urlPath, opts).catch(() => null), opts.timeout ?? 30000, `${host}${urlPath} to answer`);
  }

  /** A service's status as Pilotlight reports it. */
  async service(name) {
    const all = await this.invoke('get_statuses');
    return all.find((s) => s.name === name);
  }

  /** Waits until a service is `state` (running, stopped...). A service get_statuses leaves
   *  out (nothing supervised) counts as stopped. */
  async waitService(name, state = 'running', timeout = 60000) {
    return until(async () => ((await this.service(name))?.state ?? 'stopped') === state, timeout, `${name} to be ${state}`);
  }

  /** Closes the CDP connection, leaving Pilotlight running. */
  detach() {
    this.ws?.close();
  }

  // ---- shutdown --------------------------------------------------------------------------

  /** Stops the stack through Pilotlight, kills Pilotlight and any process left running from the scratch
   *  stack, stops Vite if boot started it, and removes the home unless kept. */
  async close({ keep = this.keep, stopVite = true } = {}) {
    let root = null;
    try {
      root = JSON.parse(fs.readFileSync(path.join(this.home, 'pilotlight.json'), 'utf8')).root || null;
    } catch {}
    if (this.ws?.readyState === WebSocket.OPEN) {
      let timer;
      await Promise.race([this.invoke('stop_all').catch(() => {}), new Promise((r) => (timer = setTimeout(r, 30000)))]);
      clearTimeout(timer);
      this.ws.close();
    }
    killTree(this.pid);
    if (root) killUnder(root);
    if (stopVite && this.vitePid) killTree(this.vitePid);
    if (!keep) {
      await sleep(500);
      try {
        fs.rmSync(path.dirname(this.home), { recursive: true, force: true, maxRetries: 5, retryDelay: 300 });
      } catch {}
    }
  }
}

export function killTree(pid) {
  if (!pid) return;
  try {
    execFileSync('taskkill', ['/PID', String(pid), '/T', '/F'], { stdio: 'ignore' });
  } catch {}
}

/** Kills processes whose exe is under `dir` (a scratch stack: never called with Laragon's). */
export function killUnder(dir) {
  try {
    assertScratch(dir, 'stack root');
  } catch {
    return; // never touch processes of a real stack
  }
  const ps = `Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith('${dir.replace(/'/g, "''")}', 'OrdinalIgnoreCase') } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue; $_.ProcessId }`;
  try {
    execFileSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', ps], { stdio: 'ignore' });
  } catch {}
}
