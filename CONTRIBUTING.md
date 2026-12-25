# Contributing
Read ZeroCall-CONSTITUTION.md (ZC-CONST-001) first — it is binding.
Rust owns all engine logic; Python is a thin facade. No unsafe in core.
Run: cargo fmt --all -- --check; cargo clippy --workspace --all-targets -- -D warnings;
cargo test --workspace; maturin develop --release; python -m unittest discover -s tests/python -v.
Every change maps to requirement IDs; no weakening tests/gates without founder amendment.
