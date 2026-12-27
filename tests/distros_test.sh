#!/usr/bin/env bash
# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
# The finished AppImage in the containers of many distros: distros_test.sh <display number to start from> <image> ...
# Each one gets an X server of this PC, where a window waits for the clicks. The container has only its own few programs, no FUSE and no libraries
# for windows, so this shows that the AppImage needs none. It shows nothing about their kernels and desktops. Needs: docker, Xvfb, xdotool, PySide6.
# For the file of another processor, APPIMAGE_FILE says which one it is, and the kernel has to know an emulator for it that takes AppImages too:
# those of the distros look at the bytes 8 to 10, where an AppImage has its mark.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
file="$(realpath "${APPIMAGE_FILE:-$here/../dist/Tux_Clicker-x86_64.AppImage}")"
case "$(od -An -tu1 -j18 -N1 "$file")" in *183) platform=linux/arm64 ;; *) platform=linux/amd64 ;; esac
number="$1"
shift
failed=0

try() {
  local image="$1" work name got said toggled
  work="$(mktemp -d)"
  name="tuxtest-$$-$number"
  export DISPLAY=":$number"
  mkdir -p "$work/home/.config/tux-clicker"
  printf '[General]\nwelcomed=yes\nupdates-daily=no\n' >"$work/home/.config/tux-clicker/look.conf"
  printf '[General]\nmilliseconds=10\nends=1\ncount=100\n' >"$work/home/.config/tux-clicker/clicks.conf"
  chmod -R a+rwX "$work"
  Xvfb "$DISPLAY" -screen 0 1280x900x24 -ac >/dev/null 2>&1 &
  local server=$!
  sleep 0.7
  python3 "$here/receiver.py" "$work/clicks.json" 1050 700 160 120 >/dev/null 2>&1 &
  local window=$!
  sleep 1
  xdotool mousemove 1130 760
  docker run -d --platform "$platform" --name "$name" --user 1234:1234 -e HOME=/h -e DISPLAY -v "$work/home:/h" -v /tmp/.X11-unix:/tmp/.X11-unix -v "$file:/Tux_Clicker.AppImage:ro" \
    --entrypoint /Tux_Clicker.AppImage "$image" >/dev/null 2>"$work/start"
  for _ in $(seq 60); do
    xdotool search --onlyvisible --name '^Tux Clicker$' >/dev/null 2>&1 && break
    sleep 0.5
  done
  sleep 1.5
  said="$(docker exec "$name" /Tux_Clicker.AppImage --check 2>&1 | grep '^System' | sed 's/^System: *//')"
  xdotool key 72 # F6, see F_KEYS in app.py
  sleep 2
  got="$(python3 -c 'import json, sys; print(sum(e[2] for e in json.load(open(sys.argv[1]))))' "$work/clicks.json" 2>/dev/null)"
  docker exec "$name" /Tux_Clicker.AppImage --toggle
  toggled=$?
  [ -z "${SHOTS:-}" ] || import -window root "$SHOTS/$(echo "$image" | tr '/:' '__').png"
  if [ "$got" = 100 ] && [ $toggled = 0 ]; then
    echo "PASS  $image ($said): the hotkey made $got of 100 clicks"
  else
    echo "FAIL  $image ($said): $got clicks, --toggle gave $toggled. $(cat "$work/start") $(docker logs "$name" 2>&1 | tail -3)"
    failed=1
  fi
  docker stop -t 2 "$name" >/dev/null 2>&1
  docker rm "$name" >/dev/null 2>&1
  kill $window $server 2>/dev/null
  wait $window $server 2>/dev/null
}

for image in "$@"; do
  number=$((number + 1))
  try "$image"
done
exit $failed
