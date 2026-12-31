# Sites

Every folder in the sites folder (`<stack>\www` unless you change it in [Settings](settings.md#sites-and-terminal)) is a site named after the folder: `www\shop` is `http://shop.test`. The document root is the folder's `public` or `web` subfolder when it has an `index.php` there, otherwise the folder itself. Laravel apps are recognised and get extra tools.

A project kept somewhere else can be linked in: a junction (`mklink /J www\shop D:\code\shop`) or a symbolic link is served like a folder. If the folder it points to is moved or deleted, the link is listed under **Not served** with what went wrong; point it at the new place or delete it, then Rescan.

![The Sites page](images/sites.webp)

## Apply

When sites are added, removed or changed, the page shows **N changes to apply**. **Apply**:

1. writes a vhost (Apache) or server block (Nginx) for each site into `<stack>\etc\pilotlight`;
2. adds the site names to the Windows hosts file, in a block Pilotlight manages and never edits outside of. Windows asks for administrator permission;
3. restarts the web server if it's running.

Badges on a site show what's missing. **no vhost** and **not in hosts** both go away after Apply.

## Apache or Nginx

The **Web server** switch picks which one serves your sites. With Apache, PHP runs inside Apache through mod_fcgid. With Nginx, Pilotlight runs a pool of PHP processes behind it (see [PHP for Nginx](php.md#php-for-nginx)). Either way, each site can pin its own PHP version.

## HTTPS

**HTTPS → Turn on** creates a local certificate authority that covers only `.test` and `localhost`, and asks Windows to trust it for your user. After Apply, every site answers on `https://` as well as `http://`. Firefox uses its own certificate store: either set `security.enterprise_roots.enabled` to `true` in `about:config`, or import the certificate from Pilotlight's `certs` folder.

**Remove certificate** takes the authority out of Windows' trust store. Turning HTTPS on again makes a new one.

## A new site

[New site](pilotlight:new-site) creates a folder from a template:

| Template | What runs |
|---|---|
| Blank PHP | A folder with `public/index.php` |
| Laravel | `composer create-project laravel/laravel` |
| Laravel + React / Vue / Livewire | The official starter kits, with Inertia or Livewire, auth and Tailwind |
| WordPress | The latest from wordpress.org, with a MySQL database |
| Symfony | `composer create-project symfony/skeleton` |
| Composer package | `create-project` for any package, such as `cakephp/app` |

For Laravel you choose the database: SQLite (a file in the project), MySQL or PostgreSQL. Pilotlight creates the database and fills in `.env`, including `APP_URL` and Mailpit for mail. Tick **Install npm packages and build the assets** to run `npm install` and a build too. Before creating anything, the dialog checks that this PC has what the template needs (Composer, Git, Node).

![The New site dialog](images/new-site.webp)

## The Tools panel

**Tools** on a site's row opens everything for that site:

![A Laravel site's Tools panel](images/site-tools.webp)

- **Share on the internet:** a public URL through a tunnel. See [Sharing a site](sharing.md).
- **Actions:** Laravel (migrate, clear caches, list routes, set up after cloning…), Composer and npm, and your own. See [Actions](actions.md).
- **Redis:** checks the site can reach Pilotlight's Redis (phpredis or predis), and can point the cache, sessions and queue at it.
- **php artisan:** run any Artisan command with the site's PHP.
- **Processes:** start Vite, a queue worker, the scheduler or Reverb, or any command of your own. They use the site's PHP, stop when Pilotlight quits, and their output goes to [Logs](monitor-and-logs.md#logs). They can also [restart when files change](#restart-a-process-when-files-change).
- **Schedules:** add the Laravel scheduler, or any command, on a timer. See [Schedules](schedules.md).

Each row also has **Terminal** (opened in the site folder, with the stack on PATH), **Folder** and **Open**.

### Restart a process when files change

Each process has a **Restart when these change** field. Type patterns relative to the site folder, such as `app/**/*.php, .env`, and Pilotlight restarts that process a moment after a matching file is saved, so a queue worker runs the new code. If the restart fails, Pilotlight shows a message with the reason.

`**` matches any folders, and `*` any part of a name. Patterns that cover too many files are refused, so start them with a folder where you can. `node_modules`, `.git` and the site's own `vendor` and `storage` folders are never watched.

## PHP per site

A site can use a different PHP version from the rest of the stack. Once more than one PHP version is installed, each site's row has a PHP menu: **(stack)** follows the stack's version, and any other choice pins the site. With Apache, the site's vhost runs that PHP through mod_fcgid. Apache has to load mod_fcgid before it reads the site files, so Pilotlight keeps that include above the site files in `httpd.conf`. Pinning doesn't work while Apache runs PHP through [mod_php](php.md#laragons-apache-and-mod_php). With Nginx, it gets its own pool of PHP processes. Artisan, Composer, actions and processes for that site use the same version.

## Node version per site

A site can say which Node version it needs in `.nvmrc`, `.node-version` or `engines.node` in `package.json`. Pilotlight uses the first of these it finds, in that order. If the Node it would run doesn't match, the site's row shows a badge such as **Wants Node 22, gets 20.19.1**.

The badge is only a warning: every site uses the same Node version, which you choose in [Setup](setup.md#nodejs). Requests Pilotlight can't compare, such as `lts/*` or `20.x`, show no badge.
