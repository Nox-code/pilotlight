# Schedules

Pilotlight can run a command or an [action](actions.md) on a timer, for the whole stack or for one site. Schedules run while Pilotlight is open, including when it's hidden in the tray.

![The Schedules page](images/schedules.webp)

## A new schedule

**New schedule** asks for three things:

- **What:** a command line (run with the stack's PHP on PATH) or an action.
- **When:** every N seconds, minutes or hours; daily or weekly at a time; or a cron expression such as `*/15 9-17 * * 1-5`.
- **Where:** the stack folder, or a site (the command runs in the site's folder, with the site's PHP).

If a run is still going when the next one is due, the next one is skipped. A run can have a timeout of up to an hour.

A Laravel site can add its scheduler in one click from its [Tools panel](sites.md#the-tools-panel). That runs `php artisan schedule:run` every minute, so each run, and its output, shows in the history.

## History and alerts

Each schedule keeps a history of its runs: when, how long, whether it passed, and the full output (in rolling log files under `<home>\logs`). You're told when a schedule **starts** failing and again when it **recovers**, not on every failed run. The sidebar shows a red dot on **Schedules** while one is failing.

**Pause** stops a schedule without deleting it, and **Resume** starts it again. **Run now** runs it once straight away, and **Stop** ends a run that's in progress.

## Missed runs

If the PC was asleep or Pilotlight was closed when a run was due, the run is skipped. Tick **Run once when a run was missed** to have the schedule run once as soon as Pilotlight can. Missed runs are never replayed one by one. That suits daily jobs such as backups.

> [!NOTE]
> On a Laragon stack, Pilotlight offers to import the jobs from Laragon's Cronical (`cronical.dat`) as schedules, and to stop Cronical so jobs don't run twice.
