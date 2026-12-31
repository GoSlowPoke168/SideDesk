id=$1 width=$2 height=$3 slot=$4 full=$5 d=/tmp/sidedesk-$1
exec 3<&0 4>&1 </dev/null >/dev/null 2>&1
tell() { printf '%s\n' "$*" >&4; }

for p in Xvnc socat xdotool; do command -v $p || missing="$missing $p"; done
if command -v openbox; then wm=(openbox)
elif command -v xfwm4; then wm=(xfwm4 --compositor=off); command -v dbus-run-session && wm=(dbus-run-session -- "${wm[@]}")
else missing="$missing openbox"; fi
[ -n "$missing" ] && { tell "missing$missing"; exit; }
xfconfd=$(sed -n 's/^Exec=//p' /usr/share/dbus-1/services/org.xfce.Xfconf.service)
for p in xfwm4 xfce4-panel xfsettingsd dbus-daemon xprop "${xfconfd:-xfconfd}"; do command -v "$p" || light=1; done
[ "$id" = look ] && { [ -n "$light" ] && tell ready || tell ready full; exit; }
[ -n "$light" ] && full=

having() { grep -lzs "^SIDEDESK=$1$" /proc/[0-9]*/environ | cut -d/ -f3; }
finish() {
    trap - EXIT
    exec 3<&- 4>&-
    for i in $(seq 60); do
        p=$(having $id | grep -vx "$x"); [ -z "$p" ] && break
        if [ $i -gt 40 ]; then kill -KILL $p; elif [ $((i % 20)) = 1 ]; then kill $p; fi
        sleep .05
    done
    if [ -n "$x" ]; then
        kill $x; for i in $(seq 20); do kill -0 $x || break; sleep .05; done
        kill -KILL $x; wait $x
        [ "$(tr -d ' \n' </tmp/.X$n-lock)" = $x ] && rm -f /tmp/.X$n-lock /tmp/.X11-unix/X$n
    fi
    for i in 1 2 3; do rm -rf --one-file-system $d; [ -e $d ] || break; sleep .2; done
}
# Handled and not ignored, because programs inherit what is ignored.
trap : HUP PIPE
trap exit TERM INT
trap finish EXIT

# What is left of desktops that couldn't clean up, for example because the PC was switched off.
for old in /tmp/sidedesk-*; do
    i=${old#/tmp/sidedesk-}                              # the brackets keep grep from finding itself
    [ -O "$old" ] && ! grep -qzsx -- "[${i:0:1}]${i:1}" /proc/[0-9]*/cmdline || continue
    kill $(having $i); sleep .2; rm -rf --one-file-system "$old"
done
mkdir -m 700 $d && mkdir $d/config $d/run $d/x || exit
cd

unset WAYLAND_DISPLAY SESSION_MANAGER WAYLAND_SOCKET
# Its own process group for each program; without this they would ignore Ctrl+C.
set -m
# -r: no key repeats by itself, or one that xdotool leaves down when it hangs would go on.
server=(-r -geometry ${width}x$height -depth 24 -rfbport -1 -rfbunixpath $d/vnc -SecurityTypes None -nolisten tcp -AlwaysShared -SendPrimary=0 -SetPrimary=0 -MaxCutText 16777216)
n=$((89 + slot))
for try in $(seq 40); do
    n=$((n + 1))
    [ -e /tmp/.X$n-lock ] || [ -e /tmp/.X11-unix/X$n ] || [ -L /tmp/.X11-unix/X$n ] || grep -q "@/tmp/.X11-unix/X$n$" /proc/net/unix && continue
    screen=:$n
    if [ -w /tmp/.X11-unix ] || [ ! -e /tmp/.X11-unix ]; then
        SIDEDESK=$id Xvnc :$n "${server[@]}" >$d/server 2>&1 3<&- 4>&- &
    else
        # WSL's own display keeps this folder read-only. The server alone gets a writable one in its place.
        screen=unix:$d/x/X$n
        SIDEDESK=$id unshare --user --map-current-user --keep-caps --mount sh -c 'mount --bind "$0" /tmp/.X11-unix && exec "$@"' $d/x Xvnc :$n "${server[@]}" >$d/server 2>&1 3<&- 4>&- &
    fi
    x=$!
    for i in $(seq 250); do [ -S $d/vnc ] && break 2; kill -0 $x || break; sleep .02; done
    kill -KILL $x; x=
done
[ -n "$x" ] || { tell "failed $(tail -n 3 $d/server | tr '\n' ' ')"; exit; }
tell ready $screen

# XFCE on a copy of the user's settings, which only its settings server sees: programs opened here have their usual folders.
xfce() {
    local own=$HOME/.config/xfce4 settings=xfce4/xfconf/xfce-perchannel-xml i id plugin gone
    mkdir -p $d/config/$settings $d/fixed/$settings $d/bin
    cp "$own"/xfconf/xfce-perchannel-xml/*.xml $d/config/$settings
    # Locked, so that the taskbar doesn't write to the user's folder either.
    mv $d/config/$settings/xfce4-panel.xml $d/panel.xml || cp /etc/xdg/xfce4/panel/default.xml $d/panel.xml
    while read -r id plugin; do
        case $plugin in
        cpugraph) ;;                                      # takes 150 MB
        power-manager-plugin|actions) ;;                  # nothing here answers their buttons
        genmon) grep -q "name=\"plugin-$id\" .*\"/>" $d/panel.xml || continue;;   # with no command it says XXX
        launcher) ls "$own"/panel/launcher-$id/*.desktop && continue;;   # would first write them there
        *) continue;;
        esac
        gone="$gone;/<value type=\"int\" value=\"$id\"/d"
    done < <(sed -n 's/.*name="plugin-\([0-9]*\)" type="string" value="\([^"]*\)".*/\1 \2/p' $d/panel.xml)
    sed "s/<channel name=\"xfce4-panel\"/& locked=\"$(id -un)\"/;/plugin-ids/,/<\/property>/{${gone#;}
}" $d/panel.xml >$d/fixed/$settings/xfce4-panel.xml
    # The settings daemon would change the user's GNOME theme; its shortcuts open programs without what stops that.
    [ -e $d/config/$settings/xfce4-keyboard-shortcuts.xml ] || cp /etc/xdg/$settings/xfce4-keyboard-shortcuts.xml $d/config/$settings
    sed -i '/name="commands"/,/name="xfwm4"/s/\(<property .*type="string" value="\)\([^"]\)/\1env -u GSETTINGS_BACKEND \2/' $d/config/$settings/xfce4-keyboard-shortcuts.xml
    # The settings daemon would turn the repeating of keys on again.
    printf '<channel name="keyboards" version="1.0"><property name="Default" type="empty"><property name="KeyRepeat" type="bool" value="false"/></property></channel>' >$d/config/$settings/keyboards.xml
    # Logging out closes this desktop alone, whichever way it is meant.
    printf '#!/bin/sh\nkill %s\n' $$ >$d/bin/xfce4-session-logout
    printf '#!/bin/sh\n' >$d/bin/xflock4
    chmod +x $d/bin/*
    for i in $(seq 40); do [ -S $d/bus ] && break; sleep .02; done
    env "${env[@]}" XDG_CONFIG_HOME=$d/config XDG_CONFIG_DIRS=$d/fixed:/etc/xdg DBUS_SESSION_BUS_ADDRESS=unix:path=$d/bus "$xfconfd" 3<&- 4>&- &
    printf '. %s/env\nGSETTINGS_BACKEND=memory xfsettingsd --no-daemon &\nxfwm4 --compositor=off &\nexec xfce4-panel --disable-wm-check\n' $d >$d/xfce
    env "${env[@]}" "${SHELL:-bash}" -lc "exec bash $d/xfce" >$d/out.0 2>&1 3<&- 4>&- &
}

env=(SIDEDESK=$id DISPLAY=$screen NO_AT_BRIDGE=1 GVFS_DISABLE_FUSE=1)
# A session bus of the desktop's own: over the user's, a program that is already open elsewhere would open its window there.
cat >$d/env <<END
unset WAYLAND_DISPLAY WAYLAND_SOCKET SESSION_MANAGER
export DISPLAY=$screen XDG_SESSION_TYPE=x11 GDK_BACKEND=x11 QT_QPA_PLATFORM=xcb SDL_VIDEODRIVER=x11 MOZ_ENABLE_WAYLAND=0 XDG_CURRENT_DESKTOP=X-Generic
END
if command -v dbus-daemon; then
    echo "export DBUS_SESSION_BUS_ADDRESS=unix:path=$d/bus" >>$d/env
    mkdir $d/services
    service() { printf '[D-BUS Service]\nName=%s\nExec=%s\n' $1 "$2" >$d/services/$1.service; }
    # The keyring would otherwise answer on the user's own bus only, and every program that asks for it hang for 25 s.
    keyring=$(command -v gnome-keyring-daemon) && for name in org.freedesktop.secrets org.gnome.keyring org.freedesktop.impl.portal.Secret; do
        service $name "$keyring --foreground --components=secrets --control-directory=$d/run/keyring"
    done
    [ -n "$full" ] && { service org.xfce.ScreenSaver /bin/false; echo "export XDG_CURRENT_DESKTOP=XFCE XDG_MENU_PREFIX=xfce- PATH=$d/bin:\$PATH" >>$d/env; }
    echo "<busconfig><servicedir>$d/services</servicedir><include>/usr/share/dbus-1/session.conf</include></busconfig>" >$d/bus.conf
    (. $d/env; exec env "${env[@]}" dbus-daemon --config-file=$d/bus.conf --nofork --nopidfile --address=unix:path=$d/bus) 3<&- 4>&- &
fi

if [ -n "$full" ]; then
    xfce
elif [ "${wm[0]}" = openbox ]; then
    mkdir $d/config/openbox
    sed 's|<number>4</number>|<number>1</number>|' /etc/xdg/openbox/rc.xml >$d/config/openbox/rc.xml
else
    mkdir -p $d/config/xfce4/xfconf/xfce-perchannel-xml
    printf '<channel name="xfwm4" version="1.0"><property name="general" type="empty"><property name="workspace_count" type="int" value="1"/><property name="scroll_workspaces" type="bool" value="false"/></property></channel>' >$d/config/xfce4/xfconf/xfce-perchannel-xml/xfwm4.xml
fi
[ -n "$full" ] || env "${env[@]}" XDG_CONFIG_HOME=$d/config XDG_CACHE_HOME=$d/config XDG_RUNTIME_DIR=$d/run GIO_USE_VFS=local GSETTINGS_BACKEND=memory "${wm[@]}" 3<&- 4>&- &

# The background, asked of the server directly: the greeting, then the root window's colour, then a repaint.
root=$(DISPLAY=$screen xdotool search --maxdepth 0 --name '' | head -n 1)
word() { printf '\\x%02x\\x%02x\\x%02x\\x%02x' $(($1 & 255)) $(($1 >> 8 & 255)) $(($1 >> 16 & 255)) $(($1 >> 24 & 255)); }
[ -n "$root" ] && printf "l\0\x0b\0\0\0\0\0\0\0\0\0\x02\0\x04\0$(word $root)\x02\0\0\0$(word 0x1c1c1c)\x3d\0\x04\0$(word $root)\0\0\0\0\0\0\0\0" |
    socat -t 1 - UNIX-CONNECT:$(for s in $d/x/X$n /tmp/.X11-unix/X$n; do [ -S $s ] && echo $s && break; done)

launch() {
    local c=$1 args=$2 cwd=$3 first rest program
    [[ $cwd == [A-Za-z]:[\\/]* ]] && cwd=$(wslpath "$cwd")
    [[ $c == [A-Za-z]:[\\/]* ]] && c=$(wslpath "$c")
    [[ $c == "~/"* ]] && c=$HOME/${c#*/}
    cd; [ -n "$cwd" ] && { cd "$cwd" || { answer="there is no folder $cwd"; return 1; }; }
    [[ -f $c && $c == *.htm?(l) ]] && c=file://$(realpath "$c" | sed 's/%/%25/g; s/ /%20/g; s/#/%23/g; s/?/%3F/g')
    if [[ $c =~ ^(https?|file):// ]]; then
        first=$(xdg-settings get default-web-browser); first=${first%.desktop}
        for first in "$first" firefox-esr firefox chromium chromium-browser google-chrome brave-browser microsoft-edge epiphany; do
            program=$(type -P "$first") && [[ $program != /mnt/* ]] && break; first=
        done
        [ -n "$first" ] || { answer="no web browser is installed in this Linux"; return 1; }
        rest=" $(printf %q "$c") $args"
    elif [[ $c != */* ]] && program=$(type -P -- "$c") && [[ $program != /mnt/?/* ]]; then
        first=$(printf %q "$c") rest=" $args"                           # a file here with the same name isn't meant
    elif [ -f "$c" ] && [ -x "$c" ] && head -c 4 "$c" | LC_ALL=C grep -qaE '^(#!|.ELF|MZ)'; then
        first=$(printf %q "$(realpath "$c")") rest=" $args"
    elif [ -e "$c" ]; then
        first=xdg-open rest=" $(printf %q "$(realpath "$c")")"
    else
        first=${c%%[[:space:]]*}; rest="${c#"$first"} $args"
    fi
    program=$(type -P "$first")
    if [[ $first != */* && $program == /mnt/?/* ]] || head -c 2 "$program" | grep -qa '^MZ'; then answer="that is a Windows program, which would open on the user's own screen"; return 1; fi
    if [[ $rest != *--profile* && $rest != *"-P "* && $rest != *--user-data-dir* ]]; then
        case ${first##*/} in
        firefox*|librewolf*|waterfox*)
            mkdir -p $d/firefox
            [ -e $d/firefox/user.js ] || printf 'user_pref("%s", %s);\n' browser.aboutwelcome.enabled false datareporting.policy.dataSubmissionEnabled false browser.shell.checkDefaultBrowser false browser.startup.homepage_override.mstone '"ignore"' termsofuse.bypassNotification true dom.ipc.processPrelaunch.enabled false >$d/firefox/user.js
            rest=" --profile $d/firefox$rest";;
        chromium*|google-chrome*|brave*|microsoft-edge*|vivaldi*) rest=" --user-data-dir=$d/chromium --no-first-run --no-default-browser-check --password-store=basic$rest";;
        esac
    fi
    count=$((count + 1))
    printf '. %s/env\nexec bash -c %q\n' $d "$first$rest" >$d/run.$count
    for i in $(seq 40); do [ -S $d/bus ] || [ ! -x "$(type -P dbus-daemon)" ] && break; sleep .05; done
    # The user's login shell sets up the environment, as in a terminal.
    env "${env[@]}" "${SHELL:-bash}" -lc "exec bash $d/run.$count" >>$d/out.$count 2>&1 3<&- 4>&- &
    answer="$! $count"
}
# Whether a launched program still runs, or how it ended and the last of what it said.
check() {
    kill -0 $1 && { answer=running; return; }
    wait $1; answer="$?"$'\n'"$(tail -c 1500 $d/out.$2)"
}
# The taskbar is a window too, but none of the user's.
bar() { xprop -id $1 _NET_WM_WINDOW_TYPE | grep -q 'TYPE_DOCK$'; }
windows() {
    local list=$(xprop -root _NET_CLIENT_LIST_STACKING | grep -o '0x[0-9a-f]*') managed=1 w p
    [ -z "$list" ] && list=$(xprop -root _NET_CLIENT_LIST | grep -o '0x[0-9a-f]*')
    [ -z "$list" ] && list=$(xdotool search --onlyvisible --name .) managed=
    for w in $list; do
        p=$(xdotool getwindowpid $w)
        [ -z "$managed$p" ] || bar $w && continue
        echo "ID=$((w))"
        # xdotool counts the frame twice; it is for where there is no xwininfo.
        xwininfo -id $w | sed -n 's/.*Absolute upper-left X: */X=/p; s/.*Absolute upper-left Y: */Y=/p; s/^ *Width: /WIDTH=/p; s/^ *Height: /HEIGHT=/p' | grep . || xdotool getwindowgeometry --shell $w
        echo "NAME=$(xdotool getwindowname $w | tr '\n' ' ')"
        xprop -id $w _NET_FRAME_EXTENTS WM_STATE
        [ -n "$p" ] && printf 'COMM=%s\nEXE=%s\n' "$(cat /proc/$p/comm)" "$(readlink /proc/$p/exe)"
    done
    echo "ACTIVE=$(xdotool getactivewindow)"
}

# Characters that the keyboard lacks. The display server itself has only few keys to spare for them and drops the rest.
typed() {
    local LC_ALL=C.UTF-8 rest=$1 part
    export LC_ALL
    # The display server leaves Caps Lock on after a capital, which --clearmodifiers sees to. xdotool makes É an é, but not with Shift.
    while [ -n "$rest" ]; do
        part=${rest%%[À-ÖØ-Þ]*}
        if [ -n "$part" ]; then
            printf %s "$part" | timeout 2 xdotool type --clearmodifiers --delay 20 --file - || return
        else
            part=${rest:0:1}
            timeout 2 xdotool key --clearmodifiers --delay 20 "shift+U$(printf %04X "'${part,}")" || return
        fi
        rest=${rest:${#part}}
    done
    [ -z "$2" ] || timeout 2 xdotool key --delay 20 $2
}
write() {
    answer=$(typed "$1" "$2" 2>&1) && return
    local code=$?
    # One that was stopped halfway leaves its key down. They go by number, since it has no name any more.
    timeout 2 xdotool keyup --delay 0 $(seq 10 255)
    return $code
}

export DISPLAY=$screen
while true; do
    read -r -t 60 seq verb a b c <&3; got=$?
    # Nothing came for a minute: a good moment to shorten what chatty programs wrote.
    [ $got -gt 128 ] && { find $d -maxdepth 1 -name 'out.*' -size +1000k -exec truncate -s 0 {} +; continue; }
    [ $got = 0 ] || exit
    a=$(printf %s "${a#.}" | base64 -d) b=$(printf %s "${b#.}" | base64 -d) c=$(printf %s "${c#.}" | base64 -d)
    answer=
    case $verb in
    launch) launch "$a" "$b" "$c";;
    check) check "$a" "$b";;
    windows) answer=$(windows 2>/dev/null);;
    title) w=$(xdotool getactivewindow) && ! bar $w && answer=$(xdotool getwindowname $w);;
    type) write "$a" "$b";;
    front) timeout 2 xdotool windowactivate --sync "$a";;
    esac
    tell "$seq $? $(printf %s "$answer" | base64 | tr -d '\n')"
done
