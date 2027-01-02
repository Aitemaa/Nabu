# Nabu Files: Product Requirements Document

| | |
|---|---|
| **Product** | Nabu Files (`nabu`), instant native file manager for people and AI agents |
| **Family** | The first **N** in **K · A · R · E · L · I · G · N · A · T · I · U · S** |
| **Owner** | Ignatius Karel |
| **Status** | Draft v0.1 |
| **Date** | 2027-01-01 |
| **Language** | 100% Rust |

---

## 1. Summary

**Nabu Files** (`nabu`) is a small, fast file manager for **Windows 10/11** and **Linux (Wayland)**. Every change is planned first, never overwrites anything, and can be undone. That makes it comfortable for people, and safe enough to let an AI agent tidy a folder.

**Nabu** is the Mesopotamian god of scribes, who keeps the Tablet of Destinies. Nabu Files keeps a record of every change it makes.

## 2. Problem

- File managers undo only some actions, and forget them when they close.
- An agent that organises files today runs `mv` and `rm`. Nobody sees the result before it happens, and mistakes are final.
- Agents cannot see what you have open or selected, so you have to type paths for them.

## 3. Goals and Non-Goals

### Goals

1. **See it first.** A plan shows its exact steps before anything changes, and applying it never does something else.
2. **Nothing is lost.** No silent overwrite and no permanent delete. Every batch can be undone, also after a restart.
3. **Agents are guests.** They reach only the folders you share, and ask before they change something.
4. **Same feel as the suite.** Shared palette, Archivo, one red accent, instant start, nothing left running after close.

### Non-Goals (v1)

- Replacing Explorer. Nabu runs next to it, because Windows has no supported way to replace it.
- Cloud drives, network shares and archives as folders.
- An index of the whole disk.
- A built-in chat or AI model. You connect the agent you already use.
- Accounts, telemetry, ads.

## 4. Performance & Footprint Budgets

| Metric | Target | CI hard cap |
| :--- | :--- | :--- |
| `nabu` release binary | ≤ 4 MiB | ≤ 5 MiB |
| Private RAM, one folder open | ≤ 20 MB | none |
| Cold start to first usable frame | ≤ 50 ms | none |
| Folder with 10,000 items, first rows on screen | ≤ 100 ms | none |
| Idle CPU, processes after close | 0.0%, 0 | 0% |

## 5. Changes

### 5.1 Plans

A plan is a title, a choice for taken names, and a list of operations:

```json
{
  "title": "Sort photos by year",
  "on_conflict": "stop",
  "ops": [
    { "op": "move", "from": "/home/k/in/a.jpg", "to": "/home/k/Photos/2026/a.jpg" },
    { "op": "copy", "from": "/home/k/b.txt", "to": "/home/k/c.txt" },
    { "op": "mkdir", "path": "/home/k/new" },
    { "op": "trash", "path": "/home/k/old" }
  ]
}
```

Preparing a plan turns it into exact steps without changing the disk:

- Each operation sees the result of the ones before it, so swaps and chains work.
- Missing parent folders become their own steps.
- Links in parent folders are resolved, so the steps show the real location.
- `on_conflict` is `stop`, `skip`, `keep_both` (adds a number), `replace` (moves the old item to the trash as its own step) or `merge` (puts two folders together, where files with the same name get a number).
- One problem anywhere stops the whole plan before it starts.

Refused: full paths missing, `..`, a folder into itself, names the system does not allow, copying devices and pipes, and moving or trashing the home folder, system folders, the trash or Nabu's own history.

### 5.2 Applying

- Steps run in order and stop at the first failure. Finished steps stay and can be undone.
- If a new name was taken after the preview, the step fails instead of overwriting.
- Copies are made under a temporary name next to the target and appear only when complete. A copy is refused if the original changed meanwhile. Empty stretches in sparse files stay empty.
- A move to another drive copies, checks, and only then removes the original.

### 5.3 Undo

- Each batch has a file in the history with who made it, the planned steps, and each step as soon as it is done.
- The history survives Nabu being stopped or killed at any moment. It is written through to the drive at least once a second and right after the batch, so a power failure can lose the undo records of about the last second.
- Undo goes backwards. It never overwrites: what changed since stays as it is and is listed, and undo can be repeated later.
- Undoing a copy moves the copy to the trash. An edited copy is kept.
- After a crash, a step that was under way is checked on the disk. If the result is unclear, Nabu says so instead of guessing.

### 5.4 Trash

- **Linux:** the freedesktop.org trash, shared with other file managers, including the one on each drive.
- **Windows:** the Recycle Bin. Drives without one are refused, never deleted from for good. Nabu puts items in the bin itself, because the shell takes long for each one. The shell still does it when the bin does not exist yet, for files that are only in the cloud, and when moving the item fails.

## 6. Agents

`nabu --mcp` is a Model Context Protocol server over standard input and output. `nabu --tool <name> <json>` runs the same tools from scripts, as in Enki.

| Tool | What it does |
| :--- | :--- |
| `list` | What is in a folder |
| `search` | Finds files by name, type, size, date or text |
| `read` | Part of a text file, or a small preview of a picture |
| `disk_usage` | What takes the space in a folder |
| `find_duplicates` | Files with the same content |
| `propose_changes` | Prepares a plan, and applies it after approval |
| `check_proposal` | Whether the user approved a plan that was waiting |
| `undo` | Puts back a batch an agent made, with the same approval as a change |
| `get_selection` | The folder and items open in the window, when the folder is shared |

It speaks the revision of 2026-07-28, which has no handshake, and the older ones from 2024-11-05 on.

### 6.1 Permission

No folder is shared at first. The user shares folders in the window or with `nabu share`, each with a level:

| Level | Agents can |
| :--- | :--- |
| Read | Look only |
| Ask (default) | Look, and propose changes that wait for approval |
| Auto | Look, and apply changes that can be undone |

- The closest shared folder decides. A plan that touches several gets the strictest level of them, and copying from a folder needs only Read.
- The question goes through the agent app when it can ask, otherwise the proposal waits in the window and for `nabu approve` in a terminal. Without a terminal that command refuses.
- Apps may show only the first lines of a question. The first one therefore has the totals, trashing first, and the place. Plans that are too long to list even by folder can only be approved in the window or a terminal.
- Approval covers the exact steps, and nothing else. In the window, steps can be left out, together with those that need them. The agent is told which. If the files changed so that the steps would differ, nothing happens.
- A proposal is forgotten after a day, and 20 can wait at once.
- A link is followed only to places that are shared. Writing through a link that the same plan moves is refused.
- A shared folder itself cannot be moved or trashed by agents, and neither can Nabu's own folders.
- Agents cannot change what is shared.
- Hidden files, `.env`, key files and password stores are left out. A hidden folder can be shared by itself, but keys in it still stay out.

### 6.2 Limits to be open about

- These rules cover what goes through Nabu. An agent that also has a shell can go around them.
- Nabu trusts the agent app to show the question to the user and not to answer it by itself.
- What an agent reads goes to its AI provider. `nabu share` says so.
- File names and contents can carry instructions meant for the agent. Nabu tells the agent that they are data, and shows the user names with control and direction characters replaced, but the real protection is that changes wait for approval.

## 7. Window

- Tabs, split view, list and grid, sidebar with places and drives, and path bar.
- Typing filters the folder. `Ctrl+F` searches below it.
- Copy, cut, paste and drag, also with other apps. Progress, conflicts, batch rename with preview, and undo.
- **Plans:** a proposed plan opens as a list of old and new locations grouped by folder, with **Apply** and **Dismiss**. Single steps can be left out.
- **History:** every batch, who made it, and **Undo**.
- `nabu` opens it, and `nabu <path>` or `nabu open <path>` opens it there. A file opens its folder with the file selected.
- What is open and selected is written down for `get_selection`, and removed when the window closes.
- `nabu` is one program for the window, the command line and agents. On Windows it leaves its console when it opens the window.
- Pictures open in Iris and text in Klio when installed, otherwise in the system's app.

## 8. Architecture

| Crate | Contents | State |
| :--- | :--- | :--- |
| `nabu-engine` | Plans, disk changes, trash, history, listing | Built |
| `nabu-agent` | Tools, permissions, approvals, MCP | Built |
| `nabu-ui` | What the window shows and how it reacts, drawn with `tiny-skia` and `ab_glyph` | Built |
| `nabu-app` | `nabu`: command line, MCP server, and the window on Wayland and Win32 | Built |

- No `cc`, `cmake`, `pkg-config`, web view, `winit` or `wgpu`, checked in CI. No async runtime.
- Release builds include the C library, so `nabu` starts faster and runs on any Linux distribution.
- The window never waits for the disk. Listing, previews and changes run on their own threads.

| | Windows | Linux |
| :--- | :--- | :--- |
| History | `%LOCALAPPDATA%\nabu\history\` | `$XDG_STATE_HOME/nabu/history/` |
| Proposals | `%LOCALAPPDATA%\nabu\proposals\` | `$XDG_STATE_HOME/nabu/proposals/` |
| Open folder and selection | `%LOCALAPPDATA%\nabu\window.json` | `$XDG_STATE_HOME/nabu/window.json` |
| Settings and shared folders | `%APPDATA%\nabu\` | `$XDG_CONFIG_HOME/nabu/` |

## 9. Milestones

### M1: Engine and command line
- Plans, changes, trash, history, undo, and the `nabu` commands.
- **Done when** the tests pass on Windows and Linux, including moves between drives, cancelled copies, a crash during a batch, and a name taken after the preview.

### M2: Agents
- The tools in §6 except `get_selection`, shared folders, approval in the terminal, `--mcp` and `--tool`.
- **Done when** an agent app can sort a shared folder after approval, cannot see anything outside it, also through links, and the batch can be undone.

### M3: Window
- §7, with approvals in the window.
- **Done when** §4 is met and everything works by keyboard alone.

### M4: v0.1 release
- Installer, tarball, `PKGBUILD`, brand assets, README with measurements, entry in Stoa's catalog.

## 10. Known Gaps

- On Linux, extended attributes and hard links between copied files are not kept.
- The history grows without a limit, and trashed items can be emptied elsewhere. Undo then says they are gone.
- On Windows, paths over 259 characters cannot go to the Recycle Bin and are refused.
- On Windows, Nabu does not look at the size limit of the Recycle Bin or at the setting to delete files at once, because it never deletes for good. When the bin is over its limit, Windows can remove the oldest items the next time something is deleted in File Explorer.
- Previews are made from JPEG, PNG and WebP only.
- Secrets are recognised by their names, so a key in a file called `notes.txt` is not.
- If Nabu is killed during a copy, a hidden `.nabu-*.part` file can stay behind.
- The window has no redo, no selecting by dragging a frame, no permanent delete and no emptying of the trash. Trashed items are put back with undo only.
- Drives that are not mounted are not shown on Linux.
- Text is drawn without shaping, so Arabic, Hindi and similar scripts look wrong, and emoji have one colour. Input methods for Chinese, Japanese and Korean do not work on Linux yet.
- The window needs Wayland. There is no X11 version.
- Before Windows 11 24H2, a console can flash up when the window is opened from the Start menu.
- On Windows, files dragged in from another app do not light up the folder under them before they are dropped.
