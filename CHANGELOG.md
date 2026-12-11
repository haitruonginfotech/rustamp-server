# Changelog

All notable changes to RUSTAMP Server will be documented in this file.

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.3.3] - 2026-12-11

### Added

- **Mail.** A new Mail page runs [Mailpit](https://mailpit.axllent.org/) (MIT) so everything a local site sends, such as a WooCommerce checkout, a password reset or a report, lands in an inbox instead of going out.
  - One-click install from the official release, verified with its SHA-256. The page shows the installed version, checks for updates, and updates in one click (the two newest versions are kept).
  - The inbox is shown inside the app, with an "Open in browser" button as an alternative.
  - Each PHP site has its own **Mail** tab: follow the default, keep mail in the inbox only, also send to listed recipients, or send to everyone (with a confirmation). New sites follow the default set on the Mail page.
  - Real delivery through your own SMTP account, with presets for Gmail, Brevo and Amazon SES (STARTTLS, SSL/TLS, PLAIN and LOGIN). The password is stored encrypted for your Windows user and handed to Mailpit only while it runs.
  - **Save and test** tries the account for real (connect, encryption, login) without sending a message, shows each step, and explains what to change when it fails.
  - Mail turns on again at the next start once you have turned it on.
- **Logs page** with a live feed (requests, PHP, database, web server, apps, Mail and RUSTAMP) and the raw log files. Every Mail event, SMTP test step and failed delivery is recorded there.
- **Cron:** scheduled tasks per project.
- **MCP for AI:** `rustamp mcp`, a Claude Code plugin and a `.mcpb` extension; remote database connections; a one-click setup page; a guide for Google MCP Toolbox ([docs/MCP.md](docs/MCP.md)).
- **Database backups** with a mirror folder.
- Real-time CPU, RAM, GPU and VRAM meter in the header, and a redesigned Dashboard and Overview.
- Apps dropdown, grouped site overview, one-click AI client install.
- The daemon starts automatically with the app.

### Changed

- Every page now uses the full width of the window, with 36 px of padding.
- Text fields, dropdowns and text areas on the Mail page share one design.
- Liquid-glass header and toasts at the top of the window.
- The daemon API level is now 11, so an older daemon is restarted by the new app.

### Fixed

- Repeated "os error 32" when rebuilding the app in development: the dev script now stops old RUSTAMP processes first, and a dev build stops its daemon when it exits.
- The green "running" dot no longer shows on stopped sites.
- Restarting Mailpit after a settings change could fail with "port already in use" because the mail doors had not released their ports yet.

### Security

- SMTP and remote-database passwords are sealed with Windows data protection and never written to a file in plain text or put on a command line.
- The in-app inbox is limited to Mailpit on this computer (`127.0.0.1` / `localhost`).

## [0.0.2] - 2026-12-10

### Added

- New color system, a redesigned Sites page, PHP tab and PHP defaults, WordPress auto-login, hosts-file auto-sync.

## [0.0.1] - 2026-12-08

### Added

- First milestone: the daemon, the unified gateway, the CLI and the desktop app, with the installer pipeline.

[Unreleased]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.3.3...HEAD
[0.3.3]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.0.2...v0.3.3
[0.0.2]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/haitruonginfotech/rustamp-server/releases/tag/v0.0.1
