#!/bin/bash
# Copies the claude 2.1.326 check transcripts into public fixtures: drops the
# hook and commands_changed events (the operator's own setup), trims system/init to the fields the
# adapter reads, and rewrites home paths. Rerun: scrub.sh <raw dir>.
set -euo pipefail
src=${1:?raw claude-p-checks dir}
here=$(cd "$(dirname "$0")" && pwd)
for f in fx1-basic fx2-schema-invalid fx5-sigterm fx6-maxturns; do
  jq -c '
    select(.type != "system" or ((.subtype | startswith("hook_")) or .subtype == "commands_changed" | not))
    | if .type == "system" and .subtype == "init"
      then {type, subtype, session_id, model, tools: [.tools[] | select(startswith("mcp__") | not)], permissionMode, claude_code_version, uuid}
      else . end' "$src/$f.jsonl" \
  | sed -E 's#/home/[A-Za-z0-9_-]+#/home/user#g; s#-home-[A-Za-z0-9_]+-#-home-user-#g' \
  > "$here/$f.jsonl"
done
if grep -l -i -E "$(id -un)" "$here"/*.jsonl; then echo "scrub left the user name" >&2; exit 1; fi
