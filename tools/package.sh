#!/usr/bin/env bash
# Makes the folder an operator drops into Bridge's directors folder, and an archive of it.
#   tools/package.sh linux-x86_64|windows-x86_64 <built program>
# Run tools/fetch-models.sh for the system first.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
system="${1:?system}"
program="${2:?built program}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/Cargo.toml" | head -1)"
name="moonbase-podcast-$version-$system"
dist="$root/dist"
dir="$dist/$name"
models="$root/.cache/models/$system"

rm -rf "$dir"
mkdir -p "$dir/models"
cp "$program" "$dir/"
cp "$models"/* "$dir/models/"
cp "$root/LICENSE-MIT" "$root/LICENSE-APACHE" "$root/THIRD-PARTY-NOTICES.txt" "$dir/"
cp "$root/packaging/README.txt" "$dir/"
# The package names only the program it holds: the standard wants every `run` program to exist.
python3 -I - "$root/manifest.json" "$dir/manifest.json" "$system" <<'PY'
import json, sys
source, target, system = sys.argv[1:]
with open(source, encoding="utf-8") as file:
    manifest = json.load(file)
manifest["run"] = {system: manifest["run"][system]}
with open(target, "w", encoding="utf-8") as file:
    json.dump(manifest, file, ensure_ascii=False, indent=2)
    file.write("\n")
PY

cd "$dist"
case "$system" in
    windows-*)
        sed -i 's/$/\r/' "$dir/README.txt"
        rm -f "$name.zip"
        zip -qr "$name.zip" "$name"
        ls -l "$name.zip"
        ;;
    *)
        chmod 755 "$dir/$(basename "$program")"
        tar -czf "$name.tar.gz" "$name"
        ls -l "$name.tar.gz"
        ;;
esac
du -sh "$name"
