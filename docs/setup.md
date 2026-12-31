# Setup

Setup checks everything the stack needs, and installs what's missing into the stack folder. Downloads come from each project's official source, and their checksums are verified when the source publishes them. A version whose source publishes no checksum is marked **Unverified** in the version list: it still comes from the official site over HTTPS, but Pilotlight can't check the file itself.

![The Setup page](images/setup.webp)

## Stack

| Tool | Notes |
|---|---|
| PHP | Several versions side by side. Each gets a `php.ini` with the usual extensions on |
| Apache, Nginx | Pick either on the [Sites page](sites.md#apache-or-nginx) |
| MariaDB / MySQL | MariaDB installs directly. Oracle blocks automated MySQL downloads, so download the MySQL zip yourself and use **Use a zip I downloaded** |
| PostgreSQL | Server and command-line tools; the data folder is created for you |
| Mailpit | Catches outgoing mail (see [Mail](mail.md)) |
| Redis, Memcached | Cache, queue and session stores |
| Composer | `composer.phar` with a `composer.bat` next to it |
| Node.js | See below |
| cloudflared | For [sharing a site](sharing.md) |

**Install missing** installs every missing tool. **Add version** installs another version of a tool that's already there. Each row says where that tool currently comes from, such as `PATH` when another copy on your machine would win in a terminal.

When a newer release comes out on a version line you have (PHP 8.4.x, say), the row shows **X available**. Updating installs the new version alongside the old one, so switching back is one click. Composer, Mailpit, cloudflared and Adminer update in place instead, after a verified download and with a backup.

### Deleting old versions

When a tool has more than one version, **Manage versions** lists them. The one in use is marked **In use**; the others have **Delete**, which moves the version's folder (with its config files) to the Recycle Bin, so you can restore it from there. Pilotlight refuses while that version is running, is the one in use, is pinned by a site or loaded by Apache through [mod_php](php.md#laragons-apache-and-mod_php) (PHP), or is saved in a [profile](dashboard.md#profiles). Switch or change those first.

### Node.js

**Which Node Pilotlight uses** picks between **Auto** (your PATH or nvm when there is one, otherwise Pilotlight's own), **PATH / nvm**, and **Pilotlight's own** (installed into the stack). This decides which Node runs in Pilotlight's terminals, site processes and actions. The Sites page warns when a site [asks for a different version](sites.md#node-version-per-site).

## Database tools

Optional clients that open from the [Databases page](databases.md), already logged in: **HeidiSQL** (portable, MySQL/MariaDB), **Adminer** (in the browser, MySQL and PostgreSQL, this PC only) and **DBeaver** (installed through winget).

## Windows

System-wide tools installed through `winget`, so Windows may ask for permission: the Visual C++ runtime (PHP, Apache and MySQL need it), Git, and nvm for Windows.

## The CA bundle

PHP needs a list of trusted certificate authorities for HTTPS calls (Composer, Guzzle, `file_get_contents('https://…')`). Installing PHP fetches curl.se's bundle into the stack, and Pilotlight checks it against curl.se once a month. The [Certificates page](certificates.md) shows it, checks it on demand, and adds your own certificates, which updates keep.
