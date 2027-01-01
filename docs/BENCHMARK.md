# Benchmark on Linux

![Time for eight file jobs in Nabu, iNiR Files, Nautilus and cp, mv and ls](benchmark.svg)

<!-- results -->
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
<!-- /results -->

## What is measured

- **Nabu** is started for every job, and that time is included. Its history for undo is on, like always.
- **iNiR Files** is the file service of the iNiR desktop shell. It is running already, so its start is not included.
- **Nautilus** is asked over D-Bus, without a window to draw.
- **cp, mv and ls** do the least that is possible: no undo, no trash and no preview.

The programs take turns in a different order each round, and waiting writes are stored before every job. The files are counted after each job and their contents are compared in the first round.

On btrfs, a copy on the same drive shares its data with the original, which is why 1 GiB takes only milliseconds. The other drive is memory, so the speed of a second disk does not play a role.

## Run it yourself

Everything happens in a throwaway home folder inside `target`, away from your files and trash. It needs about 3 GB there and 1 GB in `/tmp`, `dbus-run-session` and Python. Programs that are not installed are skipped. Nautilus also needs `gtk4-broadwayd` and PyGObject.

```sh
RUSTFLAGS="-C target-feature=+crt-static" cargo build --release -p nabu-app --target x86_64-unknown-linux-gnu
bench/linux/run.sh result.json 5 nabu inir coreutils    # about a minute
bench/linux/run.sh result.json 3 nautilus               # about three minutes
```

`bench/report.py bench/results/linux.json` draws the chart and the table on this page.

There are no numbers for Windows yet.
