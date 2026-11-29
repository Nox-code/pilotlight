// Drive a sandboxed Pilotlight by hand (or from an agent), one command at a time:
//
//   pnpm pilotlight up [--empty] [--no-build] [--keep]   build, start Vite if needed, launch on a scratch home
//   pnpm pilotlight go Databases                        click a navigation item
//   pnpm pilotlight click "Create database" [--near "uidemo"] [--within "dialog"]
//   pnpm pilotlight fill "input[name=name]" demo        type into an input (selector or label text)
//   pnpm pilotlight press Enter
//   pnpm pilotlight wait "Running"                      wait for text to appear
//   pnpm pilotlight text [selector]                     print the visible text
//   pnpm pilotlight shot name                           screenshot to e2e/out/session/name.png
//   pnpm pilotlight invoke list_databases '{"engine":"mysql"}'
//   pnpm pilotlight eval "document.title"
//   pnpm pilotlight errors                              page errors since load
//   pnpm pilotlight launches                            programs Pilotlight would have opened
//   pnpm pilotlight http adminer.test /                 GET a site through the scratch web server
//   pnpm pilotlight down                                stop the stack, close Pilotlight, remove the home
//
// The running session is remembered in <PILOTLIGHT_E2E_WORK>\session.json.
import fs from 'node:fs';
import path from 'node:path';
import { Pilotlight, WORK } from './lib/pilotlight.mjs';

const SESSION = path.join(WORK, 'session.json');
const [cmd, ...rest] = process.argv.slice(2);
const flags = {};
const args = [];
for (let i = 0; i < rest.length; i++) {
  if (rest[i].startsWith('--')) {
    const k = rest[i].slice(2);
    const takesValue = ['near', 'within', 'nth', 'timeout'].includes(k);
    flags[k] = takesValue ? rest[++i] : true;
  } else args.push(rest[i]);
}
const print = (v) => console.log(typeof v === 'string' ? v : JSON.stringify(v, null, 1));

async function attach() {
  if (!fs.existsSync(SESSION)) throw new Error('no session: run `pnpm pilotlight up` first');
  return Pilotlight.attach(JSON.parse(fs.readFileSync(SESSION, 'utf8')));
}

try {
  if (cmd === 'up') {
    if (fs.existsSync(SESSION)) {
      try {
        const old = await attach();
        print(`already running (pid ${old.pid}, home ${old.home}); use \`pnpm pilotlight down\` first`);
        process.exit(0);
      } catch {
        fs.rmSync(SESSION);
      }
    }
    const k = await Pilotlight.boot({ name: 'session', empty: !!flags.empty, build: !flags['no-build'], keep: !!flags.keep });
    fs.writeFileSync(SESSION, JSON.stringify(k.session(), null, 2));
    print(`Pilotlight is up: pid ${k.pid}, CDP ${k.port}, home ${k.home}`);
    process.exit(0);
  }
  if (cmd === 'down') {
    if (!fs.existsSync(SESSION)) {
      print('no session');
      process.exit(0);
    }
    const s = JSON.parse(fs.readFileSync(SESSION, 'utf8'));
    let k;
    try {
      k = await Pilotlight.attach(s);
    } catch {
      k = new Pilotlight(s);
    }
    await k.close({ keep: !!flags.keep || s.keep });
    fs.rmSync(SESSION);
    print('down');
    process.exit(0);
  }

  const k = await attach();
  const opt = { near: flags.near, within: flags.within, nth: flags.nth ? Number(flags.nth) : 0 };
  switch (cmd) {
    case 'go':
      await k.go(args[0]);
      print(await k.text());
      break;
    case 'click':
      await k.click(args[0].startsWith('/') && args[0].length > 2 ? new RegExp(args[0].slice(1, -1)) : args[0], opt);
      break;
    case 'fill':
      await k.fill(args[0], args[1] ?? '');
      break;
    case 'press':
      await k.press(args[0]);
      break;
    case 'wait':
      await k.waitFor(args[0], { timeout: Number(flags.timeout ?? 15000) });
      print('ok');
      break;
    case 'text':
      print(await k.text(args[0] ?? 'body'));
      break;
    case 'shot':
      print(await k.shot(args[0] ?? `shot-${Date.now()}`));
      break;
    case 'invoke':
      print(await k.invoke(args[0], args[1] ? JSON.parse(args[1]) : {}));
      break;
    case 'eval':
      print(await k.eval(args[0]));
      break;
    case 'errors':
      print(await k.errors());
      break;
    case 'launches':
      print(k.launches());
      break;
    case 'http': {
      const r = await k.http(args[0], args[1] ?? '/', args[2] ? { port: Number(args[2]) } : {});
      print({ status: r.status, location: r.headers.location, body: r.body.slice(0, 2000) });
      break;
    }
    default:
      print('commands: up down go click fill press wait text shot invoke eval errors launches http');
  }
  k.detach();
  process.exit(0);
} catch (e) {
  console.error(e.message);
  process.exit(1);
}
