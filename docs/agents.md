# Agent access

An AI coding agent, such as Claude Code, can read your setup from Pilotlight: which services run, how each site is served, what the logs say, and what [Doctor](doctor.md) found. You can ask "why does shop.test show a 500?" and it looks for itself.

It's off by default, and it only reads. An agent can't start, stop, install or change anything through it.

## Turn it on

1. Open [Settings](pilotlight:go/settings) and tick **Let AI agents on this PC read this setup** under **Agent access**.

   ![Agent access in Settings, switched on](images/agents.webp)

2. Add Pilotlight to your agent. For Claude Code, press **Copy** and run the command in a terminal. It looks like this:

   ```
   claude mcp add --scope user pilotlight -- "C:\path\to\pilotlight.exe" mcp
   ```

3. Start a new Claude Code session and ask it something about your sites.

Pilotlight has to be running. In the tray is enough.

Other agents that support MCP (Model Context Protocol) take the same program in their own settings, usually like this:

```json
{
  "mcpServers": {
    "pilotlight": {
      "command": "C:\\path\\to\\pilotlight.exe",
      "args": ["mcp"]
    }
  }
}
```

## What an agent can read

| Tool | Returns |
|---|---|
| `status` | Each service with its version, state, ports and last error; the web server, PHP version and stack folder |
| `list_sites` | Each site's address, folders, PHP version, background processes and logs |
| `php` | Installed PHP versions, `php.ini` and extensions |
| `list_logs` | Every log on the Logs page |
| `read_log` | The last lines of one of those logs, up to 1,000, with an optional search |
| `doctor` | What Doctor finds, and what is fine |

`read_log` opens only the logs in that list, never a file by its path.

## What stays private

- Pilotlight only answers programs running as your Windows user (or as administrator). It listens on this PC only (`127.0.0.1`) and asks for a token, which it keeps in `agent.json` in its [home folder](reference.md#folders). The token changes each time Pilotlight starts.
- Passwords, tokens, cookies and keys are replaced with `[hidden]` before anything is sent. This goes by how they look, so it can miss one. Names, email addresses and other data in your logs are not hidden.
- What an agent reads goes to the company that runs its AI model. Leave this off if your logs hold data that mustn't leave the PC.
- Each read is noted in Pilotlight's own log: open [Logs](pilotlight:go/logs) and choose `pilotlight.log`.

> [!WARNING]
> Logs can contain text written by strangers, such as the address of a request to a [shared site](sharing.md). Pilotlight tells agents to treat it as data, but an agent can still be misled by it. Check what an agent wants to run before you allow it.

## Turn it off

Untick the setting. Agents lose access at once. To remove Pilotlight from Claude Code as well, run `claude mcp remove --scope user pilotlight`.

## If it doesn't work

- **"Pilotlight isn't reachable":** open Pilotlight, and check that the setting is on.
- **The agent lists no Pilotlight tools:** restart the agent. After an update of Pilotlight, or if you moved `pilotlight.exe`, it may need to connect again; in Claude Code, use `/mcp`.
