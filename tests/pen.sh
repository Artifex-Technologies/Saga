#!/bin/bash
# pen.sh: Saga drawn on with a pen, in a sandbox on Yggdrasil's headless compositor, whose virtual pen has pressure, tilt, an
# eraser end and buttons. Each case looks at the picture on the screen and at the .mtzy that was saved. Run by hand from an
# Yggdrasil checkout with its programs built, as its scripts/screenshots.sh is:
#
#   ../Saga/tests/pen.sh [--out DIR] [--only REGEX] [SAGA]
#
#   --out DIR      where the pictures and the notes go (default: a new folder in /tmp)
#   --only REGEX   only the cases whose name matches
#   SAGA           the program (default: this checkout's target/debug/saga)
#
# The sandbox (bubblewrap) sees neither the running desktop nor its buses, the home folder, the network or a device, and draws
# without the graphics card. Needs bwrap, dbus-daemon and python3 with Pillow.
set -uo pipefail

if [ "${1:-}" != --inside ]; then
    app=$(cd "$(dirname "$0")/.." && pwd) ygg=$PWD out='' only='' saga=''
    while [ $# -gt 0 ]; do
        case $1 in
            --out) mkdir -p "$2" && out=$(cd "$2" && pwd); shift ;;
            --only) only=$2; shift ;;
            -*) sed -n '2,13s/^# \{0,1\}//p' "$0"; exit 2 ;;
            *) saga=$(realpath "$1") ;;
        esac
        shift
    done
    saga=${saga:-$app/target/debug/saga}
    [ -x "$ygg/target/debug/yggdrasil-compositor" ] || { echo "pen.sh: no target/debug/yggdrasil-compositor here; run it from an Yggdrasil checkout, after cargo build" >&2; exit 2; }
    [ -x "$saga" ] || { echo "pen.sh: no $saga; cargo build first" >&2; exit 2; }
    [ -n "$out" ] || out=$(mktemp -d /tmp/saga-pen.XXXXXX)
    data=$ygg/tests/screenshots
    args=(--die-with-parent --new-session --unshare-all --hostname example-pc --clearenv --ro-bind / / --proc /proc --dev /dev
        --tmpfs /home --tmpfs /root --tmpfs /run --tmpfs /tmp --ro-bind "$ygg" /run/ygg/src --ro-bind "$app" /run/ygg/app
        --ro-bind "$saga" /run/ygg/saga --bind "$out" /run/ygg/out --ro-bind "$data/etc/hostname" /etc/hostname
        --ro-bind "$data/etc/passwd" /etc/passwd --ro-bind "$data/etc/group" /etc/group)
    for d in /var/tmp /media /mnt /srv /var/lib/AccountsService /sys/class/input /sys/class/power_supply; do
        [ -d "$d" ] && args+=(--tmpfs "$d")
    done
    echo "pictures and notes in $out"
    exec bwrap "${args[@]}" --setenv PATH /usr/bin --setenv ONLY "$only" /usr/bin/bash /run/ygg/app/tests/pen.sh --inside
fi

# ------------------------------------------------------------------ the inside: a bus, the compositor, and what the cases use
OUT=/run/ygg/out
work=/tmp/pen note=/home/example/Documents/Notes/Sketch.md
export HOME=/home/example USER=example LOGNAME=example LANG=en_US.UTF-8 XDG_RUNTIME_DIR=$work/run XDG_CURRENT_DESKTOP=Yggdrasil
export XDG_SESSION_TYPE=wayland LIBGL_ALWAYS_SOFTWARE=1 GALLIUM_DRIVER=llvmpipe NO_AT_BRIDGE=1
export __EGL_VENDOR_LIBRARY_FILENAMES=/usr/share/glvnd/egl_vendor.d/50_mesa.json VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$work/no-system-bus DBUS_SESSION_BUS_ADDRESS=unix:path=$work/bus
mkdir -p "${note%/*}" "$work/run" && chmod 0700 "$work/run"
cp -R /run/ygg/src/tests/screenshots/home/. "$HOME/"
ulimit -c 0

pids=() app='' id='' case='' wrong=0
trap 'kill "${pids[@]}" 2>/dev/null; wait 2>/dev/null' EXIT
pause() { read -rt "$1" <> <(:) || true; }
ctl() { /run/ygg/src/target/debug/yggdrasil-compositor ctl "$@"; }
# a case ends at the first thing that is wrong, with a picture of it
fail() { echo "  WRONG: $*"; keep -wrong; exit 1; }

# until_ WHAT COMMAND...: waits until COMMAND is true, a minute at most (a busy computer is slow, not wrong)
until_() {
    local what=$1 end=$((SECONDS + 60)); shift
    until "$@" > "$work/last" 2>&1; do
        [ $SECONDS -lt $end ] || fail "$what; the last look: $(tail -n 3 "$work/last")"
        pause 0.1
    done
    echo "  $what"
}

cat > $work/look.py <<'EOF'
# look.py picture|page FILE EXPRESSION: whether EXPRESSION holds of what is on the screen or in the .mtzy
import base64, json, os, sys, zipfile

def numbers(s):
    out, n, shift = [], 0, 0
    for b in base64.b64decode(s + "=" * (-len(s) % 4)):
        n |= (b & 127) << shift
        shift += 7
        if b < 128:
            out.append((n >> 1) ^ -(n & 1))
            n = shift = 0
    return out

def along(d):
    t, out = 0, []
    for v in d:
        t += v
        out.append(t)
    return out

class Stroke:
    def __init__(self, s):
        p = numbers(s["p"])
        self.kind, self.w = s["k"], s["w"]
        self.x, self.y = [v / 4 for v in along(p[::2])], [v / 4 for v in along(p[1::2])]
        self.v = [v / 100 for v in along(numbers(s["v"]))] if "v" in s else None
        self.d = [v / 100 for v in along(numbers(s["d"]))] if "d" in s else None
    def __repr__(self):
        r = lambda v: v and f"{v[0]}..{max(v)}..{v[-1]}"
        return f"{self.kind} w {self.w} {len(self.x)} points x {self.x[0]}..{self.x[-1]} v {r(self.v)} d {r(self.d)}"

what, path, test = sys.argv[1:]
if what == "page":
    page = json.loads(zipfile.ZipFile(path).read("page.json")) if os.path.exists(path) else {}
    s = [Stroke(v) for v in page.get("s", [])]
    say = s
else:
    from PIL import Image
    im = Image.open(path).convert("RGB")
    light = lambda x, y: sum(im.getpixel((int(x), int(y)))) / 3
    paper = light(im.width * 0.6, im.height * 0.8)
    def ink(x, y, r=16):
        """How many pixels of ink there are up and down through x, y, a pixel half as light counting half."""
        return sum(max(0, light(x, y + k) - paper) for k in range(-r, r + 1)) / (232 - paper)
    def lit(x, y):
        """Whether the button there is the chosen one: most of what is round its middle is the accent."""
        box = im.crop((x - 14, y - 7, x + 14, y + 7))
        n, (r, g, b) = max(box.getcolors(1000))
        return b > g + 40
    say = [round(ink(x, y), 2) for x, y in eval(os.environ.get("AT", "[]"))]
ok = eval(test)
print("true" if ok else "not so", "with", say)
sys.exit(not ok)
EOF
# seen WHAT EXPRESSION: until the screen shows it. saved WHAT EXPRESSION: until the page's file holds it
screen() { ctl screenshot HEADLESS-1 $work/now.png && python3 -I $work/look.py picture $work/now.png "$1"; }
seen() { until_ "$1" screen "$2"; }
saved() { until_ "$1" python3 -I $work/look.py page "${note%.md}.mtzy" "$2"; }
keep() { ctl screenshot HEADLESS-1 "$OUT/$case${1:-}.png" pointer; cp "${note%.md}.mtzy" "$OUT/$case${1:-}.mtzy" 2>/dev/null; }

look() { [[ $(ctl pointer-look) =~ $1 ]]; }
near() { ctl pen-in "$1" "$2" "${3:-pen}"; ctl pen-move $(($1 + 1)) "$2" 0; }
# the tool's own mark over the page: Saga has the pen
in_hand() { until_ "Saga has the pen" look ^hidden.program; }
# the thread that reads the pen is there only while Saga has it, and gives all of it back as it ends
let_go() { ! grep -qsx notes-pen /proc/"$app"/task/*/comm; }
# tap X Y WHAT EXPRESSION: until the screen shows what it was for. (Once more after a while: a press of over 0.8 seconds is no
# click to the toolkit, and a busy computer can make that of a short one)
tap() {
    local end=$((SECONDS + 60)) again=0
    until screen "$4" > "$work/last" 2>&1; do
        [ $SECONDS -lt $end ] || fail "$3; the last look: $(tail -n 3 "$work/last")"
        [ $SECONDS -lt $again ] || { ctl pen-move "$1" "$2" 0; ctl pen-down 0.4; ctl pen-up; again=$((SECONDS + 10)); }
        pause 0.1
    done
    echo "  $3"
}

# stroke X Y X2 Y2 FROM TO [TILT_X TILT_Y]: a line in 30 steps, the pressure going evenly from FROM to TO (hundredths).
# drag: the same, the tip still down at its end
drag() {
    local i n=30
    ctl pen-move "$1" "$2" 0 "${7:-15}" "${8:-10}"
    ctl pen-down "$(printf '0.%02d' "$5")"
    for ((i = 1; i <= n; i++)); do
        ctl pen-move $(($1 + ($3 - $1) * i / n)) $(($2 + ($4 - $2) * i / n)) "$(printf '0.%02d' $(($5 + ($6 - $5) * i / n)))" "${7:-15}" "${8:-10}"
    done
}
stroke() { drag "$@"; ctl pen-up; }

# start [WHERE]: Saga on an empty note, its window at WHERE ("X Y W H")
start() {
    local where=${1:-100 60 1400 900}
    ctl scale HEADLESS-1 "${scale:-1}"
    rm -rf "$HOME/.local/state/yggdrasil/notes" "${note%.md}.mtzy"
    printf '# Sketch\n' > "$note"
    until_ "nothing is open" windows 0
    /run/ygg/saga "$note" > "$OUT/$case.log" 2>&1 &
    app=$!
    until_ "the window is there" windows 1
    id=$(ctl clients | cut -f 1)
    # shellcheck disable=SC2086 # four words
    ctl place "$id" $where
}
windows() { [ "$(ctl clients | wc -l)" = "$1" ]; }
titled() { [[ $(ctl clients) == *"$1"* ]]; }
gone() { ! kill -0 "$app" 2>/dev/null; }
# ended WANTED: Saga has ended with this exit code
ended() {
    until_ "it has ended" gone
    wait "$app"; local code=$?
    app=''
    [ $code = "$1" ] || fail "exit $code, not $1"
    if grep -iE 'panic|protocol error' "$OUT/$case.log"; then fail "it said so"; fi
}
stop() { ctl pen-out > /dev/null 2>&1; ctl close "$id"; ended 0; }

# where the toolbar's buttons are in a window at 100,60
PEN="170 137" PENCIL="210 137" MARKER="259 137" HIGHLIGHTER="321 137" ERASER="381 137" LINE="467 137" VIEW="252 110"
draw_on() { seen "the bar is there" 'any(light(x, 137) > 150 for x in range(112, 140))'; ctl key ctrl+shift+d; seen "Draw is on" 'lit(126, 137) and lit(170, 137)'; }

MENU='(im.getpixel((400, 370)) != im.getpixel((480, 370)))'
menu() { tap $VIEW "the View menu is open" "$MENU"; }

# ------------------------------------------------------------------ the cases
# pressed from light to hard: the Pen's line gets thicker, the Pencil's darker, the Marker answers a little, the Highlighter and a
# shape not at all; tilted, the Pencil draws broad and soft
pressure() {
    start; draw_on
    near 500 400; in_hand
    stroke 420 300 720 300 5 95
    tap $PENCIL "the Pencil" 'lit(210, 137)'; stroke 420 350 720 350 5 95
    stroke 420 400 720 400 60 60 62 10
    tap $MARKER "the Marker" 'lit(259, 137)'; stroke 420 460 720 460 5 95
    tap $HIGHLIGHTER "the Highlighter" 'lit(321, 137)'; stroke 420 510 720 510 5 95
    tap $LINE "the Line" 'lit(467, 137)'; stroke 420 560 720 560 5 95
    saved "six strokes, each of its tool" '[t.kind for t in s] == ["pen", "pencil", "pencil", "marker", "highlighter", "line"]'
    saved "the pen's gets thicker" 's[0].v[-1] > 2.5 * s[0].v[0] and s[0].d is None'
    saved "the pencil's gets darker, and a little broader" 's[1].d[-1] > 2.2 * s[1].d[0] and 1.1 < s[1].v[-1] / s[1].v[0] < 1.6'
    saved "tilted it is broad and soft" 'min(s[2].v) > 5 and max(s[2].d) < 0.6'
    saved "the marker answers a little" '1.05 < s[3].v[-1] / s[3].v[0] < 1.4 and s[3].d is None'
    saved "the highlighter and the line are even" 's[4].v is None and s[5].v is None'
    AT='[(x, 300) for x in range(430, 720, 40)]' seen "on the screen too: thin to thick, without a gap" \
        'say == sorted(say) and say[-1] > 2.2 * say[0] > 0.4'
    AT='[(x, 350) for x in (440, 700)]' seen "faint to dark" 'say[1] > 1.8 * say[0] > 0.2'
    AT='[(570, 400), (570, 350)]' seen "broad and soft" 'say[0] > 2.5 * say[1] and light(570, 400) < light(700, 350)'
    keep; stop
}

# the other end rubs out whichever tool is chosen, and the bar says so while it is near
eraser() {
    start; draw_on
    near 500 400; in_hand
    stroke 420 300 720 300 50 50; stroke 420 340 720 340 50 50; stroke 420 380 720 380 50 50
    saved "three strokes" 'len(s) == 3'
    ctl pen-out; near 560 270 eraser
    seen "the Eraser is the tool in hand" 'lit(381, 137) and not lit(170, 137)'
    stroke 560 290 560 315 50 50
    saved "the first stroke is gone" 'len(s) == 2'
    keep -near
    # only a part of a stroke, as the Eraser is set
    ctl pen-out; near 560 420; seen "turned round, the Pen" 'lit(170, 137) and not lit(381, 137)'
    tap $ERASER "how the Eraser takes" 'lit(381, 137) and lit(738, 137)'
    tap 857 137 "a part of a stroke" 'lit(857, 137)'; tap $PEN "the Pen again" 'lit(170, 137)'
    ctl pen-out; near 560 420 eraser; seen "the Eraser again" 'lit(381, 137)'
    stroke 560 390 560 365 50 50
    saved "the last one is in two pieces, each as thick as it was" 'len(s) == 3 and all(max(t.v) - min(t.v) < 0.02 for t in s)'
    ctl pen-out
    AT='[(560, 380), (500, 380), (620, 380)]' seen "with a gap on the screen" 'say[0] < 0.2 and min(say[1:]) > 1'
    near 560 420
    seen "and the Pen again" 'lit(170, 137) and not lit(381, 137)'
    stroke 420 440 720 440 50 50
    saved "and draws" 'len(s) == 4 and s[-1].kind == "pen"'
    keep; stop
}

# the menus by pen; the Draw switch off and on with the pen resting over the page
switch() {
    start; until_ "without Draw the pen is not Saga's" let_go; draw_on
    near 500 400; in_hand; until_ "read by its own thread" eval '! let_go'
    menu; keep -menu
    tap 320 243 "Draw is off, by the menu" 'not lit(170, 137)'
    ctl pen-move 500 400 0; until_ "the pen is the desktop's again" let_go; until_ "and its pointer" look 'default$'
    stroke 420 300 720 300 50 50
    ctl key ctrl+shift+d; seen "Draw is on" 'lit(126, 137)'; in_hand
    stroke 420 340 720 340 20 80
    saved "only what was drawn with Draw on is there, with its pressure" 'len(s) == 1 and s[0].v[-1] > 1.4 * s[0].v[0]'
    AT='[(560, 300), (560, 340)]' seen "on the screen too" 'say[0] < 0.2 and say[1] > 1'
    keep; stop
}

# Draw switched off with the tip down: the stroke stays as far as it came, and the pen draws no more
lifted() {
    start; draw_on
    near 500 400; in_hand
    drag 420 300 720 300 50 50; ctl key ctrl+shift+d
    saved "the stroke is there" 'len(s) == 1 and s[0].v and s[0].x[-1] - s[0].x[0] > 295'
    ctl pen-move 720 500 0.5; ctl pen-up
    AT='[(560, 300), (720, 400)]' seen "on the screen too, and no more" 'say[0] > 1 and say[1] < 0.2'
    keep; stop
}

# the Draw switch on, off and on again before the desktop has answered to the first: the desktop is held up in between, so that
# it hears of all three at once
flicked() {
    local i
    start; draw_on
    near 500 400; in_hand
    ctl key ctrl+shift+d; until_ "Draw is off" let_go
    for ((i = 1; i <= 12; i++)); do
        ctl key ctrl+shift+d; ctl key ctrl+shift+d; ctl key ctrl+shift+d
        kill -STOP "${pids[1]}"; pause "0.0$((i % 10))"; kill -CONT "${pids[1]}"
        ctl key ctrl+shift+d
        ! gone || fail "it has ended, at turn $i"
    done
    # (Saga takes one such key a frame, so it is some turns behind: a new tab after them says that it has done them all)
    ctl key ctrl+t; until_ "all of it is done" eval '! titled Sketch'
    ctl key ctrl+w; until_ "the page is in front again" titled Sketch
    until_ "the pen is the desktop's" let_go; until_ "and its pointer" look 'default$'
    ctl key ctrl+shift+d; seen "Draw is on" 'lit(126, 137) and lit(170, 137)'; in_hand
    stroke 420 300 720 300 20 80
    saved "and the page is drawn on, with pressure" 'len(s) == 1 and s[0].v[-1] > 1.4 * s[0].v[0]'
    keep; stop
}

# the pen on the window's title strip is the desktop's, so it moves the window, and Saga's again on the page
window() {
    start; draw_on
    near 500 400; in_hand
    until_ "the window is moved by its title strip" moved
    ctl pen-move 900 500 0; in_hand
    stroke 520 400 820 400 20 80
    saved "and the page is drawn on, with pressure" 'len(s) == 1 and s[0].v[-1] > 1.4 * s[0].v[0]'
    keep; stop
}
# (once more when it stays: the pen is the desktop's a moment after it has come to the strip)
moved() {
    local i
    ctl pen-move 700 80 0; ctl pen-down 0.5
    for ((i = 1; i <= 20; i++)); do
        ctl pen-move $((700 + i * 5)) 80 0.5
        [ "$(ctl clients | cut -f 4)" = 100,60 ] || break
        pause 0.1
    done
    ctl pen-up
    [ "$(ctl clients | cut -f 4)" != 100,60 ]
}

# a hand on the glass: with "Draw with finger" on it draws, but not while the pen is near
palm() {
    start; draw_on
    near 500 400; in_hand
    menu; tap 320 267 "the menu has closed" "not $MENU"
    menu; seen "Draw with finger is ticked" 'any(light(x, 267) > 100 for x in range(249, 258))'
    ctl key Escape; seen "the menu has closed again" "not $MENU"; ctl pen-move 600 400 0; in_hand
    hand() { local i; ctl touch-down "$1" "$2" "$3"; for i in 1 2 3 4 5 6 7 8; do ctl touch-move "$1" $(($2 + i * 20)) "$3"; done; }
    hand 0 700 500; hand 1 720 560
    drag 420 300 720 300 50 50; hand 2 700 620; ctl pen-up
    ctl touch-up 0; ctl touch-up 1; ctl touch-up 2
    saved "the pen's stroke alone" 'len(s) == 1 and s[0].v'
    AT='[(780, 500), (800, 560), (780, 620), (560, 300)]' seen "on the screen too" 'max(say[:3]) < 0.2 and say[3] > 1'
    ctl pen-out
    # the same hand without the pen, so the test sees that it would have drawn
    until_ "the pen has gone" look 'default$'
    hand 0 700 500; ctl touch-up 0
    saved "without the pen the finger draws, evenly" 'len(s) == 2 and s[1].v is None'
    keep; stop
}

# the line is where the pen is, at every scale of the screen, with a larger text size (Settings > Accessibility: all of the window
# is larger) and zoomed in (on a screen that has the room)
places() {
    local scale text steps i long conf=$HOME/.config/yggdrasil/panel.conf
    while read -r scale text; do
        [ "$text" = 100 ] && rm -f "$conf" || echo "text_scale = $text" > "$conf"
        long="240 * 100 / $text"
        start "20 20 $(python3 -c "print(round(1920 / $scale) - 40, round(1080 / $scale) - 40)")"
        # (the bar's buttons are elsewhere at each scale: the pen's mark says that Draw is on)
        seen "the page is there at scale $scale, text $text %" 'any(light(x, y) > 150 for x in range(60, 200) for y in range(50, 120))'
        ctl key ctrl+shift+d; near 500 300; in_hand
        # (with its first stroke the note becomes a page, and the bar has more on it: in a second row, where there is no room)
        stroke 700 400 760 400 50 50; saved "a first stroke" 'len(s) == 1'
        stroke 400 250 640 350 20 80
        export AT="[(x * $scale, (250 + (x - 400) * 100 / 240) * $scale) for x in (440, 520, 600)]"
        seen "the line is where the pen was" "$THERE"
        saved "and as long" 'len(s) == 2 and abs(s[1].x[-1] - s[1].x[0] - '"$long"') < 1.5'
        keep "-$scale-$text"
        case $scale in 1 | 1.25) steps=4 ;; 1.5) steps=3 ;; 2) steps=0 ;; esac
        if [ $steps -gt 0 ]; then
            for ((i = 0; i < steps; i++)); do ctl key ctrl+equal; done
            seen "zoomed in it has moved" 'min(say) < 0.2'
            ctl key ctrl+z; saved "it is taken back" 'len(s) == 1'
            stroke 400 250 640 350 20 80
            seen "zoomed in the line is where the pen was" "$THERE"
            saved "and shorter on the page" 'len(s) == 2 and 1.25 < '"$long"' / (s[1].x[-1] - s[1].x[0]) < 1.6'
            keep "-$scale-$text-zoomed"
        fi
        unset AT
        stop
    done <<< $'1 100\n1.25 100\n1.5 100\n2 100\n1 125'
    rm -f "$conf"
}
THERE='min(say) > 0.8 and all(light(x, y) > 150 for x, y in eval(os.environ["AT"]))'

# the pen unplugged in the middle of a stroke: the stroke stays as far as it came, and nothing is held any more
unplugged() {
    start; draw_on
    near 500 400; in_hand
    drag 420 300 720 300 50 50; ctl pen-unplug
    saved "the stroke is there" 'len(s) == 1 and s[0].v and s[0].x[-1] - s[0].x[0] > 295'
    ctl pointer 500 500; ctl pointer-move 200 60; until_ "the mouse is over the page" look 'default$'
    ctl pen-in 500 640; ctl pen-move 501 640 0; in_hand
    stroke 420 700 720 700 50 50
    saved "the mouse left no mark, and the pen draws again when it is back" 'len(s) == 2 and s[1].v and s[0].x[-1] - s[0].x[0] < 305'
    keep; stop
}

# ending while the pen draws, in every way there is: the stroke is kept as far as it came
endings() {
    local way
    for way in close quit logout terminal; do
        start; draw_on
        near 500 400; in_hand
        stroke 420 300 720 300 50 50; saved "a stroke" 'len(s) == 1'
        drag 420 340 720 340 50 50
        case $way in
            close) ctl close "$id"; ended 0 ;;
            quit) ctl key ctrl+shift+w; ended 0 ;;
            logout) kill -TERM "$app"; ended 0 ;;
            terminal) kill -HUP "$app"; ended 0 ;;
        esac
        saved "$way: all of it is there" 'len(s) == 2 and s[1].x[-1] - s[1].x[0] > 295'
        ctl pen-out
    done
}
# (this one is the last: it takes the compositor with it)
killed() {
    start; draw_on
    near 500 400; in_hand
    stroke 420 300 720 300 50 50; saved "a stroke" 'len(s) == 1'
    drag 420 340 720 340 50 50
    kill -9 "${pids[1]}"
    ended 1
    saved "the desktop gone: all of it is there" 'len(s) == 2'
}

/usr/bin/dbus-daemon --session --address="$DBUS_SESSION_BUS_ADDRESS" --nofork > /dev/null 2>&1 & pids+=($!)
/run/ygg/src/target/debug/yggdrasil-compositor --headless --size 1920x1080 > $OUT/compositor.log 2>&1 & pids+=($!)
until_ "the compositor is up" ctl outputs
for s in $work/run/wayland-*; do [[ $s =~ /wayland-[0-9]+$ ]] && export WAYLAND_DISPLAY=${s##*/}; done
for case in pressure eraser switch lifted flicked window palm places unplugged endings killed; do
    [[ $case =~ ${ONLY:-.} ]] || continue
    echo "== $case"
    (trap '[ -z "$app" ] || kill -9 $app; ctl pen-out > /dev/null 2>&1' EXIT; $case) || wrong=$((wrong + 1))
done
if [ $wrong = 0 ]; then echo "all as it should be"; else echo "$wrong of the cases are wrong"; fi
exit $((wrong > 0))
