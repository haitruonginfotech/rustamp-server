<p align="center">
  <img src="docs/assets/rustamp-banner.svg" alt="RUSTAMP Server — The Next-Generation Local Development Environment. One gateway. Every stack. Any platform." width="920" />
</p>

<p align="center">
  <img src="docs/assets/rustamp-badges.svg" alt="MIT license | Status: alpha | Rust powered | Windows first | macOS target | Linux planned" width="470" />
</p>

<p align="center">
  <a href="https://github.com/haitruonginfotech/rustamp-server/actions/workflows/ci.yml"><img src="https://github.com/haitruonginfotech/rustamp-server/actions/workflows/ci.yml/badge.svg" alt="CI status"></a>
</p>

<p align="center">
  <a href="#overview">Overview</a> •
  <a href="#planned-features">Features</a> •
  <a href="#architecture">Architecture</a> •
  <a href="#roadmap">Roadmap</a> •
  <a href="CHANGELOG.md">Changelog</a> •
  <a href="https://github.com/haitruonginfotech/rustamp-server/actions">CI</a> •
  <a href="https://github.com/haitruonginfotech/rustamp-server/releases">Releases</a> •
  <a href="LICENSE">MIT</a> •
  <a href="SECURITY.md">Security</a> •
  <a href="CONTRIBUTING.md">Contributing</a> •
  <a href="docs/STATUS.md">Status</a> •
  <a href="https://github.com/haitruonginfotech/rustamp-server/issues">Issues</a>
</p>

---

## Overview

**RUSTAMP Server** is a Rust-powered local web development environment, built as an alternative to Laragon, LocalWP and XAMPP. It puts PHP, WordPress, databases and modern web frameworks into one lightweight desktop app, with native runtimes by default.

> **Stop fighting ports. Start building.**

**Project status: alpha, Windows first (v0.3.15).** The desktop app, the background daemon and the gateway work today, and a Windows installer is built from each release tag, but there is no stable release yet. macOS and Linux are not available yet. Expect rough edges and breaking changes.

## Install

1. Download the Windows installer (`.exe`) from the [Releases](https://github.com/haitruonginfotech/rustamp-server/releases) page and run it. Windows 10 or 11, 64-bit.
2. Start **RUSTAMP Server**. It asks for Administrator once per launch, because it edits the hosts file and listens on ports 80 and 443.
3. Add a site, pick its PHP version, and open `https://<name>.local`. Sites use HTTPS with a local certificate authority created on your machine.

Your sites, databases and mail stay on your machine. If something goes wrong, the message names the cause and the fix; the log is under **Logs** in the app. Known problems are listed in [docs/STATUS.md](docs/STATUS.md).

## Why RUSTAMP?

Running several local development tools often means competing for ports 80 and 443, manually managing certificates, and switching between runtime versions.

RUSTAMP gives you one gateway that routes local websites by hostname, so internal application ports never show up in your browser URLs. If another program already holds a port, RUSTAMP tells you which one, and you can move the gateway to other ports from **System → Settings** without editing files.

| Traditional setup | RUSTAMP |
| --- | --- |
| `https://website.local:8443` | `https://website.local` |
| `localhost:8080/phpmyadmin`, manually configured | `localhost/phpmyadmin`, already signed in with your database account |
| Separate servers competing for ports | One gateway on 80/443, or on ports you choose |
| Manual runtime switching | Per-site runtime configuration |
| Database started by hand | MySQL / MariaDB starts with the app on port 3306 |

## Features

| Area | What works today |
| --- | --- |
| Unified gateway | Local `*.local` domains, automatic HTTPS with a local CA limited to `.local`, reverse proxy, live port changes, port-conflict diagnostics |
| Runtime manager | Download and switch PHP versions per site; Apache and Nginx as optional backends; Node.js and Python app sites |
| Site manager | PHP, static, proxy, Node and Python sites; one-click WordPress, Laravel (Composer) and OpenCart installs; each project keeps its source in `website\` (Laravel is served from `website\public`) |
| Databases | MySQL and MariaDB download and version choice, auto start (falls back to 3307 if 3306 is taken), one database per site, **Manage Databases** (add, edit, drop), configurable account that follows into every tool and `wp-config.php` |
| Apps | phpMyAdmin, Adminer and AdminNeo picked up from the `apps` folder at `localhost/<folder>`, signed in automatically, with update and rollback from each official website |
| Migration | Reuse PHP, MySQL and MariaDB builds found in Laragon and LocalWP |
| MCP for AI | `rustamp mcp` lets Claude and other assistants browse schemas, run capped queries, import `.sql` files and read site logs without loading dumps; one-click setup, `.mcpb` extension and a Claude Code plugin, see [docs/MCP.md](docs/MCP.md) |
| Mail | [Mailpit](https://mailpit.axllent.org/) installed and updated from the app, every PHP site's mail caught in an inbox shown inside the app; per site choose to keep mail here, also send to listed recipients, or send to everyone through your own SMTP account (Gmail, Brevo, Amazon SES or any server), with a connection test |
| Cron | Scheduled tasks per project |
| Logs | Live feed of requests, PHP, database, web server, apps and mail events, plus the raw log files |
| Backups | Database backups with a mirror folder |
| SQL import | Import a `.sql` file from the Databases page with a live progress bar: no upload size or PHP time limit |
| Desktop app | Live CPU / RAM / GPU / VRAM meter, tray icon, English and Vietnamese interface, self-update from GitHub Releases |

Still planned: macOS and Linux, a CLI for everything the app does, a WordPress migration assistant, database restore from the backups, and Mail extras per site.

## Architecture

A Rust workspace (`core`, `gateway`, `daemon`, `cli`) plus a Tauri desktop app. The daemon (`rustampd`) owns the gateway and every managed service and exposes a loopback-only control API; the desktop UI, the CLI and, later, MCP clients all talk to it.

```mermaid
flowchart TD
    UI["Desktop UI"] --> Core["Rust Core / Daemon"]
    CLI["RUSTAMP CLI"] --> Core
    MCP["MCP Server"] --> Core
    Core --> Gateway["Unified Gateway"]
    Core --> Services["Runtime & Service Manager"]
    Browser["Browser :80 / :443"] --> Gateway
    Gateway --> PHP["PHP / WordPress / Laravel"]
    Gateway --> JS["Node.js / Next.js"]
    Gateway --> Tools["phpMyAdmin / Adminer / AdminNeo"]
    Services --> DB["MySQL / MariaDB"]
```

Everything listens on 127.0.0.1 only. The database account is passed to tools through generated config files, never on a command line.

## Roadmap

- [x] Research, architecture decisions and technical proof of concept
- [x] Unified gateway, local domains and trusted HTTPS
- [x] Windows MVP with PHP and database management
- [ ] WordPress tooling (one-click install is done; migration assistant is not)
- [ ] macOS support and cross-platform runtime packaging
- [x] MCP integration, Logs, Cron and Mail
- [ ] CLI for everything the app does and extended runtime support
- [ ] Stable release and documentation

## License

RUSTAMP Server is licensed under the [MIT License](LICENSE). Third-party runtimes and dependencies remain subject to their respective licenses.

## Brand assets

The logo (a bold R cut by a lightning bolt) lives in [`docs/assets`](docs/assets): the [banner](docs/assets/rustamp-banner.svg), the [square mark](docs/assets/rustamp-logo-mark.svg), the [animated mark](docs/assets/rustamp-logo-animated.svg) with its pulsing bolt and light sweep (motion is switched off for readers who prefer reduced motion), the [horizontal logo](docs/assets/rustamp-logo-horizontal.svg) and the [badges](docs/assets/rustamp-badges.svg). The app icon is generated from the same artwork.

---

<p align="center">
  <img src="docs/assets/rustamp-logo-animated.svg" alt="RUSTAMP Server logo" width="96" /><br />
  <strong>RUSTAMP Server</strong><br />
  One gateway. Every stack. Any platform.
</p>
