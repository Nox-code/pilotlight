# End-to-end tests

These run the real Kiln: the debug build with the live Vite frontend, on a scratch `KILN_HOME`, driven
over the Chrome DevTools Protocol. They start real services and click real buttons.

```
pnpm e2e                    build, then run every e2e/tests/*.test.mjs (about 20 s)
pnpm e2e databases views    only the files whose names contain those words
```

To drive Kiln by hand, step by step (for example from an agent), use `pnpm kiln`:

```
pnpm kiln up                 build, start Vite if needed, launch on a scratch home
pnpm kiln go Databases       open a view
pnpm kiln click "Start MySQL"
pnpm kiln click HeidiSQL --near uidemo     the button in the row that says uidemo
pnpm kiln fill "New database name" demo
pnpm kiln wait "demo"        wait for text to appear
pnpm kiln text               what the page shows
pnpm kiln shot name          screenshot to e2e/out/session/name.png
pnpm kiln invoke list_databases '{"engine":"mysql"}'
pnpm kiln errors             page errors since the page loaded
pnpm kiln launches           programs Kiln would have opened
pnpm kiln http adminer.test /    a request to the scratch web server with that Host header
pnpm kiln down               stop the stack, close Kiln, delete the scratch home
```

## Safety

- **Sandbox mode.** Kiln runs with `KILN_SANDBOX` set (`src-tauri/src/util/sandbox.rs`). It refuses to
  change the hosts file, the user Path, the Run key, the certificate store, winget installs and Windows
  services. Programs it would open (browser, Explorer, HeidiSQL, DBeaver, terminals) are written to
  `<home>\sandbox-launches.jsonl` instead of started. A sandboxed Kiln also runs alongside your own
  copy, which normally allows only one instance. Its window is titled "Kiln (sandbox)".
- **Scratch only.** Each home is a copy of `C:\dev\kiln-live-tpl\home` (set `KILN_E2E_TEMPLATE` to use
  another), made under `C:\dev\kiln-e2e` (`KILN_E2E_WORK`). That home's stack is
  `C:\dev\kiln-live-tpl\stack`: Apache/Nginx on 8089, MariaDB on 3307. The harness refuses any home or
  stack whose path contains `laragon`, `OneDrive` or `AppData`, and checks the stack Kiln actually
  loaded before running anything. An empty home (`{ empty: true }`, `pnpm kiln up --empty`) points at
  an empty scratch folder, because without one Kiln would use `C:\laragon`.
- **Cleanup.** On close the harness:
  - stops the stack through Kiln;
  - kills Kiln, and any leftover process whose program is inside the scratch stack;
  - deletes the home.
- **When a test fails:** the home is kept, together with its `kiln.log`, and a screenshot of the moment
  it failed is saved to `e2e/out/<file>/`.

## Writing a test

```js
import assert from 'node:assert/strict';
import { noPageErrors, useKiln } from '../lib/test.mjs';

const { step } = useKiln('my-area');          // one Kiln for this file; { empty: true } for a first run

step('does the thing', async (k) => {
  await k.go('Sites');
  await k.click('Apply');
  await k.waitFor('Done');
  assert.ok((await k.invoke('list_sites')).sites.length);
  await noPageErrors(k, 'Sites');
});
```

The `Kiln` methods are in `lib/kiln.mjs`:

- `go`, `click` (options `near`, `within`, `nth`), `fill` and `press` act the way a person does: real
  mouse and keyboard events. `click` refuses a disabled button and gives its tooltip as the reason.
- `invoke` calls a command directly. While Kiln is busy with another operation, it waits and retries.
- For checking results: `text`, `waitFor`, `shot`, `errors`, `launches`, `config` and `http`.
- For services: `service` and `waitService`.

Steps in a file run in order and share the same Kiln.
