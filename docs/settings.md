# Settings

![The Settings page](images/settings.webp)

## Stack root

The folder that holds the stack. **Save root** checks the folder and says which kind it is:

- **Standalone:** a folder Pilotlight manages itself (usually one it created from [Setup](setup.md)).
- **Laragon:** a Laragon install (it has `usr\laragon.ini`). Pilotlight uses Laragon's PHP versions, servers and sites in place, and keeps Laragon's version choices in step with its own. Close Laragon before starting services from Pilotlight.

## Sites and terminal

- **Domain ending:** `.test` by default, and the safe choice. `.dev`, `.app` and `.local` are refused because browsers or Windows treat them specially. A change takes effect after **Apply** on the Sites page.
- **Sites folder:** empty means `<stack>\www`.
- **Terminal:** Windows PowerShell, PowerShell 7 or Command Prompt, for every **Terminal** button.
- **MySQL login:** the user and password Pilotlight, new sites and actions use. **Reset root password…** sets a new one when it's lost.
- **ngrok authtoken:** only needed for [sharing through ngrok](sharing.md).

> [!NOTE]
> The MySQL password and the ngrok token are kept in `pilotlight.json` as plain text, like a `.env` file. Use local-only passwords.

## Startup and alerts

- **Start Pilotlight when I sign in to Windows:** it starts hidden in the tray.
- **Start all services when Pilotlight opens.**
- **Notify me when a service crashes:** a Windows notification while Pilotlight is hidden. Inside Pilotlight you always get a message.
- **Keep the last N notifications:** every message is kept under the bell in the top bar, so you can read and copy errors later.

## Updates

- **Check for updates automatically:** a few seconds after Pilotlight opens, then once a day. When a newer version is out, a banner at the top of every page offers it. Pilotlight never installs anything without a click. See [Updating](reference.md#updating).
- **Check for updates:** checks now, and brings the banner back if you dismissed it.

## Closing Pilotlight

- **When you close the window:** keep running in the tray, or quit.
- **When Pilotlight quits (or crashes):** stop the services it runs (gracefully on Quit), or leave them running so your sites stay up. Pilotlight takes them back over the next time it opens.
- **Also kill stack processes Pilotlight did not start:** like [Nuke](dashboard.md#nuke), but leaves your PATH alone.

## Agent access

**Let AI agents on this PC read this setup** is off by default. While it's on, an AI agent such as Claude Code can look up your services, sites, PHP, logs and Doctor's findings, and change none of them. See [Agent access](agents.md).

## Density

**Comfortable** is the default. **Compact** tightens buttons, fields, the sidebar and lists, so more fits on screen. It is remembered on this PC, not in your Pilotlight settings file.

## Theme

Thirteen themes are built in, dark and light: see them all in [Themes](themes.md). Themes are JSON files: **Make an editable copy** writes the current theme to the themes folder with every colour spelled out, ready to tweak. **Import theme…** adds one someone shared, and **Reload** picks up edits. A file named like a built-in theme replaces it.

## Folders and service manifests

**Folders** links to everything Pilotlight keeps: the stack root, its home, services, scripts, logs and backups.

Each service is described by a small TOML **manifest** in `<home>\services`: how to start it, its ports, its config file and its logs. Change a port there and press **Reload manifests**. See the [Reference](reference.md#service-manifests).
