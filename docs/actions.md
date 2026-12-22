# Actions

An action is a named command, or a chain of them, that Pilotlight runs and checks for you. "Migrate", "Set up after cloning" and "Back up all databases" are actions. Pilotlight judges each step itself (the exit code, plus checks such as "this file now exists" or "this URL answers"), so a run tells you exactly which step failed and why.

![The Actions page](images/actions.webp)

## Running one

Actions appear where they apply:

- **On a site:** in its [Tools panel](sites.md#the-tools-panel). Laravel actions only appear on Laravel sites. Pinned actions get a button on the site's row.
- **On a service:** as buttons on its Dashboard card, such as **Back up all databases** on MySQL.
- **Anywhere:** press <kbd>Ctrl</kbd> <kbd>K</kbd> and type its name.

**Run on a schedule…** on the Actions page puts an action on a timer (see [Schedules](schedules.md)).

A run opens a dialog with each step's progress and output. Some actions ask a question first (a migration name, say) or ask you to confirm.

## Built in

| Group | Actions |
|---|---|
| Laravel | About this app, Clear caches, Fresh database and seed, Link storage, List routes, Migrate, Set up after cloning |
| Packages | Composer install, Install predis, npm install and build, Update Composer |
| Apache | Test the configuration |
| MySQL | Back up all databases |
| Sites | Check the site answers |

## Making your own

**New action** opens the builder, and **Start from a recipe** fills it in for common shapes: a command on a site, starting a service and then running, waiting for a URL, or wrapping a PowerShell script. Every action is a small TOML file in `<home>\actions`, so you can also write one by hand, copy one to a teammate, or **Import TOML**. A file with the same name as a built-in action replaces it.

```toml
label = "Migrate and seed"
group = "Laravel"
scope = "site"            # site, service or global
when = ["laravel"]        # only offered on Laravel sites

[[steps]]
label = "Start MySQL"
service = "start mysql"
only_if = ["!running:mysql"]   # skipped when MySQL is already up

[[steps]]
label = "Migrate"
run = "php artisan migrate --seed --force"
expect = { output_lacks = ["error"] }
```

Each step does one thing:

| Key | Does |
|---|---|
| `run` | A command line, run in the site folder (or the stack folder) with the stack's PHP, Composer and Node first on PATH |
| `script` | A PowerShell script from the scripts folder (name without `.ps1`) |
| `service` | `start mysql`, `stop apache`, `restart redis`… |
| `open` | A URL or folder |

A step can also have `cwd` (the folder to run in), `only_if` guards (skip the step when one fails), `timeout` (seconds) and `on_fail = "continue"`. `expect` decides success: `exit`, `any_exit`, `output_has`, `output_lacks`, `files`, `url`, `port` and `wait`. Without `expect`, exit code 0 means success.

Guards, for `when` and `only_if`: `laravel`, `file:<path>`, `env:<KEY>` or `env:<KEY>=<value>` (from the site's `.env`), `service:<name>` (installed), `running:<name>`, `tool:<node|npm|composer|git>`, `php>=8.3` (the site's PHP version) and `ext:<name>` (a PHP extension that's on). Put `!` in front to negate a guard.

Placeholders in commands, URLs and paths: `{site.name}`, `{site.domain}`, `{site.path}`, `{site.url}`, `{site.public}`, `{root}`, `{home}`, `{php}`, `{php.dir}`, `{php.version}`, `{date}`, `{time}`, and `{input.<id>}` for answers to the action's questions.

## Scripts

PowerShell scripts (`.ps1`) in `<home>\scripts` show up on the Actions page and in the palette as **Run script …**, and actions can call them. A script that runs as a step of an action has these variables set:

| Variable | Value |
|---|---|
| `PILOTLIGHT_ROOT` | The stack folder |
| `PILOTLIGHT_HOME` | Pilotlight's home folder |
| `PILOTLIGHT_PHP` | The active PHP folder |
| `PILOTLIGHT_SITE`, `PILOTLIGHT_SITE_URL` | The site's folder and URL (in a site action) |
| `PILOTLIGHT_INPUT_<ID>` | The answer to the action's question with that id, in capitals |
| `PILOTLIGHT_MYSQL_USER`, `MYSQL_PWD` | The MySQL login from Settings, so `mysql` and `mysqldump` need no `-p` |

A script you start with **Run script …** isn't tied to a site or an action, so it only gets `PILOTLIGHT_ROOT` and `PILOTLIGHT_PHP`. To use the others, wrap it in an action with the PowerShell script recipe.

`hello-pilotlight.ps1` is there to start from: it prints those two and the folder it runs in.
