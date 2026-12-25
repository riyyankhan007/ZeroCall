# ZeroCall Constitution — ZC-CONST-001, Revision 1.0 (founder baseline, 26 Dec 2026)
Founder/product owner: Riyyan Khan. License: Apache-2.0. Rust core, Python thin SDK.
This file records the binding baseline as provided by the founder in the build mandate.
Key invariants: Rust owns routing/synthesis/compiler/VM/validation/registry/evaluation/
limits/metrics (ZC-001); embedded provider-neutral, no network/telemetry (ZC-002/010);
hit = zero callback calls, miss = exactly once (ZC-003); learn reusable operations for
unseen inputs, never answer caching (ZC-004); restricted data-only DSL (ZC-005);
fail closed (ZC-006); independent gold holdout + explicit promotion, default OFF (ZC-007);
>=299 gold accepted, zero false accepts for default 1%/95% policy; scope/tenant isolation
(ZC-009); bounded everything (ZC-011); immutable snapshots, no unsafe core (ZC-012);
honest reproducible benchmarks incl. overhead (ZC-014); zero mandatory Python deps (ZC-015);
no unauthorized publishing (ZC-016); correctness over coverage/speed/size (ZC-017).
Release gates RG-01..RG-11 must all PASS with evidence from exact candidate commit;
otherwise NO-GO. Amendments require founder approval with requirement IDs and rationale.
