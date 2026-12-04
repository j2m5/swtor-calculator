#!/usr/bin/env bash
set -euo pipefail

usage() {
    echo "Usage: $0 SOURCE_ROOT BINARY VERSION OUTPUT_DIR" >&2
    exit 2
}

[[ $# -eq 4 ]] || usage
source_root=$1
binary=$2
version=$3
output_dir=$4
script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)

case "$version" in
    ''|*[!0-9A-Za-z.+-]*) echo "Invalid version: $version" >&2; exit 2 ;;
esac
[[ "$version" != .* && "$version" != -* ]] || { echo "Invalid version: $version" >&2; exit 2; }
[[ "$source_root" = /* ]] || { echo "SOURCE_ROOT must be an absolute path" >&2; exit 2; }
[[ "$binary" = /* ]] || { echo "BINARY must be an absolute path" >&2; exit 2; }
[[ "$(uname -s)" == Linux ]] || { echo "Linux host required (found $(uname -s))" >&2; exit 1; }
[[ "$(uname -m)" == x86_64 ]] || { echo "Linux x86_64 host required (found $(uname -m))" >&2; exit 1; }

[[ -d "$source_root" ]] || { echo "SOURCE_ROOT does not exist: $source_root" >&2; exit 1; }
[[ -f "$binary" && -x "$binary" ]] || { echo "BINARY must be an executable regular file: $binary" >&2; exit 1; }
elf_header=()
read -r -a elf_header <<< "$(od -An -tu1 -w20 -N20 -- "$binary")"
if [[ ${#elf_header[@]} -ne 20 || ${elf_header[0]} -ne 127 || ${elf_header[1]} -ne 69 ||
      ${elf_header[2]} -ne 76 || ${elf_header[3]} -ne 70 || ${elf_header[4]} -ne 2 ||
      ${elf_header[5]} -ne 1 || ${elf_header[18]} -ne 62 || ${elf_header[19]} -ne 0 ]]; then
    echo "BINARY must be a 64-bit little-endian x86-64 ELF executable" >&2
    exit 1
fi
env_template="$source_root/env.example"
readme="$script_dir/../packaging/README-linux.txt"
[[ -f "$env_template" ]] || { echo "Missing $env_template" >&2; exit 1; }
[[ -f "$readme" ]] || { echo "Missing $readme" >&2; exit 1; }
awk '
    /^[[:space:]]*($|#)/ { next }
    {
        line = $0
        sub(/^[[:space:]]*/, "", line)
        sub(/[[:space:]]*$/, "", line)
        if (line != "AI_API_KEY=") invalid = 1
        count++
    }
    END { exit !(count == 1 && !invalid) }
' "$env_template" || {
    echo "env.example must have exactly one noncomment entry, a blank AI_API_KEY=" >&2
    exit 1
}

mkdir -p -- "$output_dir"
output_dir=$(cd -- "$output_dir" && pwd -P)
work_dir=$(mktemp -d "$output_dir/.package-linux.XXXXXXXX")
cleanup() { rm -rf -- "$work_dir"; }
trap cleanup EXIT
trap 'exit 1' HUP INT TERM

package_dir="$work_dir/swtor-calculator"
mkdir -- "$package_dir"
install -m 0755 -- "$binary" "$package_dir/swtor-calculator"
install -m 0644 -- "$env_template" "$package_dir/env.example"
sed "s/@VERSION@/$version/g" "$readme" > "$package_dir/README.txt"
chmod 0644 "$package_dir/README.txt"

archive_name="swtor-calculator-$version-linux-x64.tar.gz"
if [[ -d "$output_dir/$archive_name" ]]; then
    echo "Archive destination is a directory: $output_dir/$archive_name" >&2
    exit 1
fi
archive_tmp="$work_dir/$archive_name"
tar -czf "$archive_tmp" -C "$work_dir" swtor-calculator
# The temporary archive and destination are on the same filesystem, so rename
# publishes the complete artifact atomically and leaves any prior one intact
# until packaging has succeeded.
mv -f -- "$archive_tmp" "$output_dir/$archive_name"
printf '%s\n' "$output_dir/$archive_name"
