# Reproduction instructions

Candidate: git HEAD `51087e8645ce7738a9fdf08f96b3bfc6f2574758` (working tree dirty: True),
generated 2026-12-26T11:21:58Z on Linux-7.0.0-58-generic-x86_64-with-glibc2.39, Python 3.12.3.

```bash
# Rust quality + tests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo bench --workspace --locked

# Python (venv required for maturin develop)
python3 -m venv .venv && . .venv/bin/activate
pip install "maturin==1.17.0"
maturin develop --release --locked
PYTHONPATH=python python3 -m unittest discover -s tests/python -v
PYTHONPATH=python python3 -m unittest discover -s benchmarks -p 'test_*.py' -v
python3 examples/invoice.py   # expect: callback calls: 0

# Benchmarks / concurrency / soak (synthetic mechanics only)
PYTHONPATH=python python3 benchmarks/run_benchmark.py --n 10000 --seed 0
PYTHONPATH=python python3 scripts/concurrency_bench.py \
    --json-out /tmp/concurrency.json
PYTHONPATH=python python3 scripts/soak.py --duration-seconds 600 \
    --json-out /tmp/soak.json
# Multi-hour RG-07 run: --duration-seconds 14400 (checkpoint JSONL
# survives a kill; SIGTERM still writes the final JSON).

# Fuzz (nightly + cargo-fuzz; bounded CI runs are 120s/target)
cargo +nightly fuzz run vm_execute -- -max_total_time=120
cargo +nightly fuzz run import_artifact -- -max_total_time=120
cargo +nightly fuzz run dsl_validate -- -max_total_time=120

# Security
gitleaks detect --no-banner --redact   # uses .gitleaks.toml
cargo audit --deny warnings
python3 scripts/check_licenses.py
PYTHONPATH=python python3 scripts/security_audit.py
PYTHONPATH=python python3 scripts/ffi_fuzz.py --seed 0

# Regenerate this bundle (exactly 19 files)
python3 scripts/make_evidence.py --out evidence/release \
    --concurrency-json /tmp/concurrency.json \
    --soak-json /tmp/soak.json --gitleaks-result clean
```

Release decision at generation time: **NO-GO**.
Synthetic results never count as real-workload evidence (RG-03).
