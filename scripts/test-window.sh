#!/usr/bin/env bash
# Opens the real window on a screenless desktop and uses it: test-window.sh <nabu> <mouse> <pictures>
# <mouse> is the example of that name in nabu-app.
# Needs sway, grim, wtype, wl-clipboard and jq, and an empty $HOME, because it changes files there.
set -euo pipefail
export LC_ALL=C.UTF-8

nabu="$(realpath "$1")"
mouse="$(realpath "$2")"
mkdir -p "$3"
pictures="$(realpath "$3")"

die() {
    echo "FAILED: $1" >&2
    picture failed || true
    exit 1
}

picture() {
    settle
    grim -t png "$pictures/$1.png"
}

wait_for() {
    local what="$1"
    shift
    for _ in $(seq 300); do
        if "$@"; then return; fi
        sleep 0.02
    done
    die "waited for $what"
}

ticks() { awk '{print $14 + $15}' "/proc/$pid/stat" 2> /dev/null || echo 0; }

# Waits until the window has nothing left to do.
settle() {
    local before now quiet=0
    before="$(ticks)"
    for _ in $(seq 60); do
        sleep 0.05
        now="$(ticks)"
        quiet=$((now == before ? quiet + 1 : 0))
        before="$now"
        [ "$quiet" -lt 4 ] || return 0
    done
}

keys() {
    for key in "$@"; do wtype -s 10 -k "$key" -s 20; done
}
ctrl() { wtype -s 10 -M ctrl -k "$1" -m ctrl -s 20; }
ctrl_shift() { wtype -s 10 -M ctrl -M shift -k "$1" -m shift -m ctrl -s 20; }
say() { wtype -s 10 -d 5 "$1" -s 20; }

left=272
right=273
point() { echo "move $1 $2 1040 680" >&3; }
press() { echo "press $1" >&3; }
release() { echo "release $1" >&3; }
click() {
    point "$1" "$2"
    press "${3:-$left}"
    release "${3:-$left}"
}

is_shown() { swaymsg -t get_tree | jq -e '.. | select(.app_id? == "nabu" and .visible)' > /dev/null; }
is_gone() { ! kill -0 "$pid" 2> /dev/null; }
exists() { [ -e "$1" ]; }
missing() { [ ! -e "$1" ]; }
tool() { "$nabu" --tool "$@" 2> /dev/null; }
# The window writes down what it shows, which is what agents are told for shared folders.
shown() { jq -r "$1" "$HOME/.local/state/nabu/window.json" 2> /dev/null; }
shows() { [ "$(shown '.folder | sub(".*/"; "")')" = "$1" ]; }
chosen() { [ "$(shown '[.items[] | sub(".*/"; "")] | join(",")')" = "$1" ]; }

[ -z "$(ls -A "$HOME")" ] || { echo "$HOME is not empty" >&2; exit 1; }
mkdir -p "$HOME"/{Documents,Downloads,Pictures,Work/Archive,Many}
for name in "Annual report.txt" budget.csv notes.md "Café menu.txt" plan.pdf; do
    echo "$name" > "$HOME/Work/$name"
done
(cd "$HOME/Many" && seq -f 'file %05g.txt' 10000 | tr '\n' '\0' | xargs -0 touch)

XDG_RUNTIME_DIR="$(mktemp -d)"
chmod 700 "$XDG_RUNTIME_DIR"
export XDG_RUNTIME_DIR NABU_THEME=dark
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
cat > "$XDG_RUNTIME_DIR/config" << END
output HEADLESS-1 resolution 1040x680
default_border none
exec env > $XDG_RUNTIME_DIR/session
END
pid=$$
sway --unsupported-gpu -c "$XDG_RUNTIME_DIR/config" > "$XDG_RUNTIME_DIR/sway.log" 2>&1 &
trap 'kill %1 2> /dev/null || true' EXIT
wait_for "the desktop" test -s "$XDG_RUNTIME_DIR/session"
WAYLAND_DISPLAY="$(sed -n 's/^WAYLAND_DISPLAY=//p' "$XDG_RUNTIME_DIR/session")"
SWAYSOCK="$(sed -n 's/^SWAYSOCK=//p' "$XDG_RUNTIME_DIR/session")"
export WAYLAND_DISPLAY SWAYSOCK
mkfifo "$XDG_RUNTIME_DIR/mouse"
"$mouse" < "$XDG_RUNTIME_DIR/mouse" &
exec 3> "$XDG_RUNTIME_DIR/mouse"
"$nabu" share "$HOME/Work" > /dev/null

work="$HOME/Work"

echo "A file opens its folder, with the file selected"
"$nabu" open "$work/notes.md" &
pid=$!
wait_for "the window" is_shown
wait_for "the folder" shows Work
wait_for "the file" chosen notes.md
picture 1-open

echo "F2 renames, also with accents, and Ctrl+Z puts the old name back"
keys F2
say "café ñandú"
keys Return
wait_for "the new name" exists "$work/café ñandú.md"
wait_for "the selection to follow" chosen "café ñandú.md"
picture 2-renamed
ctrl z
wait_for "the old name" exists "$work/notes.md"

echo "Typing filters, and arrows, Enter and Backspace move around"
say arch
wait_for "only the folder" chosen Archive
picture 3-filter
keys Return
wait_for "the folder inside" shows Archive
keys BackSpace
wait_for "the folder above" shows Work

echo "Files are copied here and pasted there"
keys Escape Home Down
wait_for "the report" chosen "Annual report.txt"
ctrl c
copied="$(wl-paste -n -t text/uri-list | tr -d '\r')"
[ "$copied" = "file://$work/Annual%20report.txt" ] || die "other apps cannot paste the file"
keys Home Return
wait_for "the folder inside" shows Archive
ctrl v
wait_for "the copy" exists "$work/Archive/Annual report.txt"
ctrl v
wait_for "a question about the name" settle
picture 4-conflict
keys Escape

echo "Files that another app copied are pasted too"
printf 'file://%s/budget.csv\r\n' "$work" | wl-copy -t text/uri-list
ctrl v
wait_for "the file" exists "$work/Archive/budget.csv"
exists "$work/budget.csv" || die "a copied file was moved"

echo "New folders and the trash"
ctrl_shift n
say "New things"
keys Return
wait_for "the new folder" exists "$work/Archive/New things"
wait_for "the new folder to be selected" chosen "New things"
keys Delete
wait_for "the folder to be gone" missing "$work/Archive/New things"
exists "$HOME/.local/share/Trash/files/New things" || die "it is not in the trash"
picture 5-trashed

echo "The mouse drags files into a folder"
keys BackSpace
wait_for "the folder above" shows Work
settle
point 300 253
press $left
for step in 245 230 190 150 120 105 103; do
    point 320 "$step"
    sleep 0.02
done
picture 6-drag
release $left
wait_for "the file to move" exists "$work/Archive/plan.pdf"
missing "$work/plan.pdf" || die "the dragged file was copied"

echo "An agent proposes something, and only the kept steps happen"
plan='{"title": "Tidy up the work folder", "ops": [
    {"op": "move", "from": "W/notes.md", "to": "W/Archive/notes.md"},
    {"op": "trash", "path": "W/budget.csv"}]}'
id="$(tool propose_changes "${plan//W/$work}" | jq -r .id)"
click 75 279
picture 7-proposal
click 264 219
click 953 92
wait_for "the move" exists "$work/Archive/notes.md"
exists "$work/budget.csv" || die "a step that was left out happened"
status() { tool check_proposal "{\"id\": \"$id\"}"; }
was_told() { status | jq -e '.. | .left_out? // empty | length > 0' > /dev/null; }
wait_for "the agent to be told" was_told

echo "The history undoes a whole batch"
click 75 309
picture 8-history
keys Escape
wait_for "the folder again" shows Work
ctrl z
wait_for "the file to be back" exists "$work/notes.md"

echo "Pictures are shown as a grid, next to a second folder"
cp "$pictures"/[1-6]-*.png "$HOME/Pictures"
click 75 117
wait_for "the pictures" shows Pictures
ctrl 2
picture 9-grid
ctrl 1
keys F3
picture 10-split
keys F3

echo "Search looks below the folder"
click 75 27
wait_for "home" shows "$(basename "$HOME")"
ctrl f
say "report"
picture 11-search
keys Escape Escape

echo "A folder with 10,000 files, to the end and back"
ctrl l
say "$HOME/Many"
keys Return
wait_for "the big folder" shows Many
keys End
wait_for "the last file" chosen "file 10000.txt"
point 600 300
for _ in $(seq 20); do echo "wheel -3" >&3; done
picture 12-many
"$nabu" --tool get_selection > /dev/null 2>&1 && die "agents see a folder that is not shared"

echo "Keys and settings"
keys F1
picture 13-help
keys Escape
click 620 500 $right
picture 14-menu
keys Escape

echo "Nothing happens while nothing is asked"
settle
before="$(ticks)"
sleep 3
used=$(($(ticks) - before))
[ "$used" -eq 0 ] || die "used $used ticks of processor time while idle"
private="$(awk '/RssAnon/ {print $2}' "/proc/$pid/status")"
echo "idle, with $private KB of private memory"

echo "Ctrl+Q closes the window and leaves nothing running"
ctrl q
wait_for "the window to close" is_gone
wait "$pid" || die "Nabu ended with an error"

echo "A folder that is gone is an error"
"$nabu" open "$HOME/nowhere" 2> /dev/null && die "it opened a folder that is not there"
echo "All window checks passed."
