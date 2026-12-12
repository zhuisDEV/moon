#!/bin/sh
# Each test links this executable into its own temporary directory.
set -eu
printf '%s\n' "$*" >> "$0.calls"
call=$(awk 'END {print NR}' "$0.calls")
{
  IFS= read -r expected
  IFS= read -r status
  if [ "$*" != "$expected" ]; then
    echo 'unexpected gateway command' >&2
    exit 99
  fi
  cat
  exit "$status"
} < "$0.$call"
