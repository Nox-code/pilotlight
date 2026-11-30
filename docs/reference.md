# Reference

## Keyboard shortcuts

| Keys | Does |
|---|---|
| <kbd>Ctrl</kbd> <kbd>K</kbd> | Open the command palette: pages, actions, PHP versions, profiles, scripts and help |
| <kbd>↑</kbd> <kbd>↓</kbd> <kbd>Enter</kbd> | Choose in the palette |
| <kbd>Ctrl</kbd> <kbd>S</kbd> | Save on the Config page |
| <kbd>Esc</kbd> | Close a dialog or the palette |

![The command palette searching for php](images/palette.webp)

## Folders

Pilotlight keeps two folders apart: its **home** (settings and things you make) and the **stack** (tools, data and sites).

**Home:** the installed app uses `%LOCALAPPDATA%\Pilotlight`. A copy of `pilotlight.exe` elsewhere keeps its home next to itself, unless that folder isn't writable. The `PILOTLIGHT_HOME` environment variable overrides both.

| In home | What |
|---|---|
| `pilotlight.json` | Settings, version choices, schedules, profiles |
| `services\` | Service manifests |
| `actions\`, `scripts\` | Your actions (TOML) and PowerShell scripts |
| `templates\`, `themes\` | Config templates and themes |
| `certs\` | The local certificate authority and site certificates |
| `backups\` | Database dumps (`backups\db`) and every file Pilotlight backed up before changing it |
| `logs\` | Service console output, site processes, schedule runs |

**Stack:** the folder chosen in Setup or Settings, such as `C:\pilotlight`.

| In the stack | What |
|---|---|
| `bin\<tool>\<version>\` | Each installed tool, versions side by side |
| `data\` | Database data folders |
| `etc\pilotlight\` | Generated config: site vhosts, Nginx server blocks, Apache's PHP wiring |
| `www\` | Your sites |

## Variables for scripts and actions

| Variable | Value |
|---|---|
| `PILOTLIGHT_ROOT` | The stack folder |
| `PILOTLIGHT_HOME` | Pilotlight's home folder |
| `PILOTLIGHT_PHP` | The PHP folder in use (the site's own, when pinned) |
| `PILOTLIGHT_SITE`, `PILOTLIGHT_SITE_URL` | The site's folder and URL (site actions) |
| `PILOTLIGHT_MYSQL_USER`, `MYSQL_PWD` | The MySQL login from Settings |

Placeholders inside action files are listed in [Actions](actions.md#making-your-own).

## Service manifests

Each service is a TOML file in `<home>\services`. Edit one, then press **Reload manifests** in Settings. For example, Redis:

```toml
name = "redis"
label = "Redis"
enabled = false
order = 40
bin = "{root}/bin/redis/{version}/redis-server.exe"
args = ["redis.windows.conf"]
cwd = "{root}/bin/redis/{version}"
main_config = "{root}/bin/redis/{version}/redis.windows.conf"
port = 6379
health = "tcp"
```

`{root}` is the stack folder and `{version}` the version folder chosen for the service. Changing `port` here changes the port Pilotlight checks. Change the port in the server's own config file too, on the [Config page](config.md).

## Command line

| Flag | Does |
|---|---|
| `--tray` | Start hidden in the tray (what **Start Pilotlight when I sign in** uses) |

Only one Pilotlight runs at a time. Starting it again brings the open window to the front.

## Uninstalling

Use **Installed apps** in Windows Settings. The uninstaller removes the app; your stack, sites and home folder stay. To remove everything else:

1. **Settings → Startup and alerts:** turn off **Start Pilotlight when I sign in**.
2. **Sites → HTTPS → Remove certificate** takes Pilotlight's certificate authority out of Windows.
3. Pilotlight's site names are in the hosts file (`C:\Windows\System32\drivers\etc\hosts`), between `# pilotlight begin` and `# pilotlight end`. Delete that block in an editor run as administrator.
4. Delete `%LOCALAPPDATA%\Pilotlight` and the stack folder.
