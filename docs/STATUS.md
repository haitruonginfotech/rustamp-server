# Project status

Alpha, Windows first. Updated with each release; see `CHANGELOG.md` for the detail.

| Area | State | Notes |
| --- | --- | --- |
| Gateway, local HTTPS, `.local` domains | Working | Local CA limited to `.local` |
| PHP manager | Working | Download, import from Laragon/LocalWP, per-site version, php.ini editor with search |
| Apache / Nginx backends | Working | Optional; built-in server otherwise |
| MySQL / MariaDB | Working | Download, per-site database, backups, `.sql` import (replace mode with backup) |
| Site installers | Working | WordPress, Laravel, OpenCart |
| Mail (Mailpit) | Working | Inbox inside the app |
| Cron, logs, doctor | Working | |
| MCP for AI assistants | Working | Connection / Tools / Activity tabs, read-only by default |
| Site screenshots | Needs work | Fails on some Edge builds; under investigation |
| Automated checks on pull requests | New | `ci.yml` runs tests; fmt and clippy are report-only until clean |
| macOS / Linux | Planned | |
| PostgreSQL, Redis, MongoDB | Planned | |
| Share a site over a tunnel | Idea | Off by default and confirmed each time, if built |
| Config snapshots and rollback | Idea | |
| Importers for sites from Laragon / XAMPP / Wamp | Idea | PHP/MySQL builds already import |

## Known limits

- The desktop app needs Administrator once per launch (hosts file, ports 80/443).
- The first update after installing an older build may hit a locked `rustamp.exe`; close Claude Desktop/Code and retry.
