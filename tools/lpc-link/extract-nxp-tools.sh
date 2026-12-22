#!/usr/bin/env bash
# Extracts the few files needed to drive the LPC-Link from an NXP MCUXpresso
# IDE installer (mcuxpressoide-<version>.x86_64.deb.bin) into ./nxp/.
#
# Nothing from the installer is executed or installed, and no root is needed.
# See README.md in this directory for what the files are and why they are
# not part of the repository.
#
# usage: extract-nxp-tools.sh <installer> [destination]
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
installer="${1:?usage: $0 <mcuxpressoide-*.deb.bin> [destination]}"
dest="${2:-$here/nxp}"

for tool in tar ar gzip sha256sum; do
    command -v "$tool" >/dev/null || { echo "error: '$tool' is required" >&2; exit 1; }
done
[ -r "$installer" ] || { echo "error: cannot read $installer" >&2; exit 1; }
[ ! -e "$dest" ] || { echo "error: $dest already exists, remove it first" >&2; exit 1; }

# Work next to the destination, not in /tmp: the IDE package is 1.3 GB.
mkdir -p "$(dirname "$dest")"
work="$(mktemp -d "$dest.extract.XXXXXX")"
trap 'rm -rf "$work"' EXIT

# The installers are "makeself" archives: a shell script followed by a
# gzip-compressed tar. The script itself states how many lines it is long.
payload() {
    local lines
    lines="$(head -c 65536 "$1" | grep -a -m1 -o 'head -n [0-9]\+' | grep -o '[0-9]\+')" ||
        { echo "error: $1 is not a makeself archive" >&2; exit 1; }
    tail -n "+$((lines + 1))" "$1"
}

echo "unpacking installer ..."
mkdir "$work/outer" "$work/linkserver" "$work/files"
payload "$installer" | tar xz -C "$work/outer" --wildcards \
    '*LinkServer_*.deb.bin' '*mcuxpressoide-*.deb'
ide_deb="$(find "$work/outer" -name 'mcuxpressoide-*.deb')"
linkserver_bin="$(find "$work/outer" -name 'LinkServer_*.deb.bin')"

echo "unpacking LinkServer (probe firmware, debug server, flash driver) ..."
payload "$linkserver_bin" | tar xz -C "$work/linkserver" --wildcards '*LinkServer_*.deb'
linkserver_deb="$(find "$work/linkserver" -name 'LinkServer_*.deb')"
ar p "$linkserver_deb" data.tar.gz | tar xz -C "$work/files" --wildcards \
    '*/binaries/crt_emu_cm_redlink' \
    '*/binaries/redlinkserv' \
    '*/binaries/libredlinkclient.so' \
    '*/binaries/libLPC_Link.so' \
    '*/binaries/LPCXpressoWIN.enc' \
    '*/binaries/Flash/LPC175x_6x_512.cfx' \
    '*/binaries/Scripts' \
    '*/LinkServer_*/LICENSE'

echo "unpacking chip descriptions from the IDE (this takes a minute) ..."
ar p "$ide_deb" data.tar.gz | tar xz -C "$work/files" --wildcards \
    '*/binaries/NXP_dir_part_LPC17.xml' \
    '*/binaries/nxp_lpc17xx.xml'

# Flatten into the layout the tools expect: everything in one directory.
mkdir "$work/nxp"
linkserver_root="$(find "$work/files" -type d -name 'LinkServer_*')"
cp -r "$linkserver_root/binaries/." "$work/nxp/"
cp "$linkserver_root/LICENSE" "$work/nxp/LICENSE"
find "$work/files" -name 'NXP_dir_part_LPC17.xml' -o -name 'nxp_lpc17xx.xml' |
    xargs -I{} cp {} "$work/nxp/"
basename "$installer" >"$work/nxp/SOURCE"

manifest="$here/nxp-files.sha256"
if [ -f "$manifest" ]; then
    if (cd "$work/nxp" && sha256sum --quiet -c "$manifest"); then
        echo "files match the checksums recorded in $(basename "$manifest")"
    else
        echo "warning: files differ from $(basename "$manifest") (other IDE version?)." >&2
        echo "         They may still work; the recorded set is the tested one." >&2
    fi
fi

mv "$work/nxp" "$dest"
echo "done: $dest ($(du -sh "$dest" | cut -f1))"
