#!/usr/bin/env bash
# Downloads the pinned ONNX Runtime and face model, checks size and SHA-256 of every file, and
# leaves the files a package needs in .cache/models/<system>/.
#   tools/fetch-models.sh linux-x86_64 | windows-x86_64
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
# shellcheck source=tools/pins.sh
source "$root/tools/pins.sh"
system="${1:?usage: fetch-models.sh linux-x86_64|windows-x86_64}"
case "$system" in
    linux-x86_64) archive_pin="$LINUX_ARCHIVE_PIN" files="$LINUX_FILES" ;;
    windows-x86_64) archive_pin="$WINDOWS_ARCHIVE_PIN" files="$WINDOWS_FILES" ;;
    *) echo "unknown system: $system" >&2 && exit 1 ;;
esac

downloads="$root/.cache/downloads"
out="$root/.cache/models/$system"
mkdir -p "$downloads" "$out"

# matches <file> <sha256> <size>
matches() {
    [[ -f "$1" && "$(stat -c %s "$1")" == "$3" ]] && echo "$2  $1" | sha256sum --check --status
}

# download <url> <path> <sha256> <size>
download() {
    if matches "$2" "$3" "$4"; then
        return
    fi
    echo "downloading $1"
    curl --fail --location --retry 3 --proto '=https' --proto-redir '=https' --max-filesize "$4" \
        --output "$2.part" "$1"
    if ! matches "$2.part" "$3" "$4"; then
        echo "wrong size or SHA-256: $1" >&2
        rm -f "$2.part"
        exit 1
    fi
    mv "$2.part" "$2"
}

read -r sha size name <<<"$archive_pin"
archive="$downloads/$name"
download "$ORT_RELEASE/$name" "$archive" "$sha" "$size"
folder="${name%.zip}"
folder="${folder%.tgz}"

while read -r sha size name entry; do
    [[ -z "$sha" ]] && continue
    if matches "$out/$name" "$sha" "$size"; then
        continue
    fi
    # Only the one entry, to stdout: nothing else in the archive touches the disk.
    if [[ "$archive" == *.zip ]]; then
        unzip -p "$archive" "$folder/$entry" >"$out/$name"
    else
        # The Linux archive names its entries with or without a leading "./".
        tar --extract --gzip --to-stdout --wildcards --file "$archive" "*$folder/$entry" >"$out/$name"
    fi
    matches "$out/$name" "$sha" "$size" || { echo "wrong file in the archive: $entry" >&2; exit 1; }
done <<<"$files"

read -r sha size name <<<"$MODEL_PIN"
download "$MODEL_URL" "$out/$name" "$sha" "$size"
read -r sha size name <<<"$MODEL_LICENSE_PIN"
download "$MODEL_LICENSE_URL" "$out/$name" "$sha" "$size"
echo "models for $system in $out"
