# ZeroCall — mandatory repository instructions

Before planning, editing, reviewing, testing, benchmarking or releasing anything in this repository, read [ZeroCall-CONSTITUTION.md](ZeroCall-CONSTITUTION.md) in full. It is the canonical founder-approved specification, ZC-CONST-001, Revision 1.0. Do not substitute this shorter pointer, a README, a prior summary or an older draft for the constitution.

- Follow every applicable mandatory requirement (ZC-001–018), executable invariant (E01–E11, L01–L12, P01–P06), and release gate (RG-01–RG-11).
- Maintain evidence in docs/requirements-matrix.md. Historical reports may refer to the former abbreviated constitution; those statements are historical and must not excuse missing coverage. Reconcile all currently defined requirements against actual code and tests. Do not fabricate a PASS.
- Rust is the primary engine; Python is a thin adapter. Preserve safe abstention, exact callback semantics, privacy, bounded execution and explicit approval.
- Complete all feasible assigned work, fix known defects and verify the exact candidate commit. Expected failures are not passing requirements. No release when any mandatory gate is not PASS, and no publication without founder approval.
- Only founder-approved, versioned amendments may change the constitution. Do not weaken tests or targets to obtain a green result.

This file deliberately links to the single source of truth rather than duplicating it.
