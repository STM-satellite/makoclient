#!/usr/bin/env bash
# Fails a pull request that changes 1.8.9 or shared client code and has no successful 1.8.9 Grim run for its head commit.
# Env: GH_TOKEN, REPO, PR (number), HEAD_SHA, GRIM_RESULT (result of the grim job in this run).
# --classify reads file names on stdin and exits 0 when any of them needs the 1.8.9 run.
set -euo pipefail

needs_189() {
  local f
  while IFS= read -r f; do
    case "$f" in
      crates/mako-client-v774/src/*|crates/mako-physics-v774/*|crates/mako-world-v774/*|tools/anticheat-1211/*) ;;
      crates/mako-client/src/app.rs|crates/mako-client/src/net.rs|crates/mako-client/src/sim.rs|crates/mako-client/src/headless.rs|crates/mako-client/src/input.rs|crates/mako-client/src/bot.rs|crates/mako-client/src/bot/*|crates/mako-client/src/containers.rs) return 0 ;;
      crates/mako-client-survival/*|crates/mako-client-base/*|crates/mako-protocol/*|crates/mako-physics/*|crates/mako-world/*|crates/mako-inventory/*) return 0 ;;
      tools/anticheat/*|tools/anticheat-test.sh|tools/anticheat-shard.sh|tools/anticheat-merge.sh|tools/anticheat-guard.sh|tools/grim-server.sh|tools/grim-report.sh|.github/workflows/anticheat.yml) return 0 ;;
    esac
  done
  return 1
}

if [ "${1:-}" = "--classify" ]; then
  needs_189
  exit
fi

files="$(gh api --paginate "repos/$REPO/pulls/$PR/files" --jq '.[] | .filename, (.previous_filename // empty)')"
if ! needs_189 <<<"$files"; then
  echo "This pull request changes no 1.8.9 or shared client path. No 1.8.9 Grim run is needed."
  exit 0
fi

if [ "${GRIM_RESULT:-}" = success ]; then
  echo "The 1.8.9 Grim run of this run passed."
  exit 0
fi

if [ "${GRIM_RESULT:-}" = failure ]; then
  echo "::error::The 1.8.9 Grim run failed for this commit. See the grim job."
  exit 1
fi

for id in $(gh api "repos/$REPO/actions/workflows/anticheat.yml/runs?head_sha=$HEAD_SHA&event=pull_request&per_page=50" --jq '.workflow_runs[].id'); do
  if gh api "repos/$REPO/actions/runs/$id/jobs?per_page=100" --jq '.jobs[] | select(.name == "grim") | .conclusion' | grep -qx success; then
    echo "Run $id passed the 1.8.9 Grim run for commit $HEAD_SHA."
    exit 0
  fi
done

echo "::error::This pull request changes 1.8.9 or shared client code and has no passing 1.8.9 Grim run for its latest commit. Add the label 'anticheat' to run it. Merge only after this check is green."
exit 1
