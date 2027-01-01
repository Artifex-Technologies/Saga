#!/bin/bash
# notes_a11y.sh: Saga for screen readers: its accessibility tree read over AT-SPI the way Orca finds it, in a sandbox on
# Yggdrasil's headless compositor. Run by hand from an Yggdrasil checkout with its compositor built, as tests/pen.sh is:
#
#   ../Saga/tests/a11y/notes_a11y.sh [--out DIR] [SAGA]
#
#   --out DIR      where the trees, a picture of each and Saga's log go (default: a new folder in /tmp)
#   SAGA           the program (default: this checkout's target/debug/saga)
#   $YGGDRASIL_COMPOSITOR   the compositor (default: target/debug/yggdrasil-compositor of the Yggdrasil checkout)
#
# As when Orca already runs, the accessibility bus says that a screen reader is there before Saga starts. Each part of the window
# is then opened by a reader's click and read: what it has is there by its name, and nothing in it is without one.
#
# The sandbox (bubblewrap) sees neither the running desktop nor its buses, the home folder, the network or a device, and draws
# without the graphics card. Needs bwrap, dbus-daemon, busctl, at-spi2-core, python-dbus and Mesa; the tree is read by
# Yggdrasil's tests/a11y/walk_atspi.py.
# Exit status: 0 passed, 1 failed, 2 something needed is missing.
set -uo pipefail

missing() { echo "notes_a11y.sh: $*" >&2; exit 2; }
if [ "${1:-}" != --inside ]; then
    app=$(cd "$(dirname "$0")/../.." && pwd) ygg=$PWD out='' saga=''
    while [ $# -gt 0 ]; do
        case $1 in
            --out) mkdir -p "$2" && out=$(cd "$2" && pwd); shift ;;
            -*) sed -n '2,20s/^# \{0,1\}//p' "$0"; exit 2 ;;
            *) saga=$(realpath "$1") ;;
        esac
        shift
    done
    saga=${saga:-$app/target/debug/saga} comp=$(realpath -m "${YGGDRASIL_COMPOSITOR:-$ygg/target/debug/yggdrasil-compositor}")
    [ -f "$ygg/tests/a11y/walk_atspi.py" ] || missing "no tests/a11y/walk_atspi.py here; run it from an Yggdrasil checkout"
    [ -x "$comp" ] || missing "no $comp; cargo build it first"
    [ -x "$saga" ] || missing "no $saga; cargo build first"
    for t in bwrap dbus-daemon busctl python3; do command -v "$t" > /dev/null || missing "needs $t"; done
    python3 -I -c 'import dbus' 2> /dev/null || missing "needs python-dbus"
    [ -f /usr/share/glvnd/egl_vendor.d/50_mesa.json ] || missing "needs Mesa's EGL"
    [ -n "$out" ] || out=$(mktemp -d /tmp/saga-a11y.XXXXXX)
    data=$ygg/tests/screenshots
    args=(--die-with-parent --new-session --unshare-all --hostname example-pc --clearenv --ro-bind / / --proc /proc --dev /dev
        --tmpfs /home --tmpfs /root --tmpfs /run --tmpfs /tmp --ro-bind "$ygg/tests/a11y" /run/ygg/a11y
        --ro-bind "$app/tests/a11y" /run/ygg/app --ro-bind "$saga" /run/ygg/saga --ro-bind "$comp" /run/ygg/compositor
        --bind "$out" /run/ygg/out --ro-bind "$data/etc/hostname" /etc/hostname --ro-bind "$data/etc/passwd" /etc/passwd
        --ro-bind "$data/etc/group" /etc/group)
    for d in /var/tmp /media /mnt /srv /var/lib/AccountsService /sys/class/input /sys/class/power_supply; do
        [ -d "$d" ] && args+=(--tmpfs "$d")
    done
    echo "trees and pictures in $out"
    exec bwrap "${args[@]}" --setenv PATH /usr/bin /usr/bin/bash /run/ygg/app/notes_a11y.sh --inside
fi

# ------------------------------------------------------------------ the inside: the buses, the compositor and Saga
OUT=/run/ygg/out work=/tmp/a11y
export HOME=/home/example USER=example LOGNAME=example LANG=C.UTF-8 XDG_RUNTIME_DIR=$work/run XDG_CURRENT_DESKTOP=Yggdrasil
export XDG_SESSION_TYPE=wayland LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe WGPU_BACKEND=gl GSETTINGS_BACKEND=memory
export __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json YGGDRASIL_COMPOSITOR_XWAYLAND=0
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$work/no-system-bus DBUS_SESSION_BUS_ADDRESS=unix:path=$work/bus
notes=$HOME/Documents/Notes
mkdir -p "$notes/Travel" "$work/run" && chmod 0700 "$work/run"
ulimit -c 0
printf '# Coast in May\n\nTwo nights by the sea.\n\n- [x] book the room\n- [ ] the early train\n\n```sh\necho tide\n```\n' > "$notes/Travel/Coast.md"
printf 'milk\nflour\n' > "$notes/Shopping.txt"

pids=()
trap 'kill "${pids[@]}" 2>/dev/null; wait 2>/dev/null' EXIT
pause() { read -rt "$1" <> <(:) || true; }
die() { echo "notes_a11y.sh: $*"; exit 1; }
# until_ COMMAND...: waits until COMMAND is true, a minute at most (a busy computer is slow, not wrong)
until_() {
    local end=$((SECONDS + 60))
    until "$@" > /dev/null 2>&1; do [ $SECONDS -lt $end ] || return 1; pause 0.1; done
}
libexec() { local d; for d in /usr/lib /usr/libexec /usr/lib/at-spi2-core; do [ -x "$d/$1" ] && { echo "$d/$1"; return; }; done; }
launcher=$(libexec at-spi-bus-launcher) registry=$(libexec at-spi2-registryd)
[ -n "$launcher" ] && [ -n "$registry" ] || missing "needs at-spi2-core (at-spi-bus-launcher, at-spi2-registryd)"

cat > $work/bus.conf << EOC
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>$DBUS_SESSION_BUS_ADDRESS</listen>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>
EOC
dbus-daemon --config-file=$work/bus.conf --nofork > /dev/null 2>&1 &
pids+=($!)
until_ test -S $work/bus || die "the session bus did not start"
bus() { busctl --address="$DBUS_SESSION_BUS_ADDRESS" "$@"; }
# the accessibility bus, as a desktop session has it: the launcher starts it, the registry is where screen readers begin
ATSPI_DBUS_IMPLEMENTATION=dbus-daemon "$launcher" --launch-immediately > $work/launcher.log 2>&1 &
pids+=($!)
until_ bus status org.a11y.Bus || die "no accessibility bus: $(cat $work/launcher.log)"
AT_SPI_BUS_ADDRESS=$(bus call org.a11y.Bus /org/a11y/bus org.a11y.Bus GetAddress | sed -n 's/^s "\(.*\)"$/\1/p')
export AT_SPI_BUS_ADDRESS
"$registry" > $work/registry.log 2>&1 &
pids+=($!)
until_ busctl --address="$AT_SPI_BUS_ADDRESS" status org.a11y.atspi.Registry || die "the registry did not start: $(cat $work/registry.log)"

/run/ygg/compositor --headless --size 1280x860 > $work/compositor.log 2>&1 &
pids+=($!)
said() { sed -n "s/^$1=//p" $work/compositor.log | head -n 1; }
until_ grep -q '^YGGDRASIL_COMPOSITOR_CTL=' $work/compositor.log || die "the compositor did not start: $(tail -n 5 $work/compositor.log)"
WAYLAND_DISPLAY=$(said WAYLAND_DISPLAY) ctl_sock=$(said YGGDRASIL_COMPOSITOR_CTL)
export WAYLAND_DISPLAY
ctl() { /run/ygg/compositor ctl --socket "$ctl_sock" "$@"; }

# a screen reader is running: accessibility is on before Saga starts
bus set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true
/run/ygg/saga > "$OUT/saga.log" 2>&1 &
saga_pid=$!
pids+=($!)
windows() { [ "$(ctl clients | wc -l)" = 1 ]; }
until_ windows || die "Saga's window did not show: $(tail -n 20 "$OUT/saga.log")"
ctl place "$(ctl clients | cut -f 1)" 0 0 1280 860

fails=0 n=0 tree=''
check() { # check WHAT COMMAND...: "ok" when the command succeeds, else "FAIL"
    local what=$1
    shift
    if "$@"; then echo "ok    $what"; else echo "FAIL  $what"; fails=$((fails + 1)); fi
}
walk() { python3 -I /run/ygg/a11y/walk_atspi.py saga "$@" 2>> $work/walk.log; }
# what a reader can act on, or type in, without a name (a scroll bar's is empty everywhere)
named() {
    ! grep -E '^ *(entry|password text|combo box|slider) ""' "$tree" &&
        ! grep -E '^ *[a-z0-9 ]+ ""( - .*)?( \[[a-z,]+\])?( value=[^ ]+ range=[^ ]+)? actions=' "$tree" | grep -v '^ *scroll bar '
}
holds() { walk --states > "$tree" && grep -qxE "$(pattern "$1")" "$tree"; }
# pattern "button NAME": the line of walk_atspi.py for a button (or a switch) of that name that can be clicked; "on NAME": for one
# that is pressed or checked; "label NAME", "entry NAME", ...: for a node of that role. A NAME is a grep -E pattern
pattern() {
    local tail='( - .*)?( \[[a-z,]+\])?( value=.*)?( actions=.*)?'
    case $1 in
        "button "*) echo " *(toggle button|button|check box|radio button) \"${1#* }\"( - .*)?( \[(pressed|checked|selected)\])? actions=click" ;;
        "on "*) echo " *(toggle button|check box|radio button) \"${1#* }\"( - .*)? \[(pressed|checked)\] actions=click" ;;
        *) echo " *${1%% *} \"${1#* }\"$tail" ;;
    esac
}
# part WHAT NODE...: reads the window until it has the first NODE, then looks for the others, and for anything without a name
part() {
    local what=$1 node
    shift
    n=$((n + 1)) tree=$OUT/$(printf '%02d' $n)-${what//[^A-Za-z0-9]/-}.txt
    until_ holds "$1" || true
    ctl screenshot HEADLESS-1 "${tree%.txt}.png" > /dev/null 2>&1
    echo "$what"
    for node in "$@"; do check "  $node" grep -qxE "$(pattern "$node")" "$tree"; done
    check "  nothing without a name" named
}
# lacks NAME...: the part read last has no node of these names
lacks() {
    local name
    for name in "$@"; do check "  no $name" eval "! grep -qE '\"$name\"' '$tree'"; done
}
# press NAME: a reader's click
press() { until_ walk --press "$1" || { echo "FAIL  a reader's click on $1"; fails=$((fails + 1)); }; }
# menu NAME ENTRY: an entry of a menu
menu() { press "$1"; press "$2"; }

# ------------------------------------------------------------------ the window, part by part
part "the first start" "label Ln 1, Col 1" "frame Untitled - Notes" "button File" "button Edit" "button View" "button New tab" \
    "button Untitled" "button Close Untitled" "entry Text of Untitled" "label 0 characters" "button Minimize" "button Maximize" \
    "button Close" "on Hide sidebar" "entry Search notes" "button New note" "button New folder" "button Folder Notes"

press "Folder Travel"
part "a folder's notes" "button Coast, .*"
press "$(grep -oE '"Coast, [^"]*"' "$tree" | tr -d '"')"
part "a formatted page" "on Formatted" "frame Coast.md - Notes" "button Source" "button Both views" "button Draw" "button Copy" \
    "button Coast.md" "button Close Coast.md" "label Two nights by the sea."
press "Edit"
part "the Edit menu on a page" "button Select all Ctrl\+A" "button Find Ctrl\+F" "button Replace Ctrl\+H"
lacks "Undo Ctrl\+Z" "Cut Ctrl\+X" "Copy Ctrl\+C" "Paste Ctrl\+V"
press "Select all Ctrl+A"; press "Edit"
part "the Edit menu with the page selected" "button Copy Ctrl\+C" "button Select all Ctrl\+A"
press "Copy Ctrl+C"

press "Draw"
part "the drawing tools" "on Draw" "on Pen" "button Eraser" "button Lasso" "button Ruler" "button Picture…" "on Colour: Ink" "button Colour: Red"
press "Edit"
part "the Edit menu while drawing" "button Paste picture Ctrl\+V"
lacks "Cut Ctrl\+X" "Copy Ctrl\+C" "Select all Ctrl\+A"
press "Edit"
press "Draw"

press "Both views"
part "both views" "on Both views" "entry Text of Coast.md" "label Two nights by the sea."
press "Source"
part "the source" "on Source" "entry Text of Coast.md" "label [0-9]+ characters"
press "Edit"
part "the Edit menu" "button Undo Ctrl\+Z" "button Cut Ctrl\+X" "button Copy Ctrl\+C" "button Paste Ctrl\+V" \
    "button Select all Ctrl\+A" "button Find Ctrl\+F" "button Find next F3" "button Find previous Shift\+F3" "button Replace Ctrl\+H"
# each of them as a reader clicks it, told by the characters the status bar counts
press "Select all Ctrl+A"
part "all of it selected" "label ([0-9]+) of \1 characters"
menu "Edit" "Cut Ctrl+X"
part "cut" "label 0 characters"
menu "Edit" "Undo Ctrl+Z"
part "undone" "label ([0-9]+ of )?1[0-9][0-9] characters"
menu "Edit" "Select all Ctrl+A"; menu "Edit" "Cut Ctrl+X"
part "cut again" "label 0 characters"
menu "Edit" "Paste Ctrl+V"
part "pasted" "label 1[0-9][0-9] characters"

press "File"
part "the File menu" "button New tab Ctrl\+N" "button Open… Ctrl\+O" "button Save Ctrl\+S" "button Save as… Ctrl\+Shift\+S" \
    "button Close tab Ctrl\+W" "button Close window Ctrl\+Shift\+W"
press "File"
press "View"
part "the View menu" "button Zoom in Ctrl\+Plus" "button Default zoom Ctrl\+0" "on Word wrap \(Alt\+Z\)" "button Monospace font" \
    "button Formatted Markdown \(Ctrl\+E\)" "button Both views \(Ctrl\+Shift\+E\)" "button Draw with finger"
press "View"

menu "Edit" "Replace Ctrl+H"
part "Find and Replace" "entry Find" "entry Replace with" "button Hide replace"
ctl key ctrl+h; ctl type the
part "with matches" "label 1 of [0-9]+" "button Previous match" "button Next match" "button Replace" "button Replace All"
ctl key Escape

# another program writes the note while the window stays in front: what is typed then does not go over it
echo "from elsewhere" > "$notes/Travel/Coast.md"
press "Text of Coast.md"; ctl type x
part "a note changed by another program" "button Keep mine" "button Reload" "button Coast.md, not saved"
check "  its file as the other program left it" grep -qx "from elsewhere" "$notes/Travel/Coast.md"
press "Reload"
part "read again" "label 15 characters"
ctl key ctrl+n; part "a new tab" "entry Text of Untitled"
ctl type "garage"; press "Close garage"
part "a tab closed by mistake" "button Undo" "label Tab closed: garage"
press "Undo"
part "back again" "button garage, not saved"
menu "View" "Open to the side Ctrl+\\"
part "side by side" "slider Divider between the tab groups" "button garage, not saved"

kill -0 "$saga_pid" 2> /dev/null; check "Saga still runs" test $? = 0
[ -s $work/walk.log ] && cp $work/walk.log "$OUT/walk.log"
[ $fails = 0 ] && { echo "notes_a11y.sh: passed"; exit 0; }
echo "notes_a11y.sh: $fails failed"
exit 1
