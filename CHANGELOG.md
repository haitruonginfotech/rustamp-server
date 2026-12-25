# Changelog

All notable changes to RUSTAMP Server will be documented in this file.

This project follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.3.15] - 2026-12-25

### Changed
- Whole code base is `cargo fmt`-clean and has 0 clippy warnings. CI now enforces rustfmt; clippy (`-D warnings`) runs report-only until it has been green on Windows.
- Download, checksum, timeout and TLS-handshake errors for Composer, OpenCart, WordPress and SMTP use the problem / cause / fix shape.

### Docs
- README: new Install section, the static "CI: not configured" badge removed (the live CI badge stays).

## [0.3.14] - 2026-12-25

### Changed
- Error messages now follow one shape: what went wrong, the cause, and how to fix it (`Problem. Cause: ... Fix: ...`). Applied first to the site screenshot errors, "no browser found", and "cannot listen on port" (which also names the program holding the port).

### Added
- Project hygiene for going public: `ci.yml` (tests on every push and pull request, UI syntax check, fmt/clippy report-only), `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `docs/STATUS.md`, an issue template and a licence note for the bundled CA bundle.

### Fixed
- Release notes no longer say "no administrator rights needed" (the desktop app asks for Administrator once per launch).

## [0.3.13] - 2026-12-25

### Fixed
- Site screenshot: some browsers exit cleanly without writing the file. RUSTAMP now runs the browser in its own work folder, picks up a `screenshot.png` written there, and the error lists what the browser left behind.

## [0.3.12] - 2026-12-22

### Fixed
- Site screenshot: "the browser did not produce a picture" — it now tries modern headless, classic headless and a no-sandbox run in turn, and the error shows the browser's own log lines.

## [0.3.11] - 2026-12-21

### Changed
- php.ini editor: Ctrl+F now searches inside the text box (find bar with next/previous, Enter/F3, Esc) instead of the window's own find box.
- Saving php.ini shows the progress overlay, so you can see it is working.

## [0.3.10] - 2026-12-21

### Fixed
- PHP: HTTPS from PHP (cURL/openssl) no longer fails with "unable to get local issuer certificate (20)" — RUSTAMP now ships a CA bundle to `conf/cacert.pem` and sets `curl.cainfo` / `openssl.cafile` in every installed PHP's php.ini (an existing valid path is kept).

## [0.3.9] - 2026-12-21

### Fixed
- Updating while Claude Desktop / Claude Code was open failed with "Error opening file for writing: resources\rustamp.exe": the installer and uninstaller now also stop `rustamp.exe` (the MCP server those apps run).

### Changed
- MCP page redone as three tabs. **Connection**: a "Connected apps" table (client, status, connected as, access, registered, Sign out / Allow again, Remove) plus the install buttons, access switch and remote databases. **Tools**: switch each function on or off (a switched-off tool is refused and hidden from the assistant's list). **Activity**: time, app, tool, details, OK/Error and duration of every call, filterable and kept on this computer only. Control API level 13.
- Importing a .sql file into a database that already has tables can now replace the old data (on by default): the old data is saved to `<data folder>\backups\imports\` first, the database is emptied, the file is loaded, and if the import fails the old data is put back. Both options can be unticked to add the file on top of what is there.
- Progress window: the top bar now moves with the running step (it stayed empty during a single long job such as a SQL import), the step details are no longer cut off, and an activity log lists what is being done (starting the server, converting, 10% steps…).
- New app icon: the taskbar and tray show a large light R (lime with a dark outline, no tile or border); the installer keeps the black tile icon.
- Startup now waits for the database and mail before anything is served, like Laragon: sites show a "starting" page that reloads itself, and the app shows a "Starting services…" card instead of letting you in early (no more MySQL connection errors in the first minute).

- The Windows app now starts as Administrator (one UAC prompt per launch), like Laragon, so the hosts file is updated for every new site without further prompts.

### Fixed

- Home screen: the Apps menu no longer stays empty when the daemon is still starting; it retries.
- Hosts update errors now name the missing sites and show the exact command to run in an Administrator PowerShell.

## [0.3.5] - 2026-12-14

### Added

- **Composer** is now an app next to phpMyAdmin (Stack → Apps → Composer, kept in `apps\composer`): its card shows the version, looks for a newer one on getcomposer.org and updates it with one click, and you pick which PHP version runs it. Laravel installs use this same copy, so nothing has to be installed in Windows.

### Changed

- New app icon (installer, taskbar, tray and the docs images): the R with the lightning bolt in the neon style.

### Fixed

- Importing a `.sql` file that PowerShell saved as UTF-16 (`mysqldump ... > file.sql` in PowerShell) no longer fails with thousands of "unexpected beginning of statement" errors: the app converts it to UTF-8 first.
- Choosing `D:\RUSTAMP-Server` with Browse in the installer no longer creates `D:\RUSTAMP-Server\RUSTAMP Server`: the installer now uses the folder you picked.
- A Laravel project with its own `.htaccess` in the folder above `public/` (shared-hosting style) answered every page with a 500: Apache now ignores `.htaccess` files above the document root.

## [0.3.4] - 2026-12-11

### Added

- **Import a `.sql` file inside the app** (Databases page, "Import .sql" or the Import button on a row): pick the file, pick or create the database, and the database program reads it directly. No upload size limit, no PHP time limit; a live progress bar (percent, MB read, speed, time left) and the result are shown and written to the Logs.
- **Restart everything** button in the header: PHP, nginx/Apache and the database server start again in one click.
- **Hosts file:** the first time Windows asks for approval, RUSTAMP also lets your user edit that one file (`rustamp hosts --grant`, undo with `--revoke`), so every later site is added without a prompt. `rustamp hosts --apply --domains a.local,b.local` takes the site list explicitly.

### Changed

- WordPress and Laravel sites now show their official logos, and CodeIgniter 3 and 4 projects are recognised and get the CodeIgniter logo.
- **Remove site** is no longer a red button at the top right of a site; it is a quiet "Remove this site…" link at the very bottom of the site page, so it is hard to click by mistake. The confirmation dialog is unchanged.
- Saving `php.ini` (or toggling an extension or a quick setting) now restarts the PHP workers, so the new limits apply at once instead of after a manual restart.
- The daemon API level is now 12, so an older daemon is restarted by the new app.

### Fixed

- A new site could be created without its hosts entry when the approval ran under a different Windows account: the elevated step now gets the site list directly and logs to `C:\\ProgramData\\RUSTAMP\\hosts.log`.
- The PHP limits saved in `php.ini` (upload size, execution time) now apply at once; before, phpMyAdmin kept showing the old values until PHP was restarted by hand.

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

[Unreleased]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.3.5...HEAD
[0.3.5]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.3.4...v0.3.5
[0.3.4]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.3.3...v0.3.4
[0.3.3]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.0.2...v0.3.3
[0.0.2]: https://github.com/haitruonginfotech/rustamp-server/compare/v0.0.1...v0.0.2
[0.0.1]: https://github.com/haitruonginfotech/rustamp-server/releases/tag/v0.0.1
