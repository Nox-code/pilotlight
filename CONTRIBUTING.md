# Contributing to Pilotlight

Thanks for helping. Bug reports, fixes, docs and new features are all welcome.

## Before you start

- **Bugs:** open an issue with the bug report form. The Pilotlight version, your Windows version and the relevant
  part of `pilotlight.log` (in the Pilotlight home folder) make most bugs quick to find.
- **Features:** open an issue or a discussion first for anything bigger than a small fix, so we can agree on the
  approach before you spend time on it.
- **Security problems:** don't open a public issue. See [SECURITY.md](SECURITY.md).

## Setting up

Pilotlight is a [Tauri 2](https://tauri.app) app for Windows: Rust in `src-tauri/`, Svelte 5 and TypeScript in `src/`.
You need Windows 10 or 11, Rust (stable, MSVC toolchain), the Visual Studio C++ build tools, Node 20+ and pnpm.

```sh
pnpm install
pnpm tauri dev      # run with hot reload
```

If your checkout is in OneDrive or Dropbox, move Cargo's build folder out of it (see the
[README](README.md#building-from-source)).

## Checks

CI runs these on every pull request. Run them before you push:

```sh
pnpm check                                                        # Svelte and TypeScript
pnpm test                                                         # frontend unit tests (Vitest)
cargo fmt --manifest-path src-tauri/Cargo.toml                    # Rust style (CI runs it with --check)
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
```

For changes to the UI or to how services start, also run the end-to-end suite, `pnpm e2e`. It runs the real app
against a scratch stack. Build that stack once with `pnpm e2e:setup` (see [`e2e/README.md`](e2e/README.md)).

**Types the frontend and backend share** are written once, in Rust (`src-tauri/src/types.rs` and the types they
use). `cargo test` generates their TypeScript into `src/lib/bindings/`, which `src/lib/types.ts` re-exports. After
changing one, run `cargo test` and commit the regenerated files with it: CI fails when they don't match. A field
that is a `String` in Rust but has a fixed set of values gets `#[ts(type = "...")]` with the union.

**Starting programs** goes through `src-tauri/src/util/cmd.rs`, never `Command::new` (clippy refuses it):
`background()` or `shell()` for programs that run hidden, `launch()` or `explorer()` for ones the user sees, which
sandbox mode records instead of starting.

Frontend unit tests sit next to the code they test (`src/lib/format.test.ts` beside `format.ts`). They are for
pure logic; anything that needs the app goes in the e2e suite.

The Rust code was reformatted in one go by #12. To have `git blame` skip that commit locally, run
`git config blame.ignoreRevsFile .git-blame-ignore-revs` once. GitHub's blame view already skips it.

## Keep tests away from your real machine

Pilotlight manages real services, the hosts file, certificates and the user Path. Tests must never touch the
stack or settings of the machine they run on:

- **The e2e harness runs Pilotlight in sandbox mode** (`PILOTLIGHT_SANDBOX`). In that mode Pilotlight refuses to
  change the hosts file, Path, certificate store or Windows services, and it uses a throwaway home folder. Use the
  harness (`pnpm e2e`, `pnpm pilotlight`) rather than driving a normal build by hand.
- **Live Rust tests are `#[ignore]`d.** They start real services. Running one while you have your own Apache or
  MySQL running on the same ports will take over that copy and stop it when the test ends. Each one says in its doc
  comment which scratch folder it needs.
- **Never call functions that write system state from a test.** That includes applying sites (which writes the
  hosts file), trusting certificates and changing the Path. Test the pure parts (building the file contents, parsing
  output) instead.
- **Fixtures must not point at a real install.** No test should reference `C:\laragon` or any other real stack.
  A scratch `php.ini` that names a real `sendmail.exe` will run it.

## Pull requests

- Keep each pull request to one change, and explain what it does and why.
- Add or update tests for what you change.
- If you change how something works for users, update the guide in [`docs/`](docs/README.md). The same pages are
  shown in the app under **Help**. If a screenshot is out of date, regenerate it with `pnpm docs:shots`.
- Don't bump version numbers. Maintainers do that when they cut a release.

## Releases (maintainers)

Versions follow [SemVer](https://semver.org): a minor bump for features and a patch bump for fixes. A version
lives in four files: `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and
`src-tauri/Cargo.lock`. Bump all four, commit, then push an annotated tag `vX.Y.Z`. The Release workflow builds
the installer and attaches it to a draft GitHub release. Check the draft, then publish it.

## License

By contributing, you agree that your contributions are licensed under the [GNU General Public License v3.0](LICENSE), the project's license.
