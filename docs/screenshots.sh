#!/bin/bash

# Refreshes the screenshots the README and docs/ show: replaces each file in
# docs/images/ with the file of the same name in CI's screenshots artifact
# (Infodock_v<version>_screenshots), from the latest successful CI run on master
# or from the run given. Needs the GitHub CLI (gh), signed in. Runs in Git Bash
# on Windows too.

set -euo pipefail

usage() {
  cat <<'EOF'
Usage: docs/screenshots.sh [run-id]

Replaces each file in docs/images/ with the file of the same name in the
screenshots artifact of a CI run: the latest successful run on master, or the
run whose id is given (the number in the run's address). A file the artifact
lacks is named and left as it is. To show another screenshot, copy it from the
artifact into docs/images/ first. The artifacts are kept for 14 days.
EOF
}

case "${1:-}" in
  -h | --help)
    usage
    exit 0
    ;;
esac
if [ "$#" -gt 1 ]; then
  usage >&2
  exit 2
fi

cd "$(dirname "$0")/.."
images="docs/images"

run="${1:-}"
if [ -z "$run" ]; then
  run=$(gh run list --workflow ci.yml --branch master --status success --limit 1 \
    --json databaseId --jq '.[0].databaseId // empty')
  if [ -z "$run" ]; then
    echo "No successful CI run on master." >&2
    exit 1
  fi
fi

download=$(mktemp -d)
trap 'rm -rf "$download"' EXIT
if ! gh run download "$run" --pattern '*_screenshots' --dir "$download"; then
  echo "Run $run has no screenshots to download: they may have expired." >&2
  exit 1
fi
# A pattern puts each artifact in a folder of its name.
shopt -s nullglob
artifacts=("$download"/*_screenshots)
if [ "${#artifacts[@]}" -ne 1 ]; then
  echo "Expected one screenshots artifact in run $run, found ${#artifacts[@]}." >&2
  exit 1
fi
artifact="${artifacts[0]}"
echo "From $(basename "$artifact") (run $run):"

missing=0
for file in "$images"/*; do
  name=$(basename "$file")
  if [ -f "$artifact/$name" ]; then
    cp "$artifact/$name" "$file"
    echo "  $name"
  else
    echo "  $name: not in the artifact, left as it is" >&2
    missing=1
  fi
done
exit "$missing"
