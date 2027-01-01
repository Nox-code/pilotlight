# Getting started

## Install

Download `Pilotlight_<version>_x64-setup.exe` from the Releases page and run it. It installs for your user only, so it doesn't need administrator rights. Pilotlight needs Windows 10 or 11 (64-bit) and the WebView2 runtime, which Windows already includes.

You can also install it from a terminal with `winget install NoxCode.Pilotlight`.

## The first run

Pilotlight opens on the Dashboard with a short checklist. Each step ticks itself off when it's done, so you can follow it in any order.

![The first-run checklist on the Dashboard](images/dashboard-first-run.webp)

### 1. Choose a stack folder

The stack folder holds the tools (`bin`), their data (`data`), generated config (`etc`) and your sites (`www`). On a new machine, [Setup](pilotlight:go/setup) offers to create `C:\pilotlight`. To use a folder you already have, pick it under **Settings → Stack root**.

> [!NOTE]
> **Already use Laragon?** Pilotlight works with an existing Laragon install. Point it at your Laragon folder (usually `C:\laragon`) and it uses the same PHP versions, servers and sites, keeping Laragon's version choices in step. Close Laragon before starting services from Pilotlight, so the two don't compete for the same ports.

### 2. Install PHP, a web server and a database

[Open Setup](pilotlight:go/setup). It lists every tool with what's installed. **Install missing** gets everything at once, or install tools one at a time. Pick the version you want from each tool's list; you can add more versions later.

![Setup lists every tool and what is installed](images/setup.webp)

### 3. Start the stack

On the Dashboard, [Start all](pilotlight:start/stack) starts every enabled service. Each card shows its ports, CPU and memory. A port taken by another program shows in red before you start.

### 4. Create a site

Any folder in `www` is a site: `www\shop` answers at `http://shop.test`. [New site](pilotlight:new-site) creates one from a template: blank PHP, Laravel (plain, or with the React, Vue or Livewire starter kits), WordPress, Symfony, or any Composer package. It can create the database too.

![The New site dialog](images/new-site.webp)

Then press **Apply** on the [Sites page](pilotlight:go/sites). Apply writes the web server config and adds the names to the Windows hosts file. Windows asks for administrator permission once each time the hosts file changes.

### 5. Turn on HTTPS (optional)

On the Sites page, **HTTPS → Turn on** creates a certificate authority that covers only `.test` and `localhost`, and asks Windows to trust it for your user. From then on every site also answers on `https://`.

## Next steps

- If something isn't working, [Doctor](doctor.md) checks the whole setup and offers a fix for what it finds.
- [Open the command palette](pilotlight:palette) (<kbd>Ctrl</kbd> <kbd>K</kbd>). It finds every page, action, PHP version and guide.
- Read about the [Tools panel](sites.md#the-tools-panel): Artisan, Vite and queue workers, Redis, sharing, and a site's schedules.
- Set up [automatic database backups](databases.md#backups).
