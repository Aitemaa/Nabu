# Nabu Files

**Nabu Files** (`nabu`) is a native file manager for **Windows 10/11** and **Linux (Wayland)**, made for people and AI agents. It is part of the **K · A · R · E · L · I · G · N · A · T · I · U · S** suite.

![The window of Nabu Files](docs/window.png)

**Status:** early. The window, the command line and the agent server work. Plans and known gaps are in the [PRD](docs/PRD.md).

- **See it first:** `--dry-run` shows the exact steps.
- **Nothing is overwritten or deleted for good:** replaced and trashed files go to the system trash.
- **Undo:** every change is kept in a history and can be put back later, also after a restart.
- **Agents are guests:** they reach only the folders you share, and ask before they change something.

## Window

```sh
nabu                          # your home folder
nabu ~/Downloads              # a file opens its folder, with the file selected
nabu open Downloads           # the same, for paths without a slash
```

Just type to filter the folder. Tabs, two folders next to each other, a grid with pictures, copy and paste or drag to other apps, and renaming many files at once are all there.

| Key | What it does |
| :--- | :--- |
| Type, `Ctrl+F` | Filter this folder, search below it |
| `Enter`, `Backspace` | Open, folder above |
| `F2`, `Delete`, `Ctrl+Shift+N` | Rename, move to trash, new folder |
| `Ctrl+Z` | Undo the last change |
| `F3`, `Ctrl+T` | Two folders, new tab |
| `Ctrl+1`, `Ctrl+2`, `Ctrl+H` | List, grid, hidden files |
| `F1` | All keys |

**Proposals** shows what agents want to change. Leave out single steps, then apply the rest. **History** shows every batch, who made it, and puts it back.

## Install

Download it from the [latest release](https://github.com/Aitemaa/Nabu/releases/latest):

- **Windows:** `nabu-<version>-windows-x64-setup.exe` installs for your user, without an administrator, and adds the `nabu` command to PATH. The zip runs without installing. The files are not signed with a Windows certificate, so SmartScreen may warn: choose **More info**, then **Run anyway**.
- **Linux:** unpack `nabu-<version>-linux-x64.tar.gz` and run `./packaging/linux/install.sh`. It puts the program, the menu entry and the icon in your home folder. Any distribution works, and the window needs Wayland.

In a copy of this repository, the same script builds Nabu first. Arch has [packaging/arch/PKGBUILD](packaging/arch/PKGBUILD).

## Command line

```sh
nabu list ~/Downloads
nabu move *.jpg ~/Pictures/2026/       # creates the folder when it is missing
nabu copy report.pdf ~/Documents --conflict keep-both
nabu trash old-folder
nabu history
nabu undo
```

When a name is taken, Nabu stops. `--conflict skip`, `keep-both`, `replace` or `merge` (folders) changes that.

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

- **Approving:** the agent app shows the question, or you decide under Proposals in the window or with `nabu approve` in a terminal, where you see every step. Nothing but the steps shown happens.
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
| `get_selection` | What you have open and selected in the window, when that folder is shared |

Scripts can call them too: `nabu --tool` lists them, and `nabu --tool disk_usage '{"path": "/home/k/Downloads"}'` runs one.

## Speed

On Windows:

![Time for eight file jobs in Nabu, File Explorer and the command line](docs/benchmark-windows.svg)

On Linux:

![Time for eight file jobs in Nabu, iNiR Files, Nautilus and cp, mv and ls](docs/benchmark.svg)

How this was measured: [docs/BENCHMARK.md](docs/BENCHMARK.md).

## Development

Needs Rust 1.89 or newer. No C compiler or system libraries are required on Linux beyond the usual linker.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

`scripts/test-window.sh` opens the real window on a screenless desktop and uses it with keys, mouse and clipboard.

Release build for Linux, with the C library included:

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release -p nabu-app --target x86_64-unknown-linux-gnu
```

To release a version, set it in `Cargo.toml` and `packaging/arch/PKGBUILD`, run `scripts/licenses.py` if a dependency changed, and push the tag `v<version>`. The [release workflow](.github/workflows/release.yml) builds, installs and publishes it.

| Crate | Contents |
| :--- | :--- |
| `nabu-engine` | Plans, disk changes, trash, history, undo |
| `nabu-agent` | Shared folders, approvals, agent tools, MCP |
| `nabu-ui` | What the window shows and how it reacts |
| `nabu-app` | The `nabu` program: command line, window on Wayland and Windows |

## License

[MIT](LICENSE). The Archivo fonts in the window are under the [SIL Open Font License](assets/fonts/OFL.txt). What Nabu includes from others is in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
