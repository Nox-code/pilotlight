// node:test glue: one sandboxed Pilotlight per test file, a screenshot on every failed step, and the
// scratch home kept when anything failed (its pilotlight.log and the screenshots say what happened).
import fs from 'node:fs';
import path from 'node:path';
import { after, before, test } from 'node:test';
import { Pilotlight } from './pilotlight.mjs';

/** Boots Pilotlight for this file. Returns `step`, which declares a test that gets the Pilotlight. */
export function usePilotlight(name, opts = {}) {
  let k;
  let failed = false;
  before(async () => {
    k = await Pilotlight.boot({ name, ...opts });
    // failure screenshots from earlier runs would look like this run's
    for (const f of fs.existsSync(k.out) ? fs.readdirSync(k.out) : [])
      if (/^FAILED .*\.png$/.test(f)) fs.unlinkSync(path.join(k.out, f));
  }, { timeout: 300000 });
  after(async () => {
    if (!k) return;
    if (failed) console.log(`kept ${k.home} and screenshots in ${k.out}`);
    await k.close({ keep: failed });
  }, { timeout: 120000 });
  const step = (title, fn, { timeout = 120000 } = {}) =>
    test(title, { timeout }, async (t) => {
      if (!k) throw new Error('Pilotlight did not boot');
      try {
        await fn(k, t);
      } catch (e) {
        failed = true;
        const file = await k.shot(`FAILED ${title.replace(/[^\w.-]+/g, '_')}`).catch(() => null);
        if (file) e.message += `\n  screenshot: ${file}`;
        throw e;
      }
    });
  return { pilotlight: () => k, step };
}

/** Fails when the page logged errors since the last check; clears them. */
export async function noPageErrors(k, where) {
  const errs = await k.errors();
  await k.clearErrors();
  if (errs.length) throw new Error(`page errors on ${where}:\n${errs.map((e) => `  [${e.kind}] ${e.msg}`).join('\n')}`);
}
