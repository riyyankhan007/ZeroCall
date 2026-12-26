# Workload families benchmark (mechanics only)

Three generated workload families — log extraction, e-commerce
normalization, web/operational events — each with 10,000 unseen serve
records, comparing exact cache, handwritten regex (known formats only)
and ZeroCall. See `REPORT.md` for measured results and `results.json`
for raw numbers.

**Honesty / licensing:** all data is generated in `families.py` from a
seeded RNG (gold by construction). No external dataset is used, so no
third-party data licence applies, and nothing here is real-world data.
The fallback callback is a deterministic parser simulating a provider
call: no real provider, no charges, no savings claim. **RG-03 remains
BLOCKED** until measured on a real repetitive workload with a real
provider via `../real_workload.py`.

Correctness counting is strict schema-aware comparison
(`../strict_compare.py`): bool != int, float != int, missing != null,
extra/nested exact.

## Run

```bash
# from repo root; writes results.json + REPORT.md in this directory
PYTHONPATH=python python3 benchmarks/workloads/run_workloads.py
python3 -m unittest discover -s benchmarks/workloads -p 'test_*.py' -v
```
