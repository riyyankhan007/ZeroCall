# ZeroCall workload families — mechanics benchmark report

Seed 20261226 · generated data only (families.py, gold by construction, no external dataset, no third-party licence) · simulated provider callback (deterministic parser) · no real provider, no charges · **RG-03 BLOCKED** (needs a real repetitive workload + real provider; see ../README.md).

Per family: train 90, gold holdout 960, serve 10,000 unseen (8,000 known / 1,000 new format / 1,000 corrupted), audit 200. Exact inputs deduplicated across splits. Correctness is strict schema-aware comparison (bool != int, float != int, missing != null, extra exact). Raw numbers: results.json.

| Family | Method | Correct | Incorrect | Abstain/miss | Provider calls | p95 ms |
|---|---|---:|---:|---:|---:|---:|
| log_extraction | exact cache | 0 | 0 | 10000 | 10000 | 0.0002 |
| log_extraction | handwritten regex | 8000 | 0 | 2000 | 2000* | 0.006 |
| log_extraction | ZeroCall (end-to-end) | 10000 | 0 | 2000 misses | 2200 | hit 0.0119 |
| log_extraction | ZeroCall hits only | 8000 | 0 false accepts | — | 0 | 0.0119 |
| ecommerce_normalization | exact cache | 0 | 0 | 10000 | 10000 | 0.0002 |
| ecommerce_normalization | handwritten regex | 8000 | 0 | 2000 | 2000* | 0.0034 |
| ecommerce_normalization | ZeroCall (end-to-end) | 10000 | 0 | 2000 misses | 2200 | hit 0.0234 |
| ecommerce_normalization | ZeroCall hits only | 8000 | 0 false accepts | — | 0 | 0.0234 |
| web_operational | exact cache | 0 | 0 | 10000 | 10000 | 0.0002 |
| web_operational | handwritten regex | 8000 | 0 | 2000 | 2000* | 0.0112 |
| web_operational | ZeroCall (end-to-end) | 10000 | 0 | 2000 misses | 2200 | hit 0.0211 |
| web_operational | ZeroCall hits only | 8000 | 0 false accepts | — | 0 | 0.0211 |

\* Regex abstentions counted as would-call-provider for comparability; a regex-only deployment would instead need new patterns written by a human.

## log_extraction

- Rules learned: 3 (support 90/90); holdout 960 accepted-correct, 0 accepted-incorrect, 0 abstained; approved: True.
- Serve hits 8000/10,000 (known 8000/8,000, new-format 0/1,000, corrupted 0/1,000); false accepts 0; audit 200/200 agree.
- Net call reduction serve phase 78.0% (2200 calls vs 10000 baseline, incl. 200 audit); 67.5% including hypothetical 1050 label calls. Simulated calls only — not provider savings.
- Hit latency p50 0.0086 ms, p95 0.0119 ms, p99 0.0219 ms.

## ecommerce_normalization

- Rules learned: 3 (support 90/90); holdout 960 accepted-correct, 0 accepted-incorrect, 0 abstained; approved: True.
- Serve hits 8000/10,000 (known 8000/8,000, new-format 0/1,000, corrupted 0/1,000); false accepts 0; audit 200/200 agree.
- Net call reduction serve phase 78.0% (2200 calls vs 10000 baseline, incl. 200 audit); 67.5% including hypothetical 1050 label calls. Simulated calls only — not provider savings.
- Hit latency p50 0.0097 ms, p95 0.0234 ms, p99 0.034 ms.

## web_operational

- Rules learned: 3 (support 90/90); holdout 960 accepted-correct, 0 accepted-incorrect, 0 abstained; approved: True.
- Serve hits 8000/10,000 (known 8000/8,000, new-format 0/1,000, corrupted 0/1,000); false accepts 0; audit 200/200 agree.
- Net call reduction serve phase 78.0% (2200 calls vs 10000 baseline, incl. 200 audit); 67.5% including hypothetical 1050 label calls. Simulated calls only — not provider savings.
- Hit latency p50 0.0093 ms, p95 0.0211 ms, p99 0.0335 ms.

## Honest limits

- Generated, stable-format data with single-token field values; messy real text (free-text fields, decimals, nested data) is out of v0.1 scope and unmeasured here.
- The simulated provider is perfect by construction, so end-to-end correctness on misses proves accounting, not provider accuracy. Zero false accepts is a mechanics result on this generated distribution, not a universal accuracy claim.
- Exact cache scores 0 because serve inputs are unseen by construction; on repeat-heavy traffic it would do better and ZeroCall's advantage would shrink. Handwritten regex matches ZeroCall coverage on known formats — ZeroCall's value is learning them from labels instead of a human writing/maintaining patterns, plus fail-closed abstention.
- **RG-03 remains BLOCKED**: no real dataset, no real provider, no actual savings measured. Release NO-GO.
