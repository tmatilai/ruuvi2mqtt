#!/usr/bin/env bash
# Downloads the firmware artifact of a ref's CI run for `make ota REF=` and
# `make flash REF=`.
#
#   run-artifact.sh <chip> <ref> <dir>
#
# GITHUB_REPO names the repository, by default the checkout's.
set -euo pipefail

die() {
  echo "$*" >&2
  exit 1
}

[[ $# -eq 3 ]] || die "Usage: run-artifact.sh <chip> <ref> <dir>"
chip=$1 ref=$2 dir=$3
command -v gh >/dev/null || die "gh not found: REF= downloads the CI run's artifact with the GitHub CLI"
repo=${GITHUB_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}

# Where to start CI if the commit has no run.
branch=
if [[ $ref =~ ^(refs/)?pull/([0-9]+)(/head)?$ ]]; then
  pr=${BASH_REMATCH[2]}
  read -r commit head_repo branch < <(gh api "repos/$repo/pulls/$pr" \
    --jq '.head.sha + " " + (.head.repo.full_name // "-") + " " + .head.ref' 2>/dev/null) ||
    die "No pull request $pr in $repo"
  # CI can't run on a fork's branch.
  [[ $head_repo == "$repo" ]] ||
    die "Pull request $pr is from a fork: REF= takes only CI's runs of $repo's own branches"
  missing="No commit $commit in $repo"
# The checkout's git first, so that HEAD and a branch mean the checkout's.
elif local=$(git rev-parse --verify --quiet --end-of-options "$ref^{commit}" 2>/dev/null); then
  commit=$local
  missing="Commit $local isn't in $repo: push it first"
  if [[ $ref == HEAD ]]; then
    branch=$(git symbolic-ref --short --quiet HEAD) || true
  elif git show-ref --verify --quiet "refs/heads/$ref"; then
    branch=$ref
  fi
else
  commit=$ref branch=$ref
  missing="No commit $ref in the checkout or in $repo"
fi
read -r sha subject < <(gh api "repos/$repo/commits/$commit" \
  --jq '.sha + " " + (.commit.message | split("\n")[0])' 2>/dev/null) ||
  die "$missing"

# Not a pull request's run: it builds the merge with the base branch, and the
# board would report that merge commit.
find_run() {
  gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$sha" \
    --jq "[.workflow_runs[] | select(.head_repository.full_name == \"$repo\")
           | select(.event == \"push\" or .event == \"workflow_dispatch\")]
          | sort_by(.created_at) | last | .id // empty"
}

run=$(find_run)
if [[ -z $run ]]; then
  [[ -n $branch && $(gh api "repos/$repo/branches/$branch" --jq .commit.sha 2>/dev/null) == "$sha" ]] ||
    die "No CI run of $repo for $sha. REF= takes CI's runs of the pushes to main and its manual runs, and starts a manual run on a branch whose head is the commit."
  gh workflow run ci.yml --repo "$repo" --ref "$branch" >/dev/null
  echo "Started CI on $branch"
  for _ in {1..30}; do
    sleep 2
    run=$(find_run)
    [[ -z $run ]] || break
  done
  [[ -n $run ]] || die "CI's run on $branch didn't appear in a minute: see https://github.com/$repo/actions/workflows/ci.yml"
fi
url=https://github.com/$repo/actions/runs/$run

if [[ $(gh api "repos/$repo/actions/runs/$run" --jq .status) != completed ]]; then
  echo "Waiting for CI to finish: $url"
  gh run watch "$run" --repo "$repo" --interval 30 >/dev/null
fi
# A failed run can still have uploaded the firmware.
conclusion=$(gh api "repos/$repo/actions/runs/$run" --jq .conclusion)
[[ $conclusion == success ]] || die "CI's run of ${sha:0:7} ended in $conclusion, not success: $url"

rm -rf "$dir"
gh run download "$run" --repo "$repo" --name "firmware-$chip" --dir "$dir" 2>/dev/null ||
  die "No $chip firmware in $url: CI builds it for esp32c5, esp32c6 and esp32s3, and GitHub deletes it after 30 days"
[[ -f $dir/firmware-unsigned.bin ]] ||
  die "No unsigned image in the $chip firmware of $url"
echo "The $chip artifact of ${sha:0:7} ($subject), from $url"
