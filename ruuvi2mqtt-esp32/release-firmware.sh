#!/usr/bin/env bash
# Downloads a release's firmware for `make ota REF=v<version>` and
# `make flash REF=v<version>`, with run-artifact.sh's file names. Strips the
# image's signature: the Makefile signs the image with the board's key.
#
#   release-firmware.sh <chip> <tag> <dir>
#
# ESPSECURE names espsecure, GITHUB_REPO the repository, by default the
# checkout's.
set -euo pipefail

die() {
  echo "$*" >&2
  exit 1
}

[[ $# -eq 3 ]] || die "Usage: release-firmware.sh <chip> <tag> <dir>"
chip=$1 tag=$2 dir=$3
command -v gh >/dev/null || die "gh not found: REF=$tag needs the GitHub CLI"
command -v jq >/dev/null || die "jq not found: REF=$tag needs jq"
[[ -n ${ESPSECURE:-} ]] || die "ESPSECURE must name espsecure"
repo=${GITHUB_REPO:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}
key=$(dirname "$0")/release-public-key.pem

rm -rf "$dir"
mkdir -p "$dir"
gh release view "$tag" --repo "$repo" --json tagName >/dev/null 2>&1 ||
  die "No release $tag in $repo"
gh release download "$tag" --repo "$repo" --pattern esp32-manifest.json --dir "$dir" 2>/dev/null ||
  die "No firmware in $repo's release $tag: the releases have it from v1.10.0"
manifest=$dir/esp32-manifest.json
jq -e --arg chip "$chip" '.chips | has($chip)' "$manifest" >/dev/null ||
  die "No $chip firmware in $repo's release $tag, only $(jq -r '.chips | keys | join(", ")' "$manifest")"

asset() {
  local name
  name=$(jq -er --arg chip "$chip" --arg part "$1" '.chips[$chip][$part].name' "$manifest")
  gh release download "$tag" --repo "$repo" --pattern "$name" --output "$dir/$2" ||
    die "Can't download $name from $repo's release $tag"
}
asset image firmware.bin
asset bootloader bootloader.bin
asset partition_table partitions.bin
jq --arg chip "$chip" '.chips[$chip]
  | {bootloader: {offset: .bootloader.offset},
     partition_table: {offset: .partition_table.offset},
     partitions}' "$manifest" >"$dir/flash.json"

"$ESPSECURE" verify-signature --version 2 --keyfile "$key" "$dir/firmware.bin" >"$dir/verify.log" 2>&1 ||
  die "The $chip image of $repo's release $tag isn't signed with the project's key ($key): $(cat "$dir/verify.log")"
# The signature sector is the image's last 4 KB.
size=$(wc -c <"$dir/firmware.bin")
head -c $((size - 4096)) "$dir/firmware.bin" >"$dir/firmware-unsigned.bin"
echo "The $chip firmware of $repo's release $tag"
