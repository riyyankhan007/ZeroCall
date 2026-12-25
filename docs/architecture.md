# Architecture
Python SDK -> PyO3 adapter (conversion only) -> zerocall-core (types, policy, DSL,
compiler, VM, learning, evaluation, registry, metrics). Execution plane: snapshot
clone under short read lock, bounded VM outside lock, typed miss on any deviation.
Learning plane: explicit fit/evaluate/approve; >=3 distinct support per layout;
>=299 independent gold accepted + zero false accepts to serve. See constitution Part II.
Label provenance (ADR-010): fit defaults to teacher (propose-only); evaluate
requires an explicit label_source assertion; only gold can approve. Unlabeled
data never silently becomes gold.
