#!/usr/bin/env bash
# Downloads the unsigned image that CI made for a commit, for `make ota REF=`
# (README.md, CI's firmware).
#
#   ci-image.sh <chip> <ref> <file>
#
# <ref> names a commit that the checkout's git knows, such as HEAD, a branch or
# a SHA, or else one that GitHub knows. GITHUB_REPO names the repository, by
# default the checkout's.
set -euo pipefail

die() {
  echo "$*" >&2
  exit 1
}

[[ $# -eq 3 ]] || die "Usage: ci-image.sh <chip> <ref> <file>"
chip=$1 ref=$2 file=$3
command -v gh >/dev/null || die "gh not found: make ota REF= downloads CI's firmware with the GitHub CLI"
repo=${GITHUB_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}

# The checkout's git first, so that HEAD and a branch mean the checkout's.
commit=$ref
if local=$(git rev-parse --verify --quiet --end-of-options "$ref^{commit}" 2>/dev/null); then
  missing="Commit $local isn't in $repo: push it first"
  commit=$local
else
  missing="No commit $ref in the checkout or in $repo"
fi
read -r sha subject < <(gh api "repos/$repo/commits/$commit" \
  --jq '.sha + " " + (.commit.message | split("\n")[0])' 2>/dev/null) ||
  die "$missing"
# Only the repository's own runs: a fork's pull request runs the fork's code.
run=$(gh api "repos/$repo/actions/workflows/ci.yml/runs?head_sha=$sha" \
  --jq "[.workflow_runs[] | select(.head_repository.full_name == \"$repo\")]
        | sort_by(.created_at) | last | .id // empty")
[[ -n $run ]] ||
  die "No CI run of $repo for $sha. CI runs on the pushes to main and on the pull requests."
url=https://github.com/$repo/actions/runs/$run

if [[ $(gh api "repos/$repo/actions/runs/$run" --jq .status) != completed ]]; then
  echo "Waiting for CI to finish: $url"
  gh run watch "$run" --repo "$repo" --interval 30 >/dev/null
fi

dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
gh run download "$run" --repo "$repo" --name "firmware-$chip" --dir "$dir" 2>/dev/null ||
  die "No $chip firmware in $url: CI builds it for esp32c5, esp32c6 and esp32s3, and keeps it for 30 days"
[[ -f $dir/firmware-unsigned.bin ]] ||
  die "No unsigned image in the $chip firmware of $url"
mv "$dir/firmware-unsigned.bin" "$file"
echo "CI's $chip firmware of ${sha:0:7} ($subject), from $url"
