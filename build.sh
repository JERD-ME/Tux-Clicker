#!/usr/bin/env bash
# Part of Tux Clicker, free software under the GNU General Public License, version 3 or any later version. See the file LICENSE.
# Builds dist/Tux_Clicker-<processor>.AppImage for each processor that is named: build.sh [x86_64] [aarch64]. Without a name: for that of this PC.
# Needs: Rust with the target <processor>-unknown-linux-musl, squashfs-tools, python3, and a C compiler, which is musl-tools for x86_64 and
# gcc-aarch64-linux-gnu for aarch64. For another processor than that of this PC, also qemu-user-static, because the program packs itself.
#
# The program needs nothing of the system but the kernel and the desktop, not even a C library, so it runs on every distro. It is its own AppImage:
# a mark at the beginning says so, and behind it is the usual package for tools that want to look inside.
set -euo pipefail
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(( $(date +%s) / 60 * 60 ))}" LC_ALL=C TZ=UTC
umask 022
here="$(cd "$(dirname "$0")" && pwd)"
cd "$here"
[ $# -gt 0 ] || set -- "$(uname -m)"
targets=()
for processor in "$@"; do
  case "$processor" in x86_64 | aarch64) targets+=(--target "$processor-unknown-linux-musl") ;; *) echo "There is no version for $processor, only for x86_64 and aarch64" >&2; exit 1 ;; esac
done

python3 packaging/licenses.py --check
python3 translate.py --check
cargo build --release --locked "${targets[@]}"

work="$(mktemp -d)"
trap 'rm -r "$work"' EXIT
mkdir -p dist
files=()
for processor in "$@"; do
  run=()
  [ "$processor" = "$(uname -m)" ] || run=("qemu-$processor-static")
  program="$here/target/$processor-unknown-linux-musl/release/tux-clicker"
  [[ "$("${run[@]}" "$program" --appimage-offset)" == "$(stat -c %s "$program")" ]] || { echo "The list of sections isn't the last part of the program, so nobody would find the package" >&2; exit 1; }
  ! readelf -d "$program" | grep NEEDED || { echo "The program needs libraries of the system" >&2; exit 1; }
  # ARM systems have memory pages of 4, 16 or 64 KB, and one that is laid out for smaller ones than those of the system doesn't start there
  [ "$processor" != aarch64 ] || ! readelf -lW "$program" | grep LOAD | grep -v 0x10000$ || { echo "The program isn't laid out for memory pages of 64 KB" >&2; exit 1; }

  mkdir "$work/$processor"
  (cd "$work/$processor" && "${run[@]}" "$program" --appimage-extract >/dev/null)
  mksquashfs "$work/$processor/squashfs-root" "$work/$processor/package" -root-owned -noappend -comp gzip -b 1M -no-xattrs -quiet -no-progress
  file="dist/Tux_Clicker-$processor.AppImage"
  cat "$program" "$work/$processor/package" >"$file.new"
  printf 'AI\x02' | dd of="$file.new" bs=1 seek=8 conv=notrunc status=none
  chmod 755 "$file.new"
  mv "$file.new" "$file"
  "${run[@]}" "$here/$file" --version
  files+=("${file##*/}")
done
(cd dist && sha256sum "${files[@]}" | tee SHA256SUMS && ls -l "${files[@]}")
