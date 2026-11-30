# Databases

The Databases page manages MySQL or MariaDB, and PostgreSQL, whichever you have installed. The switch at the top picks the server. The server has to be running to list its databases.

![The Databases page](images/databases.webp)

## Databases

- **Create:** type a name and press **Create**.
- **Back up:** dumps the database to `<home>\backups\db` (`mysqldump`, or `pg_dump` for PostgreSQL).
- **Drop:** asks you to type the name, and makes a backup first.
- **HeidiSQL**, **Adminer**, **DBeaver:** open the tool logged in, on that database. Install them from [Setup](pilotlight:go/setup); Adminer runs in the browser at `http://adminer.test`, for this PC only.

Pilotlight reads each site's `.env`. A site whose `DB_DATABASE` doesn't exist is listed under **Sites without their database**, with a button that creates it. A site pointing at a different port, such as `DB_PORT=3306` while Pilotlight's MySQL uses 3307, is called out so you can fix the `.env`.

## Logging in

Pilotlight uses the MySQL user and password from [Settings](settings.md#sites-and-terminal) (default `root`, no password) for everything on this page, for new sites and for actions. **Reset root password…** in Settings sets a new one if it's been lost. PostgreSQL uses the `postgres` user, trusted from this PC only.

## Backups

Every backup is listed with its kind: **by hand**, **automatic**, **before a restore** or **before a drop**.

**Restore** first dumps the database's current state (so a restore can itself be undone), then drops the database and loads the backup.

**Automatic backups** dump each user database every hour while Pilotlight is open, keep a dump only when the database changed since the last one, and keep the newest few per database (5 by default). Backups made by hand, before a drop or before a restore are never removed. Automatic backups appear on [Schedules](schedules.md) as the built-in `db-backups` schedule, so you can change how often they run.

> [!TIP]
> Backups are plain `.sql` files (`.pg.sql` for PostgreSQL), so they open in any tool and can go in your own backup routine.
