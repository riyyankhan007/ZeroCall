# ZeroCall format-drift benchmark — synthetic drift, local LLM (NOT RG-03)

Classification: **SYNTHETIC_DRIFT_LOCAL_LLM_SUPPLEMENTARY_NOT_RG03**. BLOCKED unchanged: synthetic drift + generated data + local 0.5B model; not a real repetitive workload/provider.
Candidate `f3904ba27c17eff0c044459a7797b87e73c9e8a1`, wheel sha256 `db0b059b40bd7a0d65950ba78879c1605f4f410164ae190fe0879bfba4d02656`, model Qwen2.5-0.5B-Instruct Q4_K_M GGUF sha256 `74a4da8c9fdbcd15…`, budget ₹0.

Live ordered stream 375 records, 7 phases, 3 recurring drifts. Physical LLM calls = direct arm; B/C/D fallback+audit modelled from direct responses.

| Arm | E2E correct | Coverage % | LLM calls | Tokens | Net vs A % | False accepts |
|---|---:|---:|---:|---:|---:|---:|
| A direct LLM | 372/375 | 0.0 | 375 | 107,724 | 0.0 | 0 |
| B exact cache | 372/375 | 0.0 | 375 | 107,724 | 0.0 | 0 |
| C regex | 375/375 | 66.67 | 125 | 36,455 | 66.67 | 0 |
| D ZeroCall | 375/375 | 66.67 | 125 | 36,455 | 66.67 | 0 |

D incl 2% audit: 130 calls, 65.33% net. Incl hypothetical label calls (2100 gold labels): -494.67% at this N.

## Per phase (coverage % C / D, E2E D)

- 0_stable_v1: n=50 C cov 90.0% D cov 90.0% D e2e 50/50 A e2e 49/50 D hit p95 0.0213ms miss-decision p95 0.01ms
- 1_drift1_detect: n=50 C cov 30.0% D cov 30.0% D e2e 50/50 A e2e 50/50 D hit p95 0.0117ms miss-decision p95 0.0034ms
- 2_drift1_recovered: n=59 C cov 91.53% D cov 91.53% D e2e 59/59 A e2e 58/59 D hit p95 0.0128ms miss-decision p95 0.0079ms
- 3_drift2_detect: n=51 C cov 31.37% D cov 31.37% D e2e 51/51 A e2e 51/51 D hit p95 0.027ms miss-decision p95 0.019ms
- 4_drift2_recovered: n=55 C cov 90.91% D cov 90.91% D e2e 55/55 A e2e 55/55 D hit p95 0.0108ms miss-decision p95 0.0096ms
- 5_drift3_detect: n=51 C cov 31.37% D cov 31.37% D e2e 51/51 A e2e 51/51 D hit p95 0.0136ms miss-decision p95 0.0091ms
- 6_all_versions_recovered: n=59 C cov 91.53% D cov 91.53% D e2e 59/59 A e2e 58/59 D hit p95 0.0223ms miss-decision p95 0.0072ms

## Recovery events

- before 0_stable_v1: formats ['v1a', 'v1b', 'v1c'] rules 3 holdout 960 correct / 0 incorrect / 0 abstained, per-rule {'rule-00cdf190042a260196dd9c00b8a671b3': 320, 'rule-2a9fb3ce27a730d4dab5c13b159e45ff': 320, 'rule-fd364c49988a79b860c252b46370c691': 320}, fit 13.183ms eval 8.154ms approved True
- before 2_drift1_recovered: formats ['v1a', 'v1b', 'v1c', 'd1'] rules 4 holdout 1280 correct / 0 incorrect / 0 abstained, per-rule {'rule-00cdf190042a260196dd9c00b8a671b3': 320, 'rule-2a9fb3ce27a730d4dab5c13b159e45ff': 320, 'rule-55a99a330c7c33aeb949733758e198ac': 320, 'rule-fd364c49988a79b860c252b46370c691': 320}, fit 1.358ms eval 7.847ms approved True
- before 4_drift2_recovered: formats ['v1a', 'v1b', 'v1c', 'd1', 'd2'] rules 5 holdout 1600 correct / 0 incorrect / 0 abstained, per-rule {'rule-00cdf190042a260196dd9c00b8a671b3': 320, 'rule-2a9fb3ce27a730d4dab5c13b159e45ff': 320, 'rule-3bfcc2a3eae756bc14b48cf22bdce6c9': 320, 'rule-55a99a330c7c33aeb949733758e198ac': 320, 'rule-fd364c49988a79b860c252b46370c691': 320}, fit 1.683ms eval 10.106ms approved True
- before 6_all_versions_recovered: formats ['v1a', 'v1b', 'v1c', 'd1', 'd2', 'd3'] rules 6 holdout 1920 correct / 0 incorrect / 0 abstained, per-rule {'rule-00cdf190042a260196dd9c00b8a671b3': 320, 'rule-2a9fb3ce27a730d4dab5c13b159e45ff': 320, 'rule-3bfcc2a3eae756bc14b48cf22bdce6c9': 320, 'rule-55a99a330c7c33aeb949733758e198ac': 320, 'rule-c2c1257368cb734253b2ba2a5ade2b22': 320, 'rule-fd364c49988a79b860c252b46370c691': 320}, fit 2.052ms eval 11.941ms approved True

Regex: 4 interventions, 6 pattern lines. Human authoring minutes NOT measured (agent-authored); compile+selftest ms in results.json.

Detection: {"1_drift1_detect:C": {"records_to_miss_rate_alarm_gt50pct_window20": 10}, "1_drift1_detect:D": {"records_to_miss_rate_alarm_gt50pct_window20": 10}, "3_drift2_detect:C": {"records_to_miss_rate_alarm_gt50pct_window20": 10}, "3_drift2_detect:D": {"records_to_miss_rate_alarm_gt50pct_window20": 10}, "5_drift3_detect:C": {"records_to_miss_rate_alarm_gt50pct_window20": 11}, "5_drift3_detect:D": {"records_to_miss_rate_alarm_gt50pct_window20": 11}}

Rollback/disable: {"d3_hit_before": true, "d3_hit_after_rollback": false, "d3_hit_after_disable": false}

## Honest verdict

See totals: regex and ZeroCall recover identical coverage after each drift in this synthetic suite; ZeroCall's measured advantage is zero pattern authoring at recovery in exchange for gold-label volume (350/format) and fit/eval/approval steps. If regex totals beat D, that is the result — no handicap was applied.

Graphs: graphs.png (8 panels). Raw: results.json, records.jsonl, direct_calls.jsonl.

Limitations: synthetic drift, gold by construction; 0.5B local model weak; direct accuracy not provider accuracy; regex human authoring minutes not measured (agent-authored); LOC/interventions proxy; optional varying-value extra field not tested (full-layout grammar would abstain); fallback/audit deployment calls modelled from direct arm responses.
