# PHP

The PHP page lists every installed PHP version, its extensions and its `php.ini`, and shows where the active version is set.

![The PHP page](images/php.webp)

## Switching versions

**Switch** (on the Dashboard, the PHP page, the palette or the tray) changes the stack's PHP version in one step:

1. stops the services that use PHP;
2. points Apache, or the Nginx PHP processes, at the new version;
3. puts the new version first on your user PATH, so `php`, `composer` and `artisan` use it;
4. starts what was running again.

If any step fails, everything goes back to how it was.

> [!IMPORTANT]
> A terminal that's already open keeps the old PATH. Open a new one (VS Code needs a restart) to see the change in `php -v`. Pilotlight's own **Terminal** button always opens with the stack's PHP first.

Add more versions from [Setup](pilotlight:go/setup). Several can be installed side by side.

## Extensions and php.ini

Each version has its own `php.ini`. Versions installed from Setup get one made from `php.ini-development`, with the extensions Laravel needs, Mailpit for `mail()` and the CA bundle for HTTPS calls. Extensions are switched on and off with a click, and the change goes into `php.ini`. New terminals pick it up at once; if Apache is running the active version, the page offers **Restart Apache**. To edit `php.ini` by hand, use [Config files](config.md).

## Where PHP is set

This table shows which PHP each part of the system will run: Pilotlight's selection, Apache's PHP config, and your PATH. If they disagree (say, another tool put its own PHP earlier on PATH), the page shows **PHP sources disagree** with the details. Switching to a version again brings them back in step.

## PHP per site

Any site can pin its own version from the [Sites page](sites.md#php-per-site). Pinned sites keep their version when you switch the stack's.

## PHP for Nginx

Apache runs PHP itself. Nginx hands PHP requests to `php-cgi`, which handles one request at a time and, on Windows, can't fork extra workers. So with Nginx, Pilotlight runs a small pool of `php-cgi` processes for each PHP version a site uses, and spreads requests across them.

- **Processes per PHP version:** how many requests can run at once (4 by default).
- **Requests before a process is replaced:** 0 means never. Set something like 1000 if memory grows over a long session.

The pool uses ports from 9001 upwards and always skips 9003, so Xdebug can listen there.
