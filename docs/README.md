# Pilotlight documentation

Pilotlight runs a local PHP stack on Windows: PHP, Apache or Nginx, MariaDB, MySQL or PostgreSQL, Mailpit, Redis and Memcached. Every folder in your sites folder becomes a `.test` site, with HTTPS when you want it. It keeps everything in one folder and changes nothing it can't undo.

![The Dashboard with MySQL, Apache, Redis and Mailpit running](images/stack-running.webp)

## Quick start

1. [Open Setup](pilotlight:go/setup), choose a stack folder, and install PHP, a web server and a database.
2. [Start everything](pilotlight:start/stack) from the Dashboard.
3. [Create a site](pilotlight:new-site), or put an existing project in the sites folder.
4. On the [Sites page](pilotlight:go/sites), press **Apply** and open `http://<folder>.test`.

The [Getting started](getting-started.md) guide walks through it with pictures.

## Guides

| Guide | What it covers |
|---|---|
| [Getting started](getting-started.md) | Installing, the first run, your first site |
| [Dashboard and profiles](dashboard.md) | Starting and stopping services, ports, saved stacks |
| [Sites](sites.md) | `.test` domains, Apache or Nginx, HTTPS, new sites, the Tools panel |
| [Databases](databases.md) | MySQL, MariaDB and PostgreSQL, database tools, backups |
| [PHP](php.md) | Versions, extensions, php.ini, PHP per site |
| [Mail](mail.md) | Catching outgoing mail with Mailpit |
| [Sharing a site](sharing.md) | A public URL through Cloudflare or ngrok |
| [Actions](actions.md) | Named commands with checks, and your own scripts |
| [Schedules](schedules.md) | Commands and actions on a timer |
| [Monitor and logs](monitor-and-logs.md) | CPU, memory, ports, and every log in one place |
| [Doctor](doctor.md) | Checking the whole setup, with a fix for each finding |
| [Agent access](agents.md) | Letting an AI agent such as Claude Code read your setup |
| [Config files](config.md) | Editing server config safely |
| [Setup](setup.md) | Installing, updating and deleting tools |
| [Certificates](certificates.md) | PHP's CA bundle and your own certificates |
| [Settings](settings.md) | Folders, startup, closing, themes |
| [Themes](themes.md) | The built-in themes, and making your own |
| [Troubleshooting](troubleshooting.md) | Ports, certificates, sites that don't load |
| [Reference](reference.md) | Shortcuts, folders, variables, file formats |

> [!TIP]
> Press <kbd>Ctrl</kbd> <kbd>K</kbd> anywhere in Pilotlight to search pages, actions and these guides. The **?** in the top bar opens the guide for the page you're on.
