#!/bin/sh
# ZeroCall local audit: cargo-audit (RustSec) + license gate + gitleaks.
#
# Reproducible and honest about what did not run:
#   exit 0  every selected check ran and passed
#   exit 1  a check ran and found something (or errored)
#   exit 2  a check could not run (tool missing) -- NOT_RUN, never a pass
#
# Nothing is installed silently and nothing is downloaded via curl.
#   scripts/audit.sh [--only cargo-audit|licenses|secrets] [--offline]
#                    [--working-tree] [--install-cargo-audit]
#
# --offline            cargo audit uses the cached advisory DB only
#                      (fails if none is cached; default fetches/updates it)
# --working-tree       also scan untracked/working-tree files with gitleaks
# --install-cargo-audit
#                      explicitly install the pinned cargo-audit from
#                      crates.io (cargo install --locked) if missing.
#                      gitleaks is never auto-installed; install it from
#                      your package manager / official release, pinned:
#                      GITLEAKS_VERSION below matches CI.
set -u

CARGO_AUDIT_VERSION="0.23.0"
GITLEAKS_VERSION="8.30.1"

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(dirname -- "$SCRIPT_DIR")

ONLY=""
OFFLINE=0
WORKING_TREE=0
INSTALL_CARGO_AUDIT=0
while [ $# -gt 0 ]; do
  case "$1" in
    --only)
      [ $# -ge 2 ] || { echo "error: --only needs cargo-audit|secrets" >&2; exit 2; }
      ONLY="$2"; shift 2 ;;
    --offline) OFFLINE=1; shift ;;
    --working-tree) WORKING_TREE=1; shift ;;
    --install-cargo-audit) INSTALL_CARGO_AUDIT=1; shift ;;
    -h|--help)
      sed -n '2,25p' "$0" | sed 's/^# \{0,1\}//'
      exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; exit 2 ;;
  esac
done
case "$ONLY" in
  ""|cargo-audit|licenses|secrets) ;;
  *) echo "error: --only must be cargo-audit, licenses or secrets" >&2; exit 2 ;;
esac

FAILED=0
NOT_RUN=0

run_cargo_audit() {
  echo "== cargo-audit (pinned ${CARGO_AUDIT_VERSION}, --deny warnings) =="
  if ! command -v cargo >/dev/null 2>&1; then
    echo "NOT_RUN cargo-audit: cargo not found on PATH (install Rust via rustup)"
    NOT_RUN=1
    return
  fi
  if ! cargo audit --version >/dev/null 2>&1; then
    if [ "$INSTALL_CARGO_AUDIT" -eq 1 ]; then
      echo "installing cargo-audit ${CARGO_AUDIT_VERSION} from crates.io (--locked)..."
      if ! cargo install cargo-audit --locked --version "$CARGO_AUDIT_VERSION"; then
        echo "FAIL cargo-audit: pinned install failed"
        FAILED=1
        return
      fi
    else
      echo "NOT_RUN cargo-audit: cargo-audit not installed."
      echo "  install pinned: cargo install cargo-audit --locked --version ${CARGO_AUDIT_VERSION}"
      echo "  or re-run with --install-cargo-audit"
      NOT_RUN=1
      return
    fi
  fi
  cargo audit --version || true
  if [ ! -f "$ROOT/Cargo.lock" ]; then
    echo "FAIL cargo-audit: $ROOT/Cargo.lock missing (nothing to audit)"
    FAILED=1
    return
  fi
  # Advisory DB fetch/update is cargo-audit's own network use; --offline
  # restricts it to the local cache. --deny warnings also fails on
  # unmaintained/yanked/unsound warnings, not only vulnerabilities.
  if [ "$OFFLINE" -eq 1 ]; then
    (cd "$ROOT" && cargo audit --deny warnings --no-fetch)
  else
    (cd "$ROOT" && cargo audit --deny warnings)
  fi
  status=$?
  if [ "$status" -eq 0 ]; then
    echo "PASS cargo-audit: no vulnerabilities or warnings in Cargo.lock"
  else
    echo "FAIL cargo-audit: exit $status (see findings above)"
    FAILED=1
  fi
}

run_license_check() {
  echo "== license gate (allowlisted SPDX only, RG-02/RG-09) =="
  if ! command -v python3 >/dev/null 2>&1; then
    echo "NOT_RUN licenses: python3 not found on PATH"
    NOT_RUN=1
    return
  fi
  if ! command -v cargo >/dev/null 2>&1; then
    echo "NOT_RUN licenses: cargo not found on PATH (cargo metadata needed)"
    NOT_RUN=1
    return
  fi
  if python3 "$ROOT/scripts/check_licenses.py" --root "$ROOT"; then
    echo "PASS licenses"
  else
    status=$?
    if [ "$status" -eq 2 ]; then
      echo "NOT_RUN licenses: check could not run (see above)"
      NOT_RUN=1
    else
      echo "FAIL licenses: exit $status (see findings above)"
      FAILED=1
    fi
  fi
}

run_secret_scan() {
  echo "== secret scan (gitleaks, CI pins ${GITLEAKS_VERSION}, redacted) =="
  if ! command -v gitleaks >/dev/null 2>&1; then
    echo "NOT_RUN secret-scan: gitleaks not found on PATH."
    echo "  install pinned gitleaks ${GITLEAKS_VERSION} via your package"
    echo "  manager or the official release; this script never curls binaries."
    NOT_RUN=1
    return
  fi
  gitleaks version || true
  scan_failed=0
  if [ -d "$ROOT/.git" ]; then
    # Full-history scan; --redact keeps any found secret out of the output.
    if ! gitleaks git --redact --no-banner --exit-code 1 "$ROOT"; then
      scan_failed=1
    fi
  else
    echo "note: $ROOT/.git not found; history scan skipped, scanning files only"
    if ! gitleaks dir --redact --no-banner --exit-code 1 "$ROOT"; then
      scan_failed=1
    fi
  fi
  if [ "$WORKING_TREE" -eq 1 ] && [ -d "$ROOT/.git" ]; then
    echo "-- working-tree scan (includes untracked files) --"
    if ! gitleaks dir --redact --no-banner --exit-code 1 "$ROOT"; then
      scan_failed=1
    fi
  fi
  if [ "$scan_failed" -eq 0 ]; then
    echo "PASS secret-scan: no secrets found (redacted output)"
  else
    echo "FAIL secret-scan: findings above (redacted); rotate anything real"
    FAILED=1
  fi
}

case "$ONLY" in
  cargo-audit) run_cargo_audit ;;
  licenses) run_license_check ;;
  secrets) run_secret_scan ;;
  *) run_cargo_audit; run_license_check; run_secret_scan ;;
esac

echo "== summary =="
if [ "$FAILED" -eq 1 ]; then
  echo "RESULT: FAIL"
  exit 1
fi
if [ "$NOT_RUN" -eq 1 ]; then
  echo "RESULT: NOT_RUN (a check could not run; this is not a pass)"
  exit 2
fi
echo "RESULT: PASS"
exit 0
