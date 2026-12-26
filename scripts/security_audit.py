#!/usr/bin/env python3
"""ZeroCall security audit checks (RG-02/RG-09 evidence, local).

Static + supply-chain checks that can run without network or credentials.
Every check reports pass / fail / not_run with file:line evidence;
not_run is never a pass. Known open defects (docs/defect-register.md)
make this script exit 1 today -- that is the honest result, not a bug
in the script: fix the defect, not the check.

Checks:
  core-unsafe        no unsafe blocks/fns/impls in zerocall-core and
                     #![forbid(unsafe_code)] present (ZC-012/P06)
  core-surface       no network/process/eval surface in Rust core or the
                     Python facade (ZC-002/ZC-005/ZC-010)
  ffi-gold-default   PyO3 fit/evaluate must not default label_source to
                     "gold" (ADR-010/L05; defect ZC-D04)
  ffi-scope-coercion scope_from must not silently coerce wrong-typed
                     scope fields to "1" (defect ZC-D07)
  ffi-unwrap         unwrap()/expect()/panic! in the FFI adapter (P06)
  dependencies       core deps allowlist, zero mandatory Python deps
                     (ZC-015), pyproject license Apache-2.0
  secret-patterns    tracked files scanned for credential shapes
                     (locations only, values never printed)
  licenses           scripts/check_licenses.py (needs cargo metadata)
  cargo-audit        cargo audit --deny warnings, offline DB only
                     unless --online-audit (needs cargo-audit + DB)
  gitleaks           full-history scan if gitleaks is installed

Usage:
    python3 scripts/security_audit.py [--json-out PATH] [--online-audit]
                                      [--skip-external]
Exit 0 = all checks pass, 1 = a check failed, 2 = no failure but at
least one check could not run (not_run is not a pass).
"""
import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

SURFACE_PATTERNS = [
    (r"\bTcpStream\b|\bUdpSocket\b|\bTcpListener\b", "network socket"),
    (r"std::process|process::Command|Command::new", "process spawn"),
    (r"\breqwest\b|\bhyper\b|\bcurl\b|\bureq\b", "http client"),
    (r"https?://", "url literal"),
    (r"\beval\s*\(|\bexec\s*\(|__import__|os\.system|subprocess|socket",
     "dynamic execution / network (python)"),
    (r"std::fs|File::create|OpenOptions", "filesystem write surface (core)"),
]
SECRET_PATTERNS = [
    (r"-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----", "private key"),
    (r"\bAKIA[0-9A-Z]{16}\b", "aws access key id shape"),
    (r"\bgh[pousr]_[A-Za-z0-9]{36,}\b", "github token shape"),
    (r"\bsk-[A-Za-z0-9]{32,}\b", "api key shape"),
    (r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b", "slack token shape"),
]
CORE_DEP_ALLOWLIST = {"serde", "serde_json", "sha2"}


def iter_files(*globs):
    out = []
    for g in globs:
        out.extend(sorted(ROOT.glob(g)))
    return [p for p in out if p.is_file()]


def grep_files(files, patterns, skip_comment_only=True):
    """Return [{file, line, what}] for pattern hits (no matched text)."""
    hits = []
    for path in files:
        try:
            lines = path.read_text(encoding="utf-8", errors="replace") \
                .splitlines()
        except OSError:
            continue
        for i, line in enumerate(lines, 1):
            stripped = line.strip()
            if skip_comment_only and (stripped.startswith("//")
                                      or stripped.startswith("#")):
                continue
            for pattern, what in patterns:
                if re.search(pattern, line):
                    hits.append({"file": str(path.relative_to(ROOT)),
                                 "line": i, "what": what})
                    break
    return hits


def check(name, status, detail, findings=None):
    return {"name": name, "status": status, "detail": detail,
            "findings": findings or []}


def find_tool(name):
    found = shutil.which(name)
    if found:
        return found
    candidate = Path.home() / ".cargo" / "bin" / name
    return str(candidate) if candidate.exists() else None


def run_external(argv, timeout=300):
    try:
        proc = subprocess.run(argv, capture_output=True, text=True,
                              timeout=timeout, cwd=ROOT)
        return proc.returncode, (proc.stdout + proc.stderr)[-4000:]
    except (OSError, subprocess.TimeoutExpired) as exc:
        return None, f"could not run: {exc}"


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--json-out", default=None)
    parser.add_argument("--online-audit", action="store_true",
                        help="allow cargo-audit to fetch/update advisory DB")
    parser.add_argument("--skip-external", action="store_true",
                        help="skip licenses/cargo-audit/gitleaks (not_run)")
    args = parser.parse_args(argv)

    core_src = iter_files("crates/zerocall-core/src/*.rs")
    ffi_src = iter_files("crates/zerocall-python/src/*.rs")
    py_src = iter_files("python/zerocall/*.py")
    checks = []

    # core-unsafe
    unsafe_hits = grep_files(core_src, [
        (r"\bunsafe\s*\{", "unsafe block"),
        (r"\bunsafe\s+(fn|impl|trait)\b", "unsafe fn/impl/trait"),
    ])
    lib_rs = (ROOT / "crates/zerocall-core/src/lib.rs").read_text(
        encoding="utf-8", errors="replace")
    forbid = "#![forbid(unsafe_code)]" in lib_rs
    checks.append(check(
        "core-unsafe",
        "pass" if forbid and not unsafe_hits else "fail",
        f"forbid(unsafe_code)={'present' if forbid else 'MISSING'}; "
        f"{len(unsafe_hits)} unsafe construct(s) in core src",
        unsafe_hits))

    # core-surface (filesystem pattern only applies to Rust core)
    surface = grep_files(core_src, SURFACE_PATTERNS)
    surface += grep_files(py_src, SURFACE_PATTERNS[:5])
    checks.append(check(
        "core-surface",
        "pass" if not surface else "fail",
        "no network/process/eval/url/filesystem-write surface in core "
        "or Python facade" if not surface else
        f"{len(surface)} surface hit(s) need review",
        surface))

    # ffi-gold-default (ZC-D04)
    gold = grep_files(ffi_src, [
        (r'label_source\s*=\s*"gold"', "FFI label_source defaults to gold")],
        skip_comment_only=False)
    checks.append(check(
        "ffi-gold-default",
        "pass" if not gold else "fail",
        "no gold default at FFI layer" if not gold else
        "direct _native callers get gold provenance by default, "
        "bypassing ADR-010 (defect ZC-D04)",
        gold))

    # ffi-scope-coercion (ZC-D07)
    coercion = grep_files(ffi_src, [
        (r'unwrap_or_else\(\|\|\s*"1"\.to_string\(\)\)',
         "wrong-typed scope field coerced to \"1\"")],
        skip_comment_only=False)
    checks.append(check(
        "ffi-scope-coercion",
        "pass" if not coercion else "fail",
        "scope fields strictly typed" if not coercion else
        "schema_version/policy_revision wrong type silently becomes "
        "\"1\" (defect ZC-D07)",
        coercion))

    # ffi-unwrap
    unwraps = grep_files(ffi_src, [
        (r"\.unwrap\(\)", "unwrap in FFI adapter"),
        (r"\.expect\(", "expect in FFI adapter"),
        (r"\bpanic!\s*\(", "panic! in FFI adapter"),
    ], skip_comment_only=False)
    checks.append(check(
        "ffi-unwrap",
        "pass" if not unwraps else "fail",
        "no unwrap/expect/panic in FFI adapter" if not unwraps else
        f"{len(unwraps)} panic-capable call(s) in FFI adapter; a panic "
        "crossing PyO3 surfaces as PanicException, not a typed error",
        unwraps))

    # dependencies
    dep_findings = []
    core_toml = (ROOT / "crates/zerocall-core/Cargo.toml").read_text(
        encoding="utf-8", errors="replace")
    deps_section = core_toml.split("[dependencies]", 1)[-1]
    deps_section = re.split(r"^\[", deps_section, flags=re.M)[0]
    core_deps = set(re.findall(r"^([A-Za-z0-9_-]+)\s*=", deps_section,
                               flags=re.M))
    extra = core_deps - CORE_DEP_ALLOWLIST
    if extra:
        dep_findings.append({"file": "crates/zerocall-core/Cargo.toml",
                             "line": 0,
                             "what": f"non-allowlisted core deps {sorted(extra)}"})
    try:
        import tomllib
        pyproject = tomllib.loads(
            (ROOT / "pyproject.toml").read_text(encoding="utf-8"))
        py_deps = pyproject.get("project", {}).get("dependencies", None)
        if py_deps != []:
            dep_findings.append({"file": "pyproject.toml", "line": 0,
                                 "what": f"mandatory python deps {py_deps!r}"})
        lic = pyproject.get("project", {}).get("license", {})
        lic_text = lic.get("text") if isinstance(lic, dict) else lic
        if lic_text != "Apache-2.0":
            dep_findings.append({"file": "pyproject.toml", "line": 0,
                                 "what": f"license {lic_text!r} != Apache-2.0"})
    except (OSError, ValueError) as exc:
        dep_findings.append({"file": "pyproject.toml", "line": 0,
                             "what": f"unparseable: {exc}"})
    checks.append(check(
        "dependencies",
        "pass" if not dep_findings else "fail",
        f"core deps {sorted(core_deps)}; python dependencies=[]; "
        "license Apache-2.0" if not dep_findings else
        "dependency/license findings below",
        dep_findings))

    # secret-patterns over tracked files (values never printed)
    secret_hits = []
    rc, listing = run_external(["git", "ls-files"], timeout=60) \
        if find_tool("git") else (None, "")
    if rc == 0:
        tracked = [ROOT / p for p in listing.splitlines() if p.strip()]
        tracked = [p for p in tracked if p.is_file()
                   and p.suffix not in {".so", ".pyd", ".whl", ".png",
                                        ".jpg", ".lock"}
                   and p.stat().st_size <= 1_000_000]
        # This script contains the patterns themselves; exclude it.
        tracked = [p for p in tracked
                   if p.name != "security_audit.py"]
        secret_hits = grep_files(tracked, SECRET_PATTERNS,
                                 skip_comment_only=False)
        checks.append(check(
            "secret-patterns",
            "pass" if not secret_hits else "fail",
            f"{len(tracked)} tracked text files scanned, "
            f"{len(secret_hits)} credential-shape hit(s) "
            "(locations only; rotate anything real)",
            secret_hits))
    else:
        checks.append(check("secret-patterns", "not_run",
                            "git ls-files unavailable"))

    # external supply-chain checks
    if args.skip_external:
        for name in ("licenses", "cargo-audit", "gitleaks"):
            checks.append(check(name, "not_run", "--skip-external"))
    else:
        cargo = find_tool("cargo")
        if cargo:
            env_path = str(Path(cargo).parent) + os.pathsep + \
                os.environ.get("PATH", "")
            try:
                proc = subprocess.run(
                    [sys.executable, str(ROOT / "scripts/check_licenses.py"),
                     "--root", str(ROOT)],
                    capture_output=True, text=True, timeout=300, cwd=ROOT,
                    env={**os.environ, "PATH": env_path})
                tail = (proc.stdout + proc.stderr).strip().splitlines()
                checks.append(check(
                    "licenses",
                    "pass" if proc.returncode == 0 else
                    "not_run" if proc.returncode == 2 else "fail",
                    tail[-1] if tail else f"exit {proc.returncode}"))
            except (OSError, subprocess.TimeoutExpired) as exc:
                checks.append(check("licenses", "not_run", str(exc)))
        else:
            checks.append(check("licenses", "not_run", "cargo not found"))

        audit_argv = None
        if cargo:
            rc, out = run_external([cargo, "audit", "--version"], timeout=60)
            if rc == 0:
                audit_argv = [cargo, "audit", "--deny", "warnings"]
                if not args.online_audit:
                    audit_argv.append("--no-fetch")
        if audit_argv:
            rc, out = run_external(audit_argv, timeout=300)
            checks.append(check(
                "cargo-audit",
                "pass" if rc == 0 else "fail" if rc is not None
                else "not_run",
                ("offline advisory DB; " if not args.online_audit
                 else "online advisory DB; ")
                + (out.strip().splitlines() or [f"exit {rc}"])[-1]))
        else:
            checks.append(check(
                "cargo-audit", "not_run",
                "cargo-audit not installed (pinned install: cargo "
                "install cargo-audit --locked --version 0.23.0)"))

        gitleaks = find_tool("gitleaks")
        if gitleaks:
            rc, out = run_external(
                [gitleaks, "git", "--redact", "--no-banner",
                 "--exit-code", "1", str(ROOT)], timeout=300)
            checks.append(check(
                "gitleaks",
                "pass" if rc == 0 else "fail" if rc is not None
                else "not_run",
                (out.strip().splitlines() or [f"exit {rc}"])[-1]))
        else:
            checks.append(check(
                "gitleaks", "not_run",
                "gitleaks not installed (CI pins 8.30.1); "
                "secret-patterns above is a weaker local substitute"))

    failed = [c["name"] for c in checks if c["status"] == "fail"]
    not_run = [c["name"] for c in checks if c["status"] == "not_run"]
    payload = {
        "kind": "security-audit",
        "classification": "measured",
        "measured_locally": True,
        "real_provider_evidence": False,
        "note": "Static/supply-chain checks on this tree. A fail here is "
                "an open defect (docs/defect-register.md), not a script "
                "error. not_run is never a pass.",
        "checks": checks,
        "summary": {
            "pass": [c["name"] for c in checks if c["status"] == "pass"],
            "fail": failed,
            "not_run": not_run,
        },
        "result": "FAIL" if failed else "NOT_RUN" if not_run else "PASS",
    }
    text = json.dumps(payload, indent=2)
    print(text)
    if args.json_out:
        Path(args.json_out).write_text(text + "\n", encoding="utf-8")
    return 1 if failed else 2 if not_run else 0


if __name__ == "__main__":
    sys.exit(main())
