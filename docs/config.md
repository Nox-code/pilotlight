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

## History

Pilotlight keeps a copy of every config file before it changes it. **History** on the Config page opens the versions kept of that file, each with what the change was. The list beside it has every other file Pilotlight has changed, such as a site's `.env`. You can also open it from the command palette (<kbd>Ctrl</kbd> <kbd>K</kbd>).

Pick a version to see what restoring it would change in the file as it is now. **Restore this version** puts it back and keeps a copy of what it replaced, so you can undo a restore the same way. Files on the Config page get the same check, restart and rollback as a save. For anything else, restart the service that reads the file. Restoring the Windows hosts file asks for admin rights.

Backups made before 0.48.0 don't record where they came from, so the page can't restore them. They are still in the backups folder.

> [!NOTE]
> Pilotlight generates some files itself (site vhosts, and Apache's PHP wiring in `<stack>\etc\pilotlight`) and rewrites them when needed, so change those through the app rather than by hand. The files on the Config page are yours: Pilotlight only touches them for something you asked for, such as an extension switch, and backs them up first.
