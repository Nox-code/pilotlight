# Dashboard and profiles

The Dashboard shows every enabled service. Running ones get a card; stopped ones are listed underneath.

![The Dashboard with four services running](images/stack-running.webp)

## Services

Each card has **Stop** and **Restart**, a link to its logs, and shortcuts such as **Open inbox** for Mailpit or **Test the configuration** for Apache. A stopped service shows **Start** and a version picker when several versions are installed.

Port badges show who holds each port:

| Badge | Meaning |
|---|---|
| `:3307 in use by Pilotlight` | The service is running and listening |
| `:5432 free` | Nothing is using the port |
| Red, with a program name | Another program has the port; the service can't start until it's freed |

Pilotlight stops services gracefully: MySQL and PostgreSQL get a clean shutdown, not a kill. If a service crashes, you get a message, and a Windows notification while Pilotlight is hidden in the tray.

> [!NOTE]
> Services left running by an earlier session (or started outside Pilotlight from the stack folder) are **adopted**: they show as running and **Stop** works as usual.

## The stack bar

The bar at the top summarises the stack:

- **Services** shows how many are running. **Start N stopped**, **Restart all** and **Stop all** act on every enabled service.
- **PHP** shows the active version. **Switch** changes it (see [PHP](php.md)).
- **Profile** saves or switches a whole stack (below).
- **Ports** reads "all clear", or the number of conflicts. Click it to see them on [Monitor](monitor-and-logs.md).
- **Nuke…** is the big reset for when something is stuck (below).

## Profiles

A profile saves the stack under a name: the PHP and Node versions, each service's version, Apache or Nginx, and which services to start. Switching to a profile checks that every version is still installed, stops everything, applies the profile and starts its services, then reports in one message.

Switch profiles from the stack bar, the [command palette](pilotlight:palette), or the tray icon's **Switch profile** menu. It suits projects that need different versions, such as a legacy app on PHP 8.1 with MySQL 5.7 and a new one on PHP 8.4 with PostgreSQL.

## Nuke

**Nuke…** first shows what it will do, then stops every service Pilotlight runs and kills leftover processes from the stack folder, such as a stray `php-cgi` or a `mysqld` started by hand. You can also tick an option to remove the stack's entries from your user PATH. Use it when ports stay busy after a crash, or before uninstalling.

## The tray

Pilotlight keeps an icon in the notification area. It's in colour while any service is running and greyed out when none is, and its tooltip says how many are running. Its menu has **Open Pilotlight**, then **Start all** when something is stopped and **Stop all** when something is running (both when only some are), **Switch PHP**, **Switch profile** and **Quit**. Whether closing the window hides Pilotlight in the tray or quits it is set in [Settings](settings.md#closing-pilotlight).
