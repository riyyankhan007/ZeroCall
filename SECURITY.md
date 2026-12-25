# Security Policy
ZeroCall is local-first: no telemetry, no network in Rust core, data-only rule DSL,
fail-closed execution, bounded inputs/artifacts, tenant/task isolation.
Exported artifacts contain rule literals that may be sensitive — export explicitly only.
Imported artifacts are untrusted and inactive pending fresh gold evaluation + approval.
Report vulnerabilities privately to the founder/maintainer; do not open public issues
with sensitive data. Supported version: 0.1.x preview (not yet published).
