---
name: rustamp-database
description: Use when a task involves a local MySQL/MariaDB database, a .sql dump, or the logs of a site served by RUSTAMP Server (OpenCart, WordPress, Laravel...). Explains how to inspect schemas and data through the rustamp MCP tools instead of reading dump files.
---

# Working with databases through RUSTAMP Server

The `rustamp` MCP server talks to the databases that RUSTAMP Server runs (and to remote ones the user saved). Use it instead of opening dump files: a `.sql` export can be millions of lines and would burn the context for nothing.

## Rules

1. **Never read a `.sql` file to learn the schema.** Use the tools below. Read a dump only if the user explicitly asks for its text.
2. Start narrow: `list_connections` → `list_databases` → `list_tables` → `describe_table`. Use `find_in_schema` when you only know a word ("price", "customer").
3. Query with `query`: always `WHERE` + `LIMIT`, prefer `COUNT(*)`, and select only the columns you need. Results are capped and long cells are cut, so a careless query cannot flood the conversation.
4. To load a dump, call `import_sql` with the file path. The file never passes through the model. It needs "Allow changes" in RUSTAMP Server (MCP page); until then everything is read-only. Do not try to work around read-only mode.
5. For a remote database pass `connection` with a name from `list_connections`. Treat remote data as production: read only, unless the user says otherwise.
6. For website problems call `site_logs` (filter by site) before guessing: it shows requests, PHP errors and server events.

## Typical flow (e.g. an OpenCart project)

- `list_sites` to find the site's folder, PHP version and database.
- `find_in_schema` with the table prefix or feature word, then `describe_table` for the one or two tables that matter.
- Check data with a small `query`; compare against the code in the project folder.
- If RUSTAMP Server is not open, the MCP server starts it by itself; if the database engine is not installed it says so.
