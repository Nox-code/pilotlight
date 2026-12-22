# Monitor and logs

## Monitor

Monitor shows the services that are running live: state, process IDs, CPU, memory, ports and uptime, with a short history for CPU and memory. It's where the Dashboard's **Ports** badge leads when there's a conflict.

Services that are stopped or turned off are folded into **Not running** under the table, with their ports. Open it to check whether something else holds a port before you start a service; it stays open or closed as you left it.

![The Monitor page](images/monitor.webp)

Each port is shown as:

- **ours:** the service is listening on it;
- **free:** nothing is using it;
- **a program name** (red): something else holds it, and the service can't start until it lets go. See [A port is in use](troubleshooting.md#a-port-is-in-use).

## Logs

Logs puts every log in one place: each service's error log, access log and console output, the output of each site's processes (Vite, queue workers…), schedules and shares, and Pilotlight's own log (under **Pilotlight**, with the previous file once the log has rotated). Pick one from the **Log** list at the top.

![The Logs page](images/logs.webp)

- **Follow** keeps the newest lines in view as they arrive.
- **Show** filters to **Warnings and errors** or just **Errors**.
- **Search the log** narrows the view to matching lines.
- **Copy on select** copies text the moment you finish selecting it.
- **Clear view** hides what's loaded so far without changing the file.
- **Open folder** shows the log file in Explorer.

The viewer loads the last 5,000 lines of a file. **Logs** links on Dashboard cards and site rows open the right log directly.

### Copy for AI

Point at an entry and press **Copy for AI** to copy it as Markdown, ready to paste into Claude, ChatGPT or a bug report. The copy holds:

- the whole entry with its stack trace. A long trace is shortened, keeping the lines from your own code;
- the site and its folder, the log file, the PHP version, and each service with its version and state;
- the last few warnings and errors before it in the same log. For output without levels, such as Vite's, it's the last few lines.

Nothing is sent anywhere: it only goes on your clipboard.

> [!IMPORTANT]
> Pilotlight replaces what looks like a password, token, key, cookie or login with `[hidden]`, and takes your Windows user name out of paths. It can't recognise everything private, such as customer names or email addresses in a query, so read the text before you share it.
