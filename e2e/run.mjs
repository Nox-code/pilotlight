// Runs the e2e tests: builds the debug exe once, then each test file in turn (each boots its own
// sandboxed Pilotlight). `pnpm e2e` runs all; `pnpm e2e databases views` runs the files whose names
// contain those words.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { REPO, WORK, build, ensureVite, killTree } from './lib/pilotlight.mjs';

const dir = path.join(REPO, 'e2e', 'tests');
const words = process.argv.slice(2);
const files = fs
  .readdirSync(dir)
  .filter((f) => f.endsWith('.test.mjs') && (!words.length || words.some((w) => f.includes(w))))
  .sort()
  .map((f) => path.join(dir, f));
if (!files.length) {
  console.error(`no test files match ${words.join(' ')}`);
  process.exit(1);
}
build();
fs.mkdirSync(WORK, { recursive: true });
const vitePid = await ensureVite(); // one Vite for every file: a cold start recompiles the app
const r = spawnSync(process.execPath, ['--test', '--test-concurrency=1', '--test-reporter=spec', ...files], {
  stdio: 'inherit',
  env: { ...process.env, PILOTLIGHT_E2E_BUILT: '1' },
});
killTree(vitePid);
process.exit(r.status ?? 1);
