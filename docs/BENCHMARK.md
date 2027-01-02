# Benchmark

Nabu against the file manager and the command line of each system, on [Windows](#windows) and [Linux](#linux).

## Windows

![Time for eight file jobs in Nabu, File Explorer and the command line](benchmark-windows.svg)

<!-- windows -->
| Job | Nabu | Nabu, running | File Explorer | Command line |
| :--- | ---: | ---: | ---: | ---: |
| Show a window, folder of 10,000 files | **50 ms** | not measured | 612 ms | no window |
| List a folder of 10,000 files | **46 ms** | not measured | not measured | 62 ms |
| Copy a folder of 5,000 small files | **1.1 s** | not measured | 10.6 s | 2.6 s |
| Move a folder of 5,000 small files to another drive | 7.0 s | not measured | 17.1 s | **2.8 s** |
| Copy a 1 GiB file, same drive | 258 ms | **223 ms** | 235 ms | 249 ms |
| Copy a 1 GiB file to another drive | 256 ms | **222 ms** | 234 ms | 247 ms |
| Move 5,000 files | **1.2 s** | not measured | 6.6 s | 1.3 s |
| Undo that move | **1.8 s** | not measured | not measured | no undo |
| Trash 5,000 files | **3.4 s** | not measured | 9.7 s | no trash |
| Undo trash of 5,000 files | **2.2 s** | not measured | not measured | no undo |
| Most memory used | 15 MB | not measured | not measured | 9 MB |

Medians of 5 rounds on 2027-01-02, but 15 for the 1 GiB copies, 3 for the folder that goes to another drive, and 1 for trashing 5,000 files. AMD Ryzen 5 7500F 6-Core Processor, Microsoft Windows 11 Pro 10.0.26300, NTFS, with Defender on and a hard disk as the other drive. nabu 0.1.1.
<!-- /windows -->

- **Nabu** is started for every job, and that time is included: about 35 ms. Its history for undo is on, like always.
- **Nabu, running** is the same copy by a Nabu that is running already, like in its window.
- **File Explorer** is the part of Windows that Explorer copies, moves and trashes with. It is running already, so its start is not included.
- **Command line** is `robocopy` for folders, and `copy`, `move` and `dir` for the rest.

A 1 GiB copy mostly shows how fast the memory is, because Windows stores the file on the drive later. When Nabu moves something to another drive, it waits until everything is stored before it removes the originals. `robocopy` does not.

Everything happens in the temporary folder and, if there is one, on a second drive. The test files are taken out of the Recycle Bin again, and nothing else in it is touched. In Windows PowerShell, after `cargo build --release -p nabu-app`:

```powershell
bench\windows\bench.ps1 windows.json 5 -Nabu target\release\nabu.exe    # about 10 minutes
```

## Linux

![Time for eight file jobs in Nabu, iNiR Files, Nautilus and cp, mv and ls](benchmark.svg)

<!-- linux -->
| Job | Nabu | iNiR Files | Nautilus | cp / mv |
| :--- | ---: | ---: | ---: | ---: |
| List a folder of 10,000 files | **16.6 ms** | 47 ms | not measured | 62 ms |
| Copy a folder of 5,000 small files | **151 ms** | 278 ms | 432 ms | 169 ms |
| Copy a 1 GiB file, same drive | 2.5 ms | **1.6 ms** | 11.8 ms | 2.5 ms |
| Copy a 1 GiB file to another drive | **395 ms** | 490 ms | 542 ms | 426 ms |
| Move 5,000 files | 175 ms | 189 ms | 13.8 s | **165 ms** |
| Undo that move | **152 ms** | 173 ms | 14.0 s | no undo |
| Trash 5,000 files | **298 ms** | 868 ms | 5.2 s | no trash |
| Undo that trash | **260 ms** | 1.5 s | 10.0 s | no undo |
| Most memory used | 7 MB | 85 MB | 65 MB | 6 MB |

Medians of 5 rounds (3 for Nautilus) on 2027-01-01. 12th Gen Intel(R) Core(TM) i7-1270P, Linux 7.3.3-1-cachyos, btrfs, and tmpfs as the other drive. nabu 0.1.0, cp (GNU coreutils) 9.12, GNOME nautilus 51.2.
<!-- /linux -->

- **Nabu** is started for every job, and that time is included. Its history for undo is on, like always.
- **iNiR Files** is the file service of the iNiR desktop shell. It is running already, so its start is not included.
- **Nautilus** is asked over D-Bus, without a window to draw.
- **cp, mv and ls** do the least that is possible: no undo, no trash and no preview.

The programs take turns in a different order each round, and waiting writes are stored before every job. The files are counted after each job and their contents are compared in the first round.

On btrfs, a copy on the same drive shares its data with the original, which is why 1 GiB takes only milliseconds. The other drive is memory, so the speed of a second disk does not play a role.

Everything happens in a throwaway home folder inside `target`, away from your files and trash. It needs about 3 GB there and 1 GB in `/tmp`, `dbus-run-session` and Python. Programs that are not installed are skipped. Nautilus also needs `gtk4-broadwayd` and PyGObject.

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release -p nabu-app --target x86_64-unknown-linux-gnu
bench/linux/run.sh result.json 5 nabu inir coreutils    # about a minute
bench/linux/run.sh result.json 3 nautilus               # about three minutes
```

`bench/report.py bench/results/linux.json` draws the chart and the table on this page, and so does `windows.json`.
