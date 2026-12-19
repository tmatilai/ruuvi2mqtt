#!/usr/bin/env bash
# Prints a firmware build's flash layout as JSON, for the CI run's artifact and
# the releases: the offsets of the bootloader and the partition table, and each
# partition's offset and size, in bytes.
#
#   flash-layout.sh <sdkconfig.h> <partitions.csv>
set -euo pipefail

die() {
  echo "$*" >&2
  exit 1
}

[[ $# -eq 2 ]] || die "Usage: flash-layout.sh <sdkconfig.h> <partitions.csv>"
sdkconfig=$1 csv=$2

option() {
  sed -n "s/^#define $1 //p" "$sdkconfig"
}
bootloader=$(option CONFIG_BOOTLOADER_OFFSET_IN_FLASH)
table=$(option CONFIG_PARTITION_TABLE_OFFSET)
[[ $bootloader =~ ^0x[0-9a-fA-F]+$ && $table =~ ^0x[0-9a-fA-F]+$ ]] ||
  die "$sdkconfig needs CONFIG_BOOTLOADER_OFFSET_IN_FLASH and CONFIG_PARTITION_TABLE_OFFSET in hex"

partitions=$(
  while IFS=, read -r name _ _ offset size _ || [[ -n $name ]]; do
    name=${name//[[:space:]]/} offset=${offset//[[:space:]]/} size=${size//[[:space:]]/}
    [[ -n $name && $name != \#* ]] || continue
    [[ $offset =~ ^0x[0-9a-fA-F]+$ && $size =~ ^0x[0-9a-fA-F]+$ ]] ||
      die "$csv: partition $name needs its offset and its size in hex"
    echo "$name $((offset)) $((size))"
  done <"$csv" |
    jq -Rn '[inputs | split(" ")
             | {key: .[0], value: {offset: (.[1] | tonumber), size: (.[2] | tonumber)}}]
            | from_entries'
)

jq -n --argjson bootloader $((bootloader)) --argjson table $((table)) --argjson partitions "$partitions" \
  '{bootloader: {offset: $bootloader}, partition_table: {offset: $table}, partitions: $partitions}'
