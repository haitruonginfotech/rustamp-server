# Security policy

RUSTAMP Server is a **local** development tool. It listens on `127.0.0.1` only and nothing in it uploads your projects, databases or logs anywhere.

## Reporting a vulnerability

Please do **not** open a public issue for a security problem. Use GitHub's private reporting instead:
**Security tab → Report a vulnerability** on <https://github.com/haitruonginfotech/rustamp-server>.

Include the version, what you did, and what you saw. You will get a first answer within a few days. Fixes ship as a normal release and are named in the CHANGELOG once users have had time to update.

## What is in scope

- The gateway, the daemon control API and the `rustamp mcp` server (anything reachable from another process or page on the machine).
- The local certificate authority: it is created on your machine, its key never leaves it, and certificates are limited to `.local` names.
- Downloads of PHP, MySQL, MariaDB, Mailpit and tools: they must come from the official sources and be verified.
- The installer and updater (updates are signed).

## How the risky parts are handled

| Area | Behaviour |
| --- | --- |
| Network | Services bind to loopback only. Nothing is exposed to the LAN or the internet unless you set it up yourself. |
| MCP for AI assistants | Read-only by default. Writing (for example importing a `.sql` file) needs the write switch in the MCP page. Every call is listed in the Activity tab, and any connected app can be signed out or removed. |
| Database passwords | Kept on this machine and passed to the apps you open; never written to logs. |
| Local CA | Trusting it is a choice made in the app; removing the RUSTAMP certificate from Windows undoes it. |
| Administrator rights | The desktop app asks for them once per launch to edit the hosts file and bind ports 80/443. The `rustamp` CLI and MCP server run without them. |

## Supported versions

Only the latest release gets fixes while the project is alpha.
