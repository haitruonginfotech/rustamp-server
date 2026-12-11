# MCP for AI assistants / MCP cho trợ lý AI

RUSTAMP Server includes an MCP server (`rustamp mcp`). It lets an AI assistant look into your local databases and website logs **without reading huge `.sql` files**: it lists tables, describes columns, runs capped queries and imports dumps straight from disk.

RUSTAMP Server có sẵn MCP server (`rustamp mcp`). Trợ lý AI xem được database và log website mà **không phải đọc file `.sql` khổng lồ**: liệt kê bảng, xem cột, chạy truy vấn có giới hạn, nạp file dump thẳng từ ổ đĩa.

| Tool | What it does |
| --- | --- |
| `list_connections` | local database and the remote ones you saved |
| `list_sites` | websites served by RUSTAMP, with folder, PHP and database |
| `list_databases` / `list_tables` | databases and tables with row counts and sizes |
| `describe_table` / `find_in_schema` | columns, indexes, keys; search by word |
| `query` | one SQL statement, results capped (rows and cell length) |
| `import_sql` | load a `.sql` file without its text passing through the AI |
| `site_logs` | recent requests, PHP errors and server events |

Safety: read-only by default, one statement per query, `INTO OUTFILE`/`LOAD_FILE` blocked, changes must be allowed per connection on the MCP page, remote passwords stay on your PC (Windows DPAPI) and are never shown to the assistant.

## 1. One click inside the app (recommended) / Một chạm trong app

Open **MCP** in RUSTAMP Server and press **Install** next to Claude Desktop and/or Claude Code. Restart Claude Desktop (or start a new Claude Code session). RUSTAMP keeps a backup of `claude_desktop_config.json` before editing it and leaves your other servers alone.

Mở trang **MCP** trong RUSTAMP Server, bấm **Cài** cạnh Claude Desktop và/hoặc Claude Code, rồi khởi động lại Claude Desktop (hoặc mở phiên Claude Code mới). App sao lưu `claude_desktop_config.json` trước khi sửa và không đụng vào các server khác.

## 2. Claude Desktop extension (.mcpb)

On the MCP page press **Create and open** under *Claude Desktop extension*. Claude Desktop shows an install dialog; afterwards RUSTAMP is listed under *Settings → Extensions*. The file is `%APPDATA%\RUSTAMP\mcp\rustamp.mcpb` (it carries its own copy of `rustamp.exe`; recreate it after updating RUSTAMP Server).

Trên trang MCP bấm **Tạo và mở** ở mục *Tiện ích Claude Desktop*. Claude Desktop hiện hộp thoại cài đặt, sau đó RUSTAMP nằm trong *Settings → Extensions*. File nằm ở thư mục dữ liệu của RUSTAMP; hãy tạo lại sau khi cập nhật RUSTAMP Server.

## 3. Claude Code plugin (from GitHub) / Plugin Claude Code từ GitHub

For people who want the integration without the desktop app's buttons, or want to share it with a team. The plugin adds the MCP server **and** a skill that teaches Claude to use the database tools instead of reading dumps.

```text
/plugin marketplace add haitruonginfotech/rustamp-server
/plugin install rustamp@rustamp
```

The plugin starts `rustamp mcp`, so `rustamp.exe` must be on your `PATH`. Add the folder that contains `rustamp.exe` once (the MCP page of the app shows its full path; PowerShell, adjust the path):

```powershell
[Environment]::SetEnvironmentVariable("Path", $env:Path + ";C:\Users\<you>\AppData\Local\RUSTAMP Server", "User")
```

Open a new terminal afterwards and check with `rustamp --help`. If you do not want to touch `PATH`, use way 1 instead: it stores the full path to `rustamp.exe`.

Plugin cần `rustamp.exe` nằm trong `PATH`. Thêm thư mục chứa `rustamp.exe` (trang MCP trong app hiển thị đường dẫn đầy đủ) vào `PATH` một lần bằng lệnh ở trên (sửa đường dẫn cho đúng máy), mở terminal mới rồi kiểm tra bằng `rustamp --help`. Không muốn đụng `PATH` thì dùng cách 1, vì cách đó lưu đường dẫn đầy đủ tới `rustamp.exe`.

## Manual setup / Cài thủ công

Claude Code: `claude mcp add --scope user rustamp -- "C:\path\to\rustamp.exe" mcp`

Claude Desktop, Cursor and others, add to the MCP servers of the app:

```json
{ "mcpServers": { "rustamp": { "command": "C:\\path\\to\\rustamp.exe", "args": ["mcp"] } } }
```

## Other databases / Database khác

For PostgreSQL, BigQuery, Cloud SQL and more, run Google's [MCP Toolbox](https://github.com/googleapis/mcp-toolbox) next to RUSTAMP, for example `claude mcp add toolbox -- "C:\tools\toolbox.exe" --prebuilt=postgres --stdio`.
