# Troubleshooting

Start with [Doctor](pilotlight:go/doctor). It checks the tools, PHP, ports, certificates and every site, and fixes most of what's below with one click. See [what it checks](doctor.md).

## Windows protected your PC

The installer isn't code-signed yet, so Windows SmartScreen warns about it on download and the first time it runs. Choose **More info**, then **Run anyway**. Your browser may also ask you to keep the download. Download Pilotlight only from its GitHub releases page.

## A service won't start

Open its log from the **Logs** link on its card ([Logs](monitor-and-logs.md#logs)). The last lines nearly always say why. If they don't help, [Copy for AI](monitor-and-logs.md#copy-for-ai) on the error gives an AI assistant what it needs to explain it. The usual causes:

- **The port is in use** (below).
- **A config error.** Apache has **Test the configuration** on its card. If you edited a file outside Pilotlight, open it on [Config](pilotlight:go/config) and save: the syntax check runs, and the file is put back if it fails.
- **The Visual C++ runtime is missing.** PHP, Apache and MySQL won't start without it. Install it from [Setup](pilotlight:go/setup) under **Windows**.

## A port is in use

The Dashboard's **Ports** badge and [Monitor](pilotlight:go/monitor) name the program holding the port.

- **A Windows service** (IIS, or a MySQL installed as a service): press **Stop service** next to the port. Windows asks for administrator permission. The service may start again when Windows does, unless you change its startup type in Windows' Services app.
- **Another web server or database** (a Docker container, say): stop it, or move one of the two to a different port. Pilotlight's ports are in its [service manifests](reference.md#service-manifests).
- **A leftover process** from a crash (a stray `httpd`, `mysqld` or `php-cgi`): [Nuke](dashboard.md#nuke) clears every one started from the stack folder.
- **Laragon is running:** close it. Pilotlight won't start services while Laragon runs on the same folder.

## A site doesn't load

- **"This site can't be reached":** the name isn't in the hosts file yet. Press **Apply** on the [Sites page](pilotlight:go/sites) and accept the Windows prompt.
- **The wrong site, or the default page:** the site has no vhost yet. Press **Apply**.
- **404 for every page except the home page:** for Apache, check the project's `public/.htaccess` is there. For Nginx, Pilotlight's server block already sends unknown paths to `index.php`.
- **A linked project isn't listed:** it shows under **Not served** on the Sites page when its link leads nowhere. Recreate the link to the project's current folder.
- **500 error:** read the site's or web server's error log on [Logs](pilotlight:go/logs). For Laravel, check `storage/logs/laravel.log` too.

## The browser warns about the certificate

- Make sure HTTPS shows **trusted** on the Sites page. If not, press **Trust it**.
- Restart the browser after trusting the certificate for the first time.
- Firefox uses its own certificate store: set `security.enterprise_roots.enabled` to `true` in `about:config`.
- After changing the domain ending, press **Apply** so the certificates are made for the new names.

## `php -v` shows the wrong version

Terminals opened before a switch keep the old PATH. Open a new terminal, and restart VS Code or your IDE. If a new terminal is still wrong, the [PHP page](pilotlight:go/php) shows **PHP sources disagree** and what's in the way, such as another PHP earlier on PATH.

## Laravel can't connect to the database

- `DB_PORT` in `.env` must match Pilotlight's MySQL or PostgreSQL port, shown on its Dashboard card. The [Databases page](pilotlight:go/databases) calls out sites that don't match.
- `DB_DATABASE` must exist. The Databases page lists **Sites without their database** with a button that creates it.
- `DB_USERNAME` and `DB_PASSWORD` must match the MySQL login in [Settings](settings.md#sites-and-terminal).

## Mail isn't arriving in Mailpit

Check Mailpit is running, then use the [Mail page](pilotlight:go/mail): it shows whether PHP's `mail()` and each Laravel site point at Mailpit, and fixes them in one click. Laravel caches config: run **Clear caches** from the site's Tools after changing `.env`.

## Something went wrong in Pilotlight itself

Pilotlight writes its own warnings and errors to `pilotlight.log` in its home folder (see [Reference](reference.md#folders)). Read it on the [Logs page](pilotlight:go/logs) under **Pilotlight**, or with **Open Pilotlight's own log** in the command palette. Include the relevant lines when you report a bug ([Copy for AI](monitor-and-logs.md#copy-for-ai) puts an entry in a form you can paste), after checking them for anything private.

## Starting over

[Nuke](dashboard.md#nuke) stops and kills everything from the stack. Pilotlight's own settings are in `pilotlight.json` in its home folder (see [Reference](reference.md#folders)). Rename that file to start the first run again, without losing the stack or your sites.
