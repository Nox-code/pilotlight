# End-to-end tests

These run the real Pilotlight: the debug build with the live Vite frontend, on a scratch `PILOTLIGHT_HOME`, driven
over the Chrome DevTools Protocol. They start real services and click real buttons.

## First time: build the scratch stack

The tests copy their homes from a template: a stack of real PHP, Apache, Nginx and MariaDB on spare
ports (Apache/Nginx 8089, MariaDB 3307), so they never touch a stack you already run. Build it once:

```
pnpm e2e:setup              PHP, Apache, Nginx, MariaDB, Composer, HeidiSQL, Adminer (about 400 MB)
pnpm e2e:setup --extras     also PostgreSQL, Redis, Memcached and cloudflared
```

It drives the sandboxed Pilotlight through Setup's own installers into `C:\dev\pilotlight-live-tpl`
(`PILOTLIGHT_E2E_TEMPLATE` for another folder; not under OneDrive, AppData or a path containing
`laragon`), sets the ports, and checks that Apache serves PHP and MariaDB starts. It needs the Visual
C++ runtime (`winget install Microsoft.VCRedist.2015+.x64`). To rebuild, delete the folder and run it
again. The ignored live Rust tests (`cargo test <name> -- --ignored`) name the folder they need in
their doc comment: some want an empty scratch folder, others this template
(`PILOTLIGHT_LIVE_SERVE=C:\dev\pilotlight-live-tpl`).

## Running

```
pnpm e2e                    build, then run every e2e/tests/*.test.mjs (about a minute and a half)
pnpm e2e databases views    only the files whose names contain those words
```

To drive Pilotlight by hand, step by step (for example from an agent), use `pnpm pilotlight`:

```
pnpm pilotlight up                 build, start Vite if needed, launch on a scratch home
pnpm pilotlight go Databases       open a view
pnpm pilotlight click "Start MySQL"
pnpm pilotlight click HeidiSQL --near uidemo     the button in the row that says uidemo
pnpm pilotlight fill "New database name" demo
pnpm pilotlight wait "demo"        wait for text to appear
pnpm pilotlight text               what the page shows
pnpm pilotlight shot name          screenshot to e2e/out/session/name.png
pnpm pilotlight invoke list_databases '{"engine":"mysql"}'
pnpm pilotlight errors             page errors since the page loaded
pnpm pilotlight launches           programs Pilotlight would have opened
pnpm pilotlight http adminer.test /    a request to the scratch web server with that Host header
pnpm pilotlight down               stop the stack, close Pilotlight, delete the scratch home
```

## Safety

- **Sandbox mode.** Pilotlight runs with `PILOTLIGHT_SANDBOX` set (`src-tauri/src/util/sandbox.rs`). It refuses to
  change the hosts file, the Run key, the certificate store, winget installs and Windows services.
  The user Path is kept in `<home>\sandbox-user-path.txt` instead of the registry, so a PHP switch runs end to end. Programs it would open (browser, Explorer, HeidiSQL, DBeaver, terminals) are written to
  `<home>\sandbox-launches.jsonl` instead of started. A sandboxed Pilotlight also runs alongside your own
  copy, which normally allows only one instance. Its window is titled "Pilotlight (sandbox)".
- **Scratch only.** Each home is a copy of `C:\dev\pilotlight-live-tpl\home` (set `PILOTLIGHT_E2E_TEMPLATE` to use
  another), made under `C:\dev\pilotlight-e2e` (`PILOTLIGHT_E2E_WORK`). That home's stack is
  `C:\dev\pilotlight-live-tpl\stack`: Apache/Nginx on 8089, MariaDB on 3307. The harness refuses any home or
  stack whose path contains `laragon`, `OneDrive` or `AppData`, and checks the stack Pilotlight actually
  loaded before running anything. An empty home (`{ empty: true }`, `pnpm pilotlight up --empty`) points at
  an empty scratch folder, because without one Pilotlight would use `C:\laragon`.
- **Cleanup.** On close the harness:
  - stops the stack through Pilotlight;
  - kills Pilotlight, and any leftover process whose program is inside the scratch stack;
  - deletes the home.
- **When a test fails:** the home is kept, together with its `pilotlight.log` and `stderr.log`, and a screenshot of the moment
  it failed is saved to `e2e/out/<file>/`. The next run of that file removes it.

## Writing a test

```js
import assert from 'node:assert/strict';
import { noPageErrors, usePilotlight } from '../lib/test.mjs';

const { step } = usePilotlight('my-area');          // one Pilotlight for this file; { empty: true } for a first run

step('does the thing', async (k) => {
  await k.go('Sites');
  await k.click('Apply');
  await k.waitFor('Done');
  assert.ok((await k.invoke('list_sites')).sites.length);
  await noPageErrors(k, 'Sites');
});
```

The `Pilotlight` methods are in `lib/pilotlight.mjs`:

- `go`, `click` (options `near`, `within`, `nth`), `fill` and `press` act the way a person does: real
  mouse and keyboard events. `click` refuses a disabled button and gives its tooltip as the reason.
- `invoke` calls a command directly. While Pilotlight is busy with another operation, it waits and retries.
- For checking results: `text`, `waitFor`, `shot`, `errors`, `launches`, `config` and `http`.
- For services: `service` and `waitService`.

Steps in a file run in order and share the same Pilotlight.
