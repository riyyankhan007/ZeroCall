#!/usr/bin/env python3
"""License gate (RG-02 / RG-09): every dependency license must be allowed.

Reads `cargo metadata --locked` (or --metadata-json FILE for offline
testing), checks that:
  * workspace packages declare Apache-2.0,
  * every other package declares a license expression using only the
    allowlisted SPDX ids below (missing/unknown/copyleft => FAIL),
  * the repo LICENSE file is the Apache License 2.0 text, and
  * pyproject.toml declares license Apache-2.0.

Expanding the allowlist is a founder decision, not a CI tweak: a failure
here means stop and review, not add the license and move on.
Exit 0 = pass, 1 = license failure, 2 = could not run.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ALLOWED_SPDX = {
    "Apache-2.0",
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Zlib",
    "BSL-1.0",
    "CC0-1.0",
    "Unicode-DFS-2016",
    "Unicode-3.0",
    "Unlicense",  # public-domain dedication (memchr: Unlicense OR MIT)
    "LLVM-exception",  # only as WITH exception on Apache-2.0 (target-lexicon)
}
OPERATORS = {"AND", "OR", "WITH", "(", ")"}


def check_expression(expression):
    """Return list of disallowed SPDX ids in a license expression."""
    if not expression or not isinstance(expression, str):
        return ["<missing>"]
    tokens = re.findall(r"\(|\)|[A-Za-z0-9.+-]+", expression)
    return [t for t in tokens if t not in OPERATORS and t not in ALLOWED_SPDX]


def check_metadata(metadata):
    workspace_ids = set(metadata.get("workspace_members", []))
    failures = []
    rows = []
    for package in metadata.get("packages", []):
        name, version = package.get("name"), package.get("version")
        license_expr = package.get("license")
        is_workspace = package.get("id") in workspace_ids
        rows.append((name, version, license_expr, is_workspace))
        if is_workspace:
            if license_expr != "Apache-2.0":
                failures.append(
                    f"workspace package {name} {version}: license "
                    f"{license_expr!r} != 'Apache-2.0'")
        else:
            bad = check_expression(license_expr)
            if bad:
                failures.append(
                    f"{name} {version}: license {license_expr!r} contains "
                    f"disallowed/missing SPDX ids {bad}")
    if not rows:
        failures.append("cargo metadata contained no packages")
    if not any(row[3] for row in rows):
        failures.append("cargo metadata contained no workspace packages")
    return rows, failures


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", default=str(Path(__file__).resolve().parent.parent))
    parser.add_argument("--metadata-json",
                        help="read cargo metadata JSON from this file instead "
                             "of running cargo (offline testing)")
    args = parser.parse_args(argv)
    root = Path(args.root)

    if args.metadata_json:
        try:
            metadata = json.loads(Path(args.metadata_json).read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            print(f"NOT_RUN license check: cannot read metadata: {exc}", file=sys.stderr)
            return 2
    else:
        try:
            proc = subprocess.run(
                ["cargo", "metadata", "--format-version", "1", "--locked",
                 "--manifest-path", str(root / "Cargo.toml")],
                capture_output=True, text=True, timeout=300)
        except (OSError, subprocess.TimeoutExpired) as exc:
            print(f"NOT_RUN license check: cargo metadata failed to run: {exc}",
                  file=sys.stderr)
            return 2
        if proc.returncode != 0:
            print("FAIL license check: cargo metadata --locked failed:\n"
                  + proc.stderr[-2000:], file=sys.stderr)
            return 1
        metadata = json.loads(proc.stdout)

    rows, failures = check_metadata(metadata)
    for name, version, license_expr, is_workspace in sorted(rows):
        kind = "workspace" if is_workspace else "dependency"
        print(f"{kind:10} {name} {version}: {license_expr}")

    license_file = root / "LICENSE"
    try:
        text = license_file.read_text(encoding="utf-8", errors="replace")
    except OSError:
        failures.append("LICENSE file missing")
    else:
        if "Apache License" not in text or "Version 2.0" not in text:
            failures.append("LICENSE file is not the Apache License 2.0 text")

    try:
        import tomllib
        pyproject = tomllib.loads(
            (root / "pyproject.toml").read_text(encoding="utf-8"))
        declared = pyproject.get("project", {}).get("license", {})
        declared_text = declared.get("text") if isinstance(declared, dict) else declared
        if declared_text != "Apache-2.0":
            failures.append(
                f"pyproject.toml project.license {declared_text!r} != 'Apache-2.0'")
    except (OSError, ValueError) as exc:
        failures.append(f"cannot verify pyproject.toml license: {exc}")

    if failures:
        for failure in failures:
            print(f"FAIL license check: {failure}", file=sys.stderr)
        return 1
    print(f"PASS license check: {len(rows)} packages, all licenses allowlisted")
    return 0


if __name__ == "__main__":
    sys.exit(main())
