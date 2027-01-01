# Nabu Files

**Nabu Files** (`nabu`) is a native file manager for **Windows 10/11** and **Linux (Wayland)**, made for people and AI agents. It is part of the **K · A · R · E · L · I · G · N · A · T · I · U · S** suite.

**Status:** early. The engine, the command line and the agent server work. The window comes next, see the [PRD](docs/PRD.md).

- **See it first:** `--dry-run` shows the exact steps.
- **Nothing is overwritten or deleted for good:** replaced and trashed files go to the system trash.
- **Undo:** every change is kept in a history and can be put back later, also after a restart.
- **Agents are guests:** they reach only the folders you share, and ask before they change something.

## Use

```sh
nabu list ~/Downloads
nabu move *.jpg ~/Pictures/2026/       # creates the folder when it is missing
nabu copy report.pdf ~/Documents --conflict keep-both
nabu trash old-folder
nabu history
nabu undo
```

When a name is taken, Nabu stops. `--conflict skip`, `keep-both` or `replace` changes that.

Scripts can run many changes as one batch:

```sh
nabu apply plan.json --dry-run
nabu apply plan.json
```

```json
{
  "title": "Sort photos by year",
  "on_conflict": "keep_both",
  "ops": [
    { "op": "move", "from": "/home/k/in/a.jpg", "to": "/home/k/Photos/2026/a.jpg" },
    { "op": "trash", "path": "/home/k/in/old" }
  ]
}
```

## AI agents

`nabu --mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server. Share a folder:

```sh
nabu share ~/Downloads
```

Then add Nabu to the MCP settings of your agent app:

```json
{ "mcpServers": { "nabu": { "command": "nabu", "args": ["--mcp"] } } }
```

Then ask for something like "sort my downloads by type" or "which files take the most space?".

| Level | Agents can |
| :--- | :--- |
| `--level read` | Look only |
| `--level ask` (default) | Look, and propose changes that wait for your approval |
| `--level auto` | Look, and make changes at once. You can undo them |

- **Approving:** the agent app shows the question, or you run `nabu approve` in a terminal to see every step. Nothing but the steps shown happens.
- **Private:** hidden files, `.env`, keys and password stores in shared folders stay invisible, and links do not lead out.
- **Afterwards:** `nabu history` shows what each agent did, `nabu undo` puts it back, and `nabu unshare` ends the access.
- What an agent reads goes to the company that runs its AI model. An agent that also has a shell can go around Nabu.

| Tool | What it does |
| :--- | :--- |
| `list` | What is in a folder, or which folders are shared |
| `search` | Finds files by name, type, size, date or text |
| `read` | Part of a text file, or a small preview of a picture |
| `disk_usage` | What takes the space in a folder |
| `find_duplicates` | Files with the same content |
| `propose_changes` | Moves, copies, trashes and creates folders as one batch |
| `check_proposal` | Whether you approved |
| `undo` | Puts back a batch that an agent made |

Scripts can call them too: `nabu --tool` lists them, and `nabu --tool disk_usage '{"path": "/home/k/Downloads"}'` runs one.

## Speed

![Time for eight file jobs in Nabu, iNiR Files, Nautilus and cp, mv and ls](docs/benchmark.svg)

How this was measured: [docs/BENCHMARK.md](docs/BENCHMARK.md).

## Development

Needs Rust 1.89 or newer. No C compiler or system libraries are required on Linux beyond the usual linker.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Release build for Linux, with the C library included:

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release -p nabu-app --target x86_64-unknown-linux-gnu
```

| Crate | Contents |
| :--- | :--- |
| `nabu-engine` | Plans, disk changes, trash, history, undo |
| `nabu-agent` | Shared folders, approvals, agent tools, MCP |
| `nabu-app` | The `nabu` program |

## License

[MIT](LICENSE)
