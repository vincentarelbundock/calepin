#!/bin/sh
# Assemble the Typst Universe package from the library that the CLI installs in
# a project. Usage: make-typst-package.sh <calepin binary> <destination>
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
calepin=$1
destination=$2
manifest=$(ls -d "$root"/packages/calepin/*/ | sort -V | tail -n 1)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
: > "$work/empty.typ"
(cd "$work" && "$calepin" compile --quiet empty.typ)

mkdir -p "$destination"
cp -R "$work/.calepin/runtime/." "$destination/"
# The package has no project, so it takes the version without one.
cp "$root/calepin/src/assets/typst-runtime/active.typ" "$destination/"
cp "$manifest/typst.toml" "$manifest/README.md" "$manifest/LICENSE" "$destination/"
