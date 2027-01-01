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
| `agent.json` | Only while [agent access](agents.md) is on: where Pilotlight listens for agents, and the token they need |
| `pilotlight.log` | Pilotlight's own log: warnings and errors from the app itself. Capped at 1 MB; the previous one is kept as `pilotlight.log.1` |
| `services\` | Service manifests |
| `actions\`, `scripts\` | Your actions (TOML) and PowerShell scripts |
| `templates\`, `themes\` | Config templates and themes |
| `certs\` | The local certificate authority and site certificates |
| `backups\` | Database dumps (`backups\db`) and every file Pilotlight backed up before changing it. `index.jsonl` lists where each of those files came from (backups made since 0.48.0), for the [config history](config.md#history) |
| `logs\` | Service console output, site processes, schedule runs |
| `webview\` | The window's own data, such as the notification history |

**Stack:** the folder chosen in Setup or Settings, such as `C:\pilotlight`.

| In the stack | What |
|---|---|
| `bin\<tool>\<version>\` | Each installed tool, versions side by side |
| `data\` | Database data folders |
| `etc\pilotlight\` | Generated config: site vhosts, Nginx server blocks, Apache's PHP wiring |
| `etc\ssl\` | PHP's CA bundle: `cacert.pem` (built), curl.se's `cacert-upstream.pem` and your certificates in `custom\` |
| `www\` | Your sites |

## Variables for scripts and actions

| Variable | Value |
|---|---|
| `PILOTLIGHT_ROOT` | The stack folder |
| `PILOTLIGHT_HOME` | Pilotlight's home folder |
| `PILOTLIGHT_PHP` | The PHP folder in use (the site's own, when pinned) |
| `PILOTLIGHT_SITE`, `PILOTLIGHT_SITE_URL` | The site's folder and URL (site actions) |
| `PILOTLIGHT_INPUT_<ID>` | The answer to an action's question, with its id in capitals |
| `PILOTLIGHT_MYSQL_USER`, `MYSQL_PWD` | The MySQL login from Settings |

These are set for the steps of an action. A script started with **Run script …** only gets `PILOTLIGHT_ROOT` and `PILOTLIGHT_PHP`.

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
| `mcp` | Run as an MCP server for an AI agent, on standard input and output. It opens no window and needs Pilotlight running. See [Agent access](agents.md) |

Only one Pilotlight window runs at a time. Starting it again brings the open window to the front.

## Updating

When a newer version is published, Pilotlight shows a banner: **Pilotlight 0.38.0 is available**. **What's new** opens the release notes on GitHub. **Install and restart** downloads the update, checks its signature, and closes Pilotlight while the installer runs. A few seconds later, the new version opens.

Running services are handled the way quitting handles them. If **Settings → Closing Pilotlight** is set to **Leave them running**, they keep going and the new version takes them back over. Otherwise they're stopped first.

If the download or the signature check fails, nothing is installed and Pilotlight keeps running. The banner says what went wrong. You can try again, or download the installer from the [releases page](https://github.com/Nox-code/pilotlight/releases).

To check by hand, or to turn the automatic check off, see [Settings → Updates](settings.md#updates). Versions before 0.38.0 can't update themselves: install 0.38.0 once by hand.

### Installing by hand

Run the new version's installer. It finds the existing install and keeps your settings and data. It asks whether to uninstall the old version first; either answer is fine.

Keep the folder it suggests. Pilotlight keeps its settings next to `pilotlight.exe`, so if you choose a different folder, the installer offers to use the existing one instead. If you decline, Pilotlight starts with empty settings, and the old ones stay in the old folder.

## Uninstalling

Use **Installed apps** in Windows Settings. The uninstaller removes the app, its Start menu entry and its sign-in entry. Your stack folder and sites are never touched.

Tick **Delete the application data** to also remove what Pilotlight keeps in its [home folder](#folders): settings, logs, service definitions and certificates. This includes your own actions, scripts, templates and themes, so copy any you want to keep first. `backups\` is kept, and the uninstaller tells you where it is. Anything else in the folder is left alone.

To remove everything else:

1. **Before uninstalling**, use **Sites → HTTPS → Remove certificate** to take Pilotlight's certificate authority out of Windows.
2. Pilotlight's site names are in the hosts file (`C:\Windows\System32\drivers\etc\hosts`), between `# pilotlight begin` and `# pilotlight end`. Delete that block in an editor run as administrator.
3. If you added Pilotlight to Claude Code, run `claude mcp remove --scope user pilotlight`.
4. Delete the `backups` folder and the stack folder once you no longer need them.
