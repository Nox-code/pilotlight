// node:test glue: one sandboxed Kiln per test file, a screenshot on every failed step, and the
// scratch home kept when anything failed (its kiln.log and the screenshots say what happened).
import { after, before, test } from 'node:test';
import { Kiln } from './kiln.mjs';

/** Boots Kiln for this file. Returns `step`, which declares a test that gets the Kiln. */
export function useKiln(name, opts = {}) {
  let k;
  let failed = false;
  before(async () => {
    k = await Kiln.boot({ name, ...opts });
  }, { timeout: 300000 });
  after(async () => {
    if (!k) return;
    if (failed) console.log(`kept ${k.home} and screenshots in ${k.out}`);
    await k.close({ keep: failed });
  }, { timeout: 120000 });
  const step = (title, fn, { timeout = 120000 } = {}) =>
    test(title, { timeout }, async (t) => {
      if (!k) throw new Error('Kiln did not boot');
      try {
        await fn(k, t);
      } catch (e) {
        failed = true;
        const file = await k.shot(`FAILED ${title.replace(/[^\w.-]+/g, '_')}`).catch(() => null);
        if (file) e.message += `\n  screenshot: ${file}`;
        throw e;
      }
    });
  return { kiln: () => k, step };
}

/** Fails when the page logged errors since the last check; clears them. */
export async function noPageErrors(k, where) {
  const errs = await k.errors();
  await k.clearErrors();
  if (errs.length) throw new Error(`page errors on ${where}:\n${errs.map((e) => `  [${e.kind}] ${e.msg}`).join('\n')}`);
}
