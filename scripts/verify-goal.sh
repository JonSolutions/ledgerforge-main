#!/usr/bin/env bash
set -Eeuo pipefail

external_verifier="$HOME/rust-portfolio/control/ledgerforge/verify-goal.sh"
[[ -x "$external_verifier" ]] || {
  printf '%s
' 'ERROR: Protected external verifier is unavailable' >&2
  exit 1
}
exec "$external_verifier" "$PWD"
