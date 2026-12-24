#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 6 ]]; then
  echo "Usage: log-decision.sh <logfile> <phase> <decision> <why> <evidence> <result>" >&2
  exit 2
fi

logfile="$1"
shift

sanitize_cell() {
  local value="$1"
  # Flatten tabs/newlines/CRs to single spaces so each row stays one TSV record.
  value="${value//$'\r'/ }"
  value="${value//$'\n'/ }"
  value="${value//$'\t'/ }"
  # Guard against spreadsheet formula injection on leading =, +, -, or @.
  case "$value" in
    =*|+*|-*|@*) value="'$value" ;;
  esac
  printf '%s' "$value"
}

mkdir -p "$(dirname "$logfile")"
if [[ ! -s "$logfile" ]]; then
  printf 'ts\tphase\tdecision\twhy\tevidence\tresult\n' > "$logfile"
fi

ts="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
phase="$(sanitize_cell "$1")"
decision="$(sanitize_cell "$2")"
why="$(sanitize_cell "$3")"
evidence="$(sanitize_cell "$4")"
result="$(sanitize_cell "$5")"

printf '%s\t%s\t%s\t%s\t%s\t%s\n' "$ts" "$phase" "$decision" "$why" "$evidence" "$result" >> "$logfile"
