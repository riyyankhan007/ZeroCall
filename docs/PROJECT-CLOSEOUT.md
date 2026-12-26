# ZeroCall — final project closeout

**Decision date:** 2026-12-26  
**Project status:** DISCONTINUED — no further implementation, benchmarking for release, deployment or publication.  
**Release decision:** NO-GO (unreleased experimental prototype).  
**Project owner:** Riyyan Khan.  
**Next active project:** [SpringBurst](https://github.com/riyyankhan007/springburst).

## Executive conclusion

ZeroCall demonstrated the technical feasibility of learning limited deterministic extraction rules from examples and safely falling back when it could not recognize supported layouts. It did not demonstrate sufficient product differentiation from simpler tools such as handwritten regular expressions, particularly after the cost of obtaining independent gold labels and maintaining rules was considered. The >=70% real-workload net inference reduction gate (RG-03) was not satisfied or verified; independent review and publication authority were also blocked.

The decision is to stop investing further engineering effort. This is a product decision based on the available evidence, not a claim that the engine could never be useful or that regex is superior on every conceivable workload. All original code, specifications and evidence are retained as research and learning material.

## Evidence and candidate identity

- Last implementation baseline: [`f3904ba27c17eff0c044459a7797b87e73c9e8a1`](https://github.com/riyyankhan007/ZeroCall/commit/f3904ba27c17eff0c044459a7797b87e73c9e8a1).
- Final drift benchmark evidence originally committed at [`d0ee28a8ae15a90d5df3be594cbbe0017fff118b`](https://github.com/riyyankhan007/ZeroCall/commit/d0ee28a8ae15a90d5df3be594cbbe0017fff118b); its five tracked files are consolidated on main without changing their content. This is a documentation/evidence closeout, not a newly tested code candidate.
- [Synthetic workload families report](../benchmarks/workloads/REPORT.md) and [raw results](../benchmarks/workloads/results.json).
- [Format-drift report](../benchmarks/format-drift/REPORT.md), [results](../benchmarks/format-drift/results.json), [benchmark harness](../benchmarks/format-drift/run_drift.py), [generated records](../benchmarks/format-drift/records.jsonl), and [direct local inference responses](../benchmarks/format-drift/direct_calls.jsonl).
- [Historical release readiness](../evidence/release/release-readiness.md), [gate evidence](../evidence/release-gates.json), [requirements matrix](requirements-matrix.md), and [defect register](defect-register.md). These describe their recorded candidate identities and may be stale or dirty-tree evidence; they are not new release passes.
- The drift report references a graph image not present among the five tracked files. Raw numerical results and harness are available; the graphic is not claimed to be part of this repository.

## 1. Experimental findings

| Experiment | Workload and evidence classification | Outcome |
|---|---|---|
| Initial logistics extraction | 10,000 generated notifications; simulated provider; externally reported consumer benchmark, not independently reproduced here | 48.7% net live-phase call reduction with two learned formats; 74.0% when the third format was normalized upstream. Zero observed false accepts on generated inputs. No real provider savings. |
| Three workload families | 30,000 generated live inputs; 3 × 10,000; perfect stub provider | 24,000 local hits, 0 observed false accepts, 6,600 modelled calls including 600 audit calls (78% net); 67.5% including hypothetical label calls (1,050 per family). Regex matched the 80% coverage with fewer modelled calls without audit. |
| Local LLM pilot | 100 generated live records; actual direct local Qwen2.5-0.5B-Instruct inference, optimized arms replayed; externally reported, not independently reproduced here | 98/100 correct for all arms; exact cache 90 calls, regex 20, ZeroCall 30 including 10 audits. ZeroCall hit p95 0.0107 ms. 70% modelled reduction before hypothetical label calls; no actual commercial billing measurement. |
| Format-change benchmark | 375 generated ordered records, 7 phases and 3 drifts; actual direct local inference, optimized arms modelled from direct outputs | Both regex and ZeroCall obtained 375/375 correct with 250 local hits, 125 modelled calls before audits, 66.67% coverage and zero observed false accepts. |

### Final format-drift comparison (tracked raw evidence)

| Arm | Exact-match results | Local coverage | LLM calls | Tokens |
|---|---:|---:|---:|---:|
| Direct local LLM | 372/375 | 0% | 375 physical calls | 107,724 |
| Exact cache + fallback | 372/375 | 0% | 375 modelled calls | 107,724 |
| Regex + fallback | 375/375 | 66.67% | 125 modelled calls | 36,455 |
| ZeroCall + fallback | 375/375 | 66.67% | 125 modelled calls | 36,455 |

Both local approaches began at 90% coverage, dropped to 30–31.37% during the individual format shifts, and returned to 90.91–91.53% after recovery. Both registered zero observed false accepts in this limited test. Regex involved four interventions and six pattern lines; its human authoring time was not measured. The ZeroCall lifecycle required 350 generated gold examples per format (30 learning + 320 independent holdout) across six formats, totaling 2,100. These were generated labels, not paid calls or measured human work.

Adding five modelled audit calls produces 130 calls and 65.33% live-phase reduction. Counting a hypothetical one inference call per gold label gives 2,230 calls vs 375 baseline, equivalent to -494.67% net reduction. The latter is a scenario, not actual spending or physical inference count. At the observed long-run coverage and a 2%-of-hits audit rate, no amount of volume alone reaches 70% if the workload mix remains constant; further format drift and new labels can worsen the amortization.

### What was established

- Deterministic rule fitting, holdout gating, abstention and explicit approval worked on the reported generated workloads.
- Identical-input caching offered no benefit on deliberately unseen-value workloads; this does not generalize to repeat-heavy traffic.
- Fast local Rust/Python decisions are technically possible: synthetic/workload-family hit p95 ranged from 0.0119 to 0.0234 ms; final drift phase hit p95 ranged from 0.0108 to 0.027 ms.
- The local LLM pilot and drift experiments exercised actual direct inference on a small local model. Optimized LLM call and token totals were modelled by reusing direct responses, not measured as independent deployed arms.
- Zero false accepts on finite generated test sets is not universal correctness, production accuracy, or a guarantee.

### What was not established

- A representative real licensed or production repetitive workload with independent gold truth and measured provider execution.
- Actual paid inference savings, end-to-end provider latency advantages, or commercial ROI.
- A measurable developer-time benefit over handwritten or automatically generated regex. The amount of human work needed for pattern authorship and labelling was not measured.
- A competitive advantage when realistic inputs have arbitrary text, decimals, nesting or other v0.1 unsupported shapes.
- Completion of every mandatory release gate on the same clean reviewed candidate.

## 2. Why development is ending

1. The simplest adequate baseline is extremely competitive. In tested stable layouts and format shifts, regex matched coverage and observed correctness; without a comparable audit obligation it made fewer modelled calls in the pilot.
2. Learning routes shifts rather than removes work: obtaining independent, reliable gold labels and approval evidence incurs cost. A small pattern set may be easier to maintain than thousands of labelled samples.
3. Runtime efficiency alone does not establish a product advantage. Synthetic microsecond hit latency did not translate into independently measured representative provider savings.
4. The constrained grammar made safety and local speed achievable, but narrowed the addressable task types. Expanding scope would require more engineering and fresh validation.
5. The founder has chosen to allocate further engineering effort to SpringBurst rather than continue experimenting.

## 3. Final release status

No release is authorized. The GitHub releases list was empty at closeout. No package publication is asserted or authorized. Historical gate reports show RG-03, RG-10 and RG-11 BLOCKED; earlier RG-09 security/privacy findings were FAIL and multiple other gates NOT_RUN. Local fixes and synthetic evidence do not establish a final PASS. No stale or missing evidence was converted into a pass, and no gate was waived. The original [constitution](../ZeroCall-CONSTITUTION.md) remains intact.

## 4. Takeaways for SpringBurst

- Validate the developer problem and adoption cost before expanding implementation scope.
- Measure against the simplest adequate solution and actual competitors from the outset, not only an unoptimized baseline. Compare manual batching, Request Batcher and Java DataLoader for applicable conditions.
- Benchmark real PostgreSQL and HTTP downstream calls, not just synthetic handler invocation counts. Include independent consumer applications, true end-to-end latency, and equivalent security/correctness.
- Account for all overhead, queue wait, unsuccessful or canceled requests, setup and maintenance, and measure low-load as well as burst/high-load scenarios. Avoid moving effort or cost to another part of the system without accounting for it.
- Keep safety gates independent of performance. Enforce context isolation, resource caps, deadlines and terminal outcomes before claiming production readiness.
- Pre-register workloads and acceptance budgets; share raw outcomes, candidate hashes, and unfavorable results. Do not overfit to synthetic workloads and do not weaken targets to create apparent success.
- Keep costs at zero during development, and distinguish successful technical experiments from demonstrated product value.

These are transfer lessons, not changes to SpringBurst's constitution. No ZeroCall implementation code is being moved into SpringBurst.

## 5. Retention policy

Source code, specification, dependency/license notices, original benchmark provenance and Git history remain intact. No further feature work, dependency maintenance or release work is planned. This repository is a historical public research record. Use [SpringBurst](https://github.com/riyyankhan007/springburst) for active development.
