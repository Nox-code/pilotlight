# Config files

The Config page edits each service's main config file in place: `httpd.conf`, `nginx.conf`, `my.ini`, `postgresql.conf`, `redis.windows.conf` and each PHP version's `php.ini`.

![The Config page](images/config.webp)

## Saving is safe

**Save** (or <kbd>Ctrl</kbd> <kbd>S</kbd>) goes through the same steps for every file:

1. backs up the current file;
2. writes your version, keeping the file's line endings;
3. runs the server's own syntax check where it has one (`httpd -t`, `nginx -t`);
4. restarts the service if Pilotlight runs it.

If the check or the restart fails, the old file goes back and the service starts again, so a typo can't leave you without a web server. The message says what the check reported. **Discard changes** throws away unsaved edits.

## Apache modules

For Apache, the **Modules** view lists every `LoadModule` line with a switch. Turning one on or off edits `httpd.conf` the same safe way and restarts Apache.

> [!NOTE]
> Pilotlight generates some files itself (site vhosts, and Apache's PHP wiring in `<stack>\etc\pilotlight`) and rewrites them when needed, so change those through the app rather than by hand. The files on the Config page are yours: Pilotlight only touches them for something you asked for, such as an extension switch, and backs them up first.
