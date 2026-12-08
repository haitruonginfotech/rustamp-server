<p align="center">
  <img src="docs/assets/rustamp-banner.svg" alt="RUSTAMP Server — The Next-Generation Local Development Environment. One gateway. Every stack. Any platform." width="920" />
</p>

<p align="center">
  <a href="https://github.com/haitruonginfotech/rustamp-server/actions"><img src="https://img.shields.io/badge/CI-not%20configured-6e7781?style=flat-square&amp;logo=github" alt="CI: not configured" /></a>
  <a href="https://github.com/haitruonginfotech/rustamp-server/releases"><img src="https://img.shields.io/badge/latest%20stable-pending-6e7781?style=flat-square" alt="Latest stable: pending" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue?style=flat-square" alt="License: MIT" /></a>
  <img src="https://img.shields.io/badge/status-planning-F97316?style=flat-square" alt="Status: planning" />
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-powered-CE422B?style=flat-square&amp;logo=rust&amp;logoColor=white" alt="Rust-powered — planned" />
  <img src="https://img.shields.io/badge/Windows-target-0078D4?style=flat-square" alt="Windows target" />
  <img src="https://img.shields.io/badge/macOS-target-111827?style=flat-square&amp;logo=apple&amp;logoColor=white" alt="macOS target" />
  <img src="https://img.shields.io/badge/Linux-planned-FCC624?style=flat-square&amp;logo=linux&amp;logoColor=black" alt="Linux planned" />
</p>

<p align="center">
  <a href="#overview">Overview</a> •
  <a href="#planned-features">Features</a> •
  <a href="#architecture">Architecture</a> •
  <a href="#roadmap">Roadmap</a> •
  <a href="CHANGELOG.md">Changelog</a> •
  <a href="https://github.com/haitruonginfotech/rustamp-server/issues">Issues</a>
</p>

---

## Overview

**RUSTAMP Server** is a proposed Rust-powered, cross-platform local web development environment designed as an alternative to Laragon, LocalWP and XAMPP.

The goal is to bring PHP, WordPress, databases and modern web frameworks into a single, lightweight workspace — with native runtimes by default and containers as an optional fallback.

> **Stop fighting ports. Start building.**

**Project status:** Research and architecture planning. Features below describe the intended product, not an available stable release. The current repository does not yet provide a supported RUSTAMP installer.

## Why RUSTAMP?

Running multiple local development tools often means competing for ports 80 and 443, manually managing certificates, and switching between different runtime versions.

RUSTAMP aims to provide one unified gateway that routes local websites by hostname, without exposing internal application ports in browser URLs.

| Traditional setup | RUSTAMP target |
| --- | --- |
| `https://nexrc.test:8443` | `https://nexrc.test` |
| `https://localhost:8443/phpmyadmin` | `https://db.test` |
| Separate servers competing for ports | One gateway on ports 80 and 443 |
| Manual runtime switching | Per-site runtime configuration |

## Planned features

| Area | Planned capabilities |
| --- | --- |
| Unified gateway | Local domains, automatic HTTPS, reverse proxy and port management |
| Runtime manager | Multiple PHP versions, Apache, Nginx, Node.js and developer tools |
| Site manager | WordPress, WooCommerce, Laravel, OpenCart, static sites and modern JS apps |
| Database manager | MySQL, MariaDB, database access and backup/restore |
| Migration | Non-destructive import from Laragon and LocalWP |
| AI & MCP | Scoped, read-only-by-default access for AI coding agents |
| Diagnostics | Port conflicts, health checks, service monitoring and logs |

## Architecture

The proposed architecture uses a Rust core with a shared API for desktop UI, CLI and MCP clients. A single gateway owns HTTP/HTTPS ports when available.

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
    Gateway --> Tools["Database UI / Mail"]
    Services --> DB["MySQL / MariaDB"]
```

The specific gateway, desktop framework and runtime packaging strategy remain subject to technical validation.

## Roadmap

- [ ] Research, architecture decisions and technical proof of concept
- [ ] Unified gateway, local domains and trusted HTTPS
- [ ] Windows MVP with PHP and database management
- [ ] WordPress tooling and migration assistant
- [ ] macOS support and cross-platform runtime packaging
- [ ] CLI, MCP integration and extended runtime support
- [ ] Stable release and documentation

## License

RUSTAMP Server is licensed under the [MIT License](LICENSE). Third-party runtimes and dependencies remain subject to their respective licenses.

---

<p align="center">
  <strong>RUSTAMP Server</strong><br />
  One gateway. Every stack. Any platform.
</p>
