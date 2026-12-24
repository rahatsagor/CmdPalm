#!/bin/bash
# Print GitHub job outputs. Only positively identified development changes
# may omit jobs. A missing base (e.g. after a force push) gets every check.
set -euo pipefail

full() {
  printf '%s\n' core=true web=true app=true release=true
  exit 0
}

[[ "${SELECTIVE:-}" == true ]] || full
[[ "${BASE_SHA:-}" =~ ^[0-9a-f]{40}$ && "${HEAD_SHA:-}" =~ ^[0-9a-f]{40}$ ]] || full
case "${GITHUB_EVENT_NAME:-}" in
  push)
    [[ "${GITHUB_REF:-}" == refs/heads/main ]] || full
    range="$BASE_SHA..$HEAD_SHA" ;;
  pull_request) range="$BASE_SHA...$HEAD_SHA" ;;
  *) full ;;
esac

files="$(mktemp)"
trap 'rm -f "$files"' EXIT
# Include both sides of renames and every path, even with unusual filenames.
git diff --no-renames --name-only -z "$range" -- > "$files" || full
core=false web=false app=false
while IFS= read -r -d '' path; do
  case "$path" in
    docs/*|.github/ISSUE_TEMPLATE/*|.github/PULL_REQUEST_TEMPLATE/*|.github/PULL_REQUEST_TEMPLATE.md) continue ;;
    */*) ;;
    *.md) continue ;;
  esac
  case "$path" in
    # Wire format, shared message handling and integration boundaries.
    core/src/protocol.rs|core/src/api.rs|core/src/session.rs|core/src/server.rs|web/src/lib/protocol.ts|web/src/lib/connection.ts)
      core=true web=true app=true ;;
    web/src/*|web/test/*|web/public/*|web/index.html) web=true ;;
    apple/*.swift) app=true ;;
    core/src/*|core/tests/*|core/examples/*) core=true app=true ;;
    # Build inputs, dependencies, workflows, packaging and unknown files.
    *) full ;;
  esac
done < "$files"
[[ "$core" == true || "$web" == true || "$app" == true ]] || full
printf 'core=%s\nweb=%s\napp=%s\nrelease=false\n' "$core" "$web" "$app"
