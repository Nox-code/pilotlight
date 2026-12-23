# Doctor

Doctor checks your whole setup in one go and puts a fix next to each thing it finds. Use it when something doesn't work and you don't know where to start.

![Doctor listing what it found, with a fix next to each problem](images/doctor.webp)

[Open Doctor](pilotlight:go/doctor)

It runs when you open the page, and again when you press **Check again** or a fix finishes. Checking changes nothing: a fix only runs when you press its button, and it does the same as the button for it elsewhere in Pilotlight, with the same backups and questions.

A **problem** stops something from working. A **warning** may be fine, if you meant it that way.

## What it checks

| Group | Checks |
|---|---|
| Stack | Every tool the stack needs is installed; no service has crashed; Laragon isn't running on the same folder |
| PHP | A new terminal runs the PHP you selected; `php.ini` exists, has the extensions Laravel and Composer need, and names a CA bundle for HTTPS calls. It covers the stack's PHP and every version a site is pinned to |
| Network | No other program holds a port your services use; site names and web server files are up to date; Windows trusts your sites' certificates when HTTPS is on |
| Sites | For Laravel sites: `.env`, the app key, `APP_URL`, Composer packages, and folders Laravel can write to. For any site with database or mail settings in `.env`: its database exists, and its mail goes to Mailpit |

## Fixes

- **Apply**, **Trust it** and **Stop service** may ask for permission in a Windows prompt.
- **Set up** and **Composer install** run the [action](actions.md) of that name and show its output.
- **Generate a key** only appears while `APP_KEY` is empty. Replacing a key would make anything encrypted with the old one unreadable.
- **Open …** takes you to the page to sort it out on, where there's a choice to make.

Doctor only checks databases while their server is running. If it's stopped, press **Start**.

> [!NOTE]
> **Another PHP comes first on PATH** has no button when that PHP is in the system PATH. Windows searches it before your own PATH, so Pilotlight can't get in front of it. Remove the folder under **Environment Variables** in Windows' settings.
