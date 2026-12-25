# ZEROCALL — PROJECT CONSTITUTION AND MASTER ENGINEERING SPECIFICATION

**Document ID:** ZC-CONST-001  
**Revision:** 1.0 — founder baseline  
**Project:** ZeroCall  
**Founder and product owner:** Riyyan Khan  
**Date:** 26 December 2026  
**Status:** Authoritative build specification; implementation not yet verified  
**License:** Apache 2.0 (required for public release)  
**Primary implementation:** Rust; Python is the initial thin SDK.

> READ THE ENTIRE DOCUMENT BEFORE PLANNING, IMPLEMENTING, REVIEWING, TESTING, OPTIMIZING, MERGING, PACKAGING OR RELEASING ZEROCALL. This is the product and engineering source of truth. It is self-contained. No previous prompt, draft, agent summary or undocumented decision may override it.

## PART I — Constitution and founder mandate

### Article 1 — Authority, interpretation, and zero-defect standard

1. MUST, SHALL, REQUIRED and PROHIBITED are binding. SHOULD requires a documented rationale for deviation. MAY is optional. TARGET is a measurable objective, not an achieved result; a named release gate is compulsory.
2. Only founder-approved, dated amendments can change requirements. No agent, reviewer, benchmark author or automated process may independently relax a requirement. If instructions conflict with applicable higher-level execution/safety policies or each other, stop the conflicting action, report why, and request resolution. Never infer authorization from silence.
3. This constitution supersedes earlier conversational estimates, diagrams, proposed API drafts and architectures. Parts I and III prescribe acceptance and evidence; Part II prescribes technical architecture. Specific requirements override general guidance only where consistent. Resolve any genuine contradiction with the founder, not by selecting the easier interpretation.
4. Amendments must state affected requirement IDs, rationale, alternatives, risks, compatibility, evidence and approval. Preserve change history and original benchmark results. No silent weakening of tests, scopes or targets.
5. Maintain a requirements traceability matrix. PASS requires actual evidence from the exact candidate commit. FAIL, BLOCKED, NOT_RUN, and NOT_APPLICABLE are distinct. Any exemption from a mandatory gate requires founder approval. Never fabricate status, commits, artifacts, counts or results.
6. The founder requires zero known defects, zero silent errors and 100% of mandatory acceptance tests passing. No known defect in the released scope is permitted. Finite tests cannot prove universal correctness on arbitrary unseen language inputs. Do not claim 100% semantic accuracy or permanent bug-freedom. When correctness is uncertain, abstain; the original LLM can also be wrong. Do not equate fallback with truth.
7. This is a build mandate, not a request for another planning exercise. Assigned implementation work must be implemented, tested, inspected, corrected and retested until complete or a real blocker prevents it. A scaffold, pseudocode, TODO, screenshot or unverified passing claim is not a working deliverable. Do not artificially split one feasible task into many handoffs just to avoid finishing.

### Article 2 — Product identity and mission

**Name:** ZeroCall. Proposed repository: ZeroCall. Python import: zerocall. Rust library: zerocall-core. Proposed Python distribution: zerocall. Name, trademark and package namespace availability must be confirmed before publishing; do not silently rename or register packages without authorization.

**Mission:** make unnecessary inference disappear. ZeroCall is a lightweight, model-agnostic, embedded adaptive inference-elimination engine. It identifies deterministic reusable operations within explicitly selected AI calls, synthesizes native rules, rigorously evaluates them, and computes new results locally when safe. Its goal is to reduce total model inference, tokens, latency, costs and integration effort without sacrificing quality.

ZeroCall is not another chatbot, LLM, gateway, generic orchestrator, model-training toolkit, semantic answer cache, or vector database. Identical-input caching is not the differentiator. ZeroCall must compute genuinely new outputs from learned operations where the input structure is supported.

**Users:** developers running cloud or local models, high-volume extraction pipelines, AI data-processing systems, RAG ingestion, repetitive transformations and eventually selected pure operations within AI workflows.

**Product progression:** explicit learning and approval in v0.1; opt-in adaptive/background learning with controlled promotions later; more expressive bounded rule language; partial inference offloading with measurable equivalence; TypeScript/Java clients leveraging the same Rust core. Later functionality is a roadmap, not a claim that it exists or an excuse to omit the initial implementation.

### Article 3 — Non-negotiable product requirements

| ID | Mandatory requirement |
|---|---|
| ZC-001 | Rust owns routing, synthesis, compilation, VM, validation, registry, evaluation, limits and metrics from day one. Python is a thin integration/FFI facade. No duplicate Python engine, fake native implementation or delayed rewrite plan. |
| ZC-002 | Embedded, provider-neutral library. No mandatory server, proxy, cloud account, GPU, vector store, external database, telemetry or orchestration framework. No network calls by Rust core. |
| ZC-003 | Keep the caller's original LLM callback. Accepted local execution invokes it zero times; a miss invokes it exactly once unless caller implements retries. No hardcoded vendor SDK. |
| ZC-004 | Learn reusable operations from labeled examples and produce new outputs for unseen supported inputs. Never hardcode benchmark values or call answer caching synthesis. |
| ZC-005 | Restricted, versioned data-only DSL; no arbitrary generated code, shell, dynamic eval, file/network access, imports or hidden side effects in execution. |
| ZC-006 | Fail closed on unsupported, ambiguous, malformed, over-limit or conflicting inputs. No guessed, partial or silently coerced local outputs. |
| ZC-007 | Independent gold holdout, explicit promotion bound to rule version, scope and policy. Default OFF; collection, shadow, audit and serving authorized separately. |
| ZC-008 | Preserve caller's supported input/output semantics; propagate original callback exceptions; never train positively from failed calls. No callback while holding native registry lock. |
| ZC-009 | Task, version, schema and tenant isolation; no unscoped shared rules; bounded storage and explicit clear/delete. |
| ZC-010 | No hidden telemetry, uploads, model calls, charges or raw prompt logging. Export sensitive rule literals only explicitly. |
| ZC-011 | Bound user-controlled input, capture, search, retention, compile, import, execution and concurrent learning work. No unbounded queues or background workers. |
| ZC-012 | Thread-safe immutable snapshots, atomic publication, disable and rollback; no partial state; no unsafe Rust in core. |
| ZC-013 | All required tests pass; no known defects, suppressed failures, fake evidence or incomplete mandatory paths. |
| ZC-014 | Make comparable, reproducible performance, quality and total-cost measurements. Include learning/audit overhead, failed cases and setup effort. |
| ZC-015 | Zero mandatory external Python dependencies; PyO3/Maturin native package; install and test actual wheels outside source tree on claimed platforms. |
| ZC-016 | No unauthorized publishing, public repo, package registration, paid resources, disclosure of credentials, destructive actions or production deployment. |
| ZC-017 | Never sacrifice correctness, privacy, security or compatibility for coverage, speed or size. A missed optimization is better than a wrong answer. |
| ZC-018 | One shared Rust engine; future Node/TypeScript/Java wrappers must not duplicate business logic. |

### Article 4 — Competitive positioning

The concept is not unique. Do not claim first-in-world status or superiority without comparable evidence. The opportunity is a practical, adaptive, conservative, lightweight implementation.

| Comparator | Existing approach | ZeroCall differentiation hypothesis |
|---|---|---|
| Direct inference | LLM processes each request | Eliminate covered deterministic inference |
| GPTCache | Exact/semantic response reuse | Compute different answers on unseen input values |
| RouteLLM | Route simple queries to cheaper models | Native computation with no inference on eligible hits |
| InteractKit/distill | Build-time executable extractors | Embedded Rust, controlled adaptive learning, explicit abstention and rule lifecycle |
| DSPy Flex/GEPA | Optimize AI programs and deterministic code | Framework-neutral SDK, small runtime and controlled rule execution |
| EVAPORATE | Research on synthesis of extraction functions | Production-oriented embedded runtime and safety/lifecycle evidence |
| invoice2data | Template invoice extraction with optional AI | General supported text transformations and automatic candidate discovery |
| Agentc | Runtime profiling and LLM execution optimization | Focus on learning reusable computation rather than replay/model/context optimization |

Prior research links for comparison: https://arxiv.org/abs/2304.09433 ; https://github.com/InteractKit/distill ; https://github.com/stanfordnlp/dspy ; https://github.com/zilliztech/gptcache ; https://github.com/lm-sys/routellm ; https://github.com/invoice-x/invoice2data ; https://github.com/AveryClapp/Agentc . Verify versions and license before using or comparing. Published EVAPORATE results are competitor research on specific workloads, not ZeroCall benchmarks. Do not copy competitor code without license compliance.

### Article 5 — Initial release versus roadmap

v0.1 MUST be a full vertical slice: Rust decision engine → real rule synthesis on labeled data → independent validation → explicit approval → unseen-input local result → real callback fallback → evaluation/audit → disable/rollback → packaging. Demonstrate genuinely unseen values and a measurable actual reduction in calls. A decorator around a fake parser is not enough.

Initial scope: pure, synchronous, single-text-input to fixed typed structured output. No model weight training, general chatbot generation, arbitrary agents, external tool side effects, OCR or PDF preprocessing, arbitrary-program execution, or claims of general reasoning equivalence. Future scope may be added only without violating invariants and with benchmarks.

### Article 6 — Agent implementation discipline

- Read this document in full before editing. Inspect existing repository, instructions, working tree, branch, exact commit, installed toolchain and dependencies. Build a short requirement-to-action map. Preserve unrelated user changes, credentials, branches and fellow agents' work.
- If repository is empty, create the agreed workspace. If it exists, preserve history and integrate with existing interfaces. Do not create competing repos or uncontrolled variants.
- When multiple agents are authorized, use a single integration lead; assign disjoint paths/interfaces and independent review. Coordinate changes by Git branches or controlled changesets, base SHA, tests, risks and handoff. No agent approves its own release evidence alone. No self-merge against an explicit hold. Only authorized lead integrates after gates.
- Complete all feasible assigned work. If blocked, report exact observed error, command, dependency, needed permission/resource, affected gates, and concrete remaining tasks. Continue independent work. Never switch to Python engine to hide absent Rust toolchain.
- No fake runtime, empty methods, TODO for mandatory behavior, test-only production behavior, hardcoded benchmark, broad exception swallowing, ignored tests, suppressed diagnostics, dummy evidence, hidden default or placeholder misrepresented as complete. Future items may have explicit documented TODOs outside mandatory execution path.
- Test frequently; review logic, edge cases, concurrency, allocation, API outputs and documentation; fix root cause then rerun affected and full suite. No arbitrary reduction in requirements to make tests green.
- Every commit must be coherent, reviewable and traceable to requirement IDs. Record decisions as ADRs. No unauthorized publishing, destructive operation or paid API use. Use real build/tool evidence, not inferred status.

## PART II — Binding technical architecture

### 1. Product decision

ZeroCall is an embedded, provider-neutral runtime for eliminating repeatable LLM inference. It synthesizes restricted extraction programs from representative labeled examples, evaluates them, and routes eligible new inputs to native code. Unsupported, ambiguous, or out-of-distribution inputs use the caller's existing model.

**North star:** eliminate as much inference as possible while meeting an explicit quality budget. Optimize total cost (including learning, auditing and local compute), not just the number of LLM calls.

**Initial scope:** synchronous, pure text-to-structured-data functions. Start with repetitive text invoices, log records, support metadata and webhook text. Support fixed schemas with string and signed i64 integer fields; integer values are exact, booleans are not integers. Decimal, nested data, arrays, OCR, streaming generation, async wrappers and partial model calls are later capabilities. No chat generation, arbitrary workflows, tool side effects or general claims of semantic equivalence. A stable format and predictable extraction semantics are prerequisites.

Rust is the primary engine from the first commit. Python is a thin SDK. No Python implementation of the engine, LLM vendor dependency, native GPU dependency, vector store, external service, or dynamic code evaluation.

### 2. System boundaries

```mermaid
flowchart TD
  A[Python application / user callback] --> B[Thin Python SDK]
  B --> C[PyO3 native bindings]
  C --> D[Rust decision engine]
  D --> E[Immutable active ruleset]
  D --> F[Bounded native VM and guards]
  F --> G[Local result or typed miss]
  G --> C
  C --> B
  B --> H[Return local result or call original function]
  H --> I[Explicitly opted-in observation]
  I --> J[Rust bounded example store]
  J --> K[Candidate synthesizer]
  K --> L[Independent validation and approval]
  L --> E
```

The Rust engine has no awareness of the provider, Python callback or network. It decides whether a request can be handled locally and owns all rules, validation, statistics and decision logic. On a miss, the SDK invokes the original function exactly once, unless the user explicitly implements their own retry. A caller's exception propagates unchanged and is never a positive training example. The default runtime is **OFF**: no observation, retention or optimization. OBSERVE is explicit opt-in.

#### 2.1 Two planes

| Plane | Responsibilities | Performance requirement |
|---|---|---|
| Execution | Route, guard, execute, validate output, telemetry counters | Bounded fast path; no training, network, disk or global write lock |
| Learning | Collect authorized labels; synthesize candidates; evaluate; approve, snapshot and roll back | Explicit asynchronous/offline invocation in v0.1; never silently block requests |

Automatic online synthesis and promotion are not prerequisites for launch. The first release proves real inference elimination with explicit fit/approve; background scheduling can follow without rewriting the kernel.

### 3. Repository layout

```
zerocall/
  Cargo.toml                    # workspace, shared package metadata
  Cargo.lock                    # checked in for repeatable integration/builds
  rust-toolchain.toml           # pinned tested stable toolchain
  crates/
    zerocall-core/
      Cargo.toml
      src/
        lib.rs                  # public Rust API
        types.rs                # Schema, Value, RuleId, Scope, Decision
        policy.rs               # limits, serving and release policies
        dsl.rs                  # versioned typed, serializable rule IR
        compiler.rs             # validate IR to executable plan
        vm.rs                   # bounded, deterministic native interpreter
        fingerprint.rs          # format and task identity
        router.rs               # dispatch, guard, consensus, abstain
        learning.rs             # bounded synthesis search
        evaluation.rs           # holdout metrics, evidence, promotion
        registry.rs             # immutable snapshots, rollback
        metrics.rs              # counters and safe diagnostic codes
        persistence.rs          # versioned artifact I/O (opt-in)
      tests/
      benches/
    zerocall-python/
      Cargo.toml                # cdylib; only FFI conversion
      src/lib.rs
  python/zerocall/
    __init__.py                 # small public facade
    _api.py                     # invoke user callback, context manager/decorator
    _types.py                   # typing and exceptions
    py.typed
  tests/python/                 # unittest smoke/integration/API tests
  benchmarks/                   # datasets, manifests, runner, published results
  examples/
  docs/architecture.md
  docs/adr/
  pyproject.toml                # Maturin mixed project
  README.md
  LICENSE                       # Apache-2.0
  SECURITY.md
  CONTRIBUTING.md
  .github/workflows/            # build, lint, test, wheel, security
```

Dependency direction: Python SDK -> PyO3 adapter -> Rust core; no reverse imports. Core must compile and test independently of Python and the internet once dependencies are cached. Use internal modules rather than a proliferation of crates. Future TypeScript and Java adapters link the same core, not duplicate implementations.

### 4. Toolchain and dependency policy

- Rust stable, edition 2024; pin the tested toolchain and define MSRV before publishing.
- Python 3.10+ required CPython baseline; test supported CPython versions explicitly.
- PyO3 with an appropriate stable ABI feature (evaluate abi3-py310); no claim of universal compatibility, free-threaded support requires separate verification.
- Maturin mixed source layout: manifest-path points to crates/zerocall-python/Cargo.toml, python-source = "python", module-name = "zerocall._native". Build a native module named _native; test installed wheel outside source directory.
- Core uses std, serde and serde_json as needed for versioned artifacts. Regex is optional/deferred until it demonstrably expands supported formats; use literal scans for v0.1. If regex is enabled, compile patterns once and cap pattern size and compiled size.
- No Tokio, Rayon, ML models, HTTP clients, SQLite, cryptographic crates, or async runtime required in the initial fast path. Add only via an ADR backed by a measured need. Use an audited SHA-256 implementation for content identity if artifacts need stable hashing; never use an unstable process hash for persisted identity. Hashes are not authentication.
- Criterion is benchmark/development-only, not shipped runtime. Python test suite can use stdlib unittest.
- Release profile experiment: LTO, symbol stripping, codegen-units=1 and size-vs-speed opt levels; compare benchmark and wheel sizes. Do not blindly use panic=abort in an embedded Python process.

References: [PyO3 distribution](https://pyo3.rs/main/building-and-distribution), [Maturin project layout](https://www.maturin.rs/project_layout), [Rust regex security guidance](https://docs.rs/regex/latest/regex/).

### 5. Data contract, identity and public API

A task is a pure deterministic-intent transformation with explicit schema and identity. Its original LLM function may be nondeterministic; ZeroCall only learns tasks whose developer accepts a defined equivalence metric. A task cannot silently change semantic behavior while reusing rules.

Scope key = tenant namespace + task ID + task version + schema version + developer-declared input/prompt/model policy revision. No implicit cross-task or cross-tenant matching. Different model revisions default to a separate task revision or explicit revalidation. Include all behavior-relevant parameters as input, or prohibit them; v0.1 supports a single text argument.

Required public API design (illustrative syntax; implementation must satisfy equivalent documented semantics):

```python
from zerocall import Engine, Schema, Policy

engine = Engine(policy=Policy(mode="off", max_input_bytes=65_536))
task = engine.task(
    namespace="billing-demo",
    name="extract_invoice",
    version="1",
    schema=Schema({"invoice_id": "string", "amount_paise": "int"}),
)

@task.optimize
def extract_invoice(text: str) -> dict:
    return my_existing_llm_function(text)

# Training data and independent holdout labels are explicitly supplied.
candidate = task.fit(train_examples)
report = task.evaluate(candidate, holdout_examples)
task.approve(candidate, report=report)
task.set_mode("serve")
result = extract_invoice(new_invoice_text)
print(task.stats())
```

Public low-level methods: propose/evaluate/approve/disable/rollback, decide(text), metrics, export/import (import is untrusted and inactive). Explain returns finite reason codes, rule version and non-sensitive metrics. No hidden raw text or inferred probabilities. A local decision is either Hit(value, rule_id, ruleset_generation) or Miss(reason); fallback is managed at the SDK boundary. Over-limit runtime inputs safely miss. Invalid config/artifact/training input raises typed errors. Expose a kill switch that affects new decisions; in-flight decisions may complete.

Example canonical output: {"invoice_id":"INV-2048","amount_paise":4750000}. No automatic coercion of booleans, floats, missing values or extra keys. Exact object equality ignores JSON object key order, not values/types.

### 6. Restricted rule language and synthesis

#### 6.1 Rule IR version 1

A rule is immutable data, not generated Rust/Python/JS code. JSON schema of artifact is separate from the output schema. Compiler verifies supported operations, lengths, data types, field uniqueness, required fields and maximum cost. Each rule has a task scope, grammar version, stable ID, expected full-input layout, capture definitions, validation constraints, evidence summary and state.

v0.1 grammar: ordered, nonempty literal delimiters and typed capture slots spanning the complete input. Example:

```text
literal("Invoice: ")
capture("invoice_id", token_ascii, max_bytes=64)
literal("\nAmount paise: ")
capture("amount_paise", signed_decimal_i64, max_bytes=20)
literal("\n")
end_of_input
```

Supported primitives: exact literal match, bounded capture until unique delimiter, ASCII identifier token, checked i64 parse, object construction, equality/range constraints. Each capture must be traceable to an actual input span. No loops controlled by input except bounded scanning, network I/O, imports, files, dynamic eval, arbitrary shell, aggregation over unseen data or unbounded recursion. No arbitrary regex supplied by a model in v0.1.

VM consumes UTF-8 safely, preserves captured string values exactly, rejects ambiguous delimiters/extra data, integer overflow, missing and duplicate values, unsupported input, and any output schema mismatch. A field's entire captured token must validate; a valid prefix is insufficient.

#### 6.2 Learning algorithm

1. Accept explicitly provided, labeled input/output pairs within size and count bounds. Mark label source (human/gold vs teacher); do not confuse teacher agreement with ground truth.
2. Find candidate spans corresponding to every required output field in each training input; reject absent, duplicated or ambiguous alignments. For integers use canonical representation initially; unsupported normalization is a miss.
3. Mask spans to derive a full-input layout, grouping examples only by matching complete literal skeleton and field position/type. Require distinct training records (not repeats) and at least 3 supporting examples per candidate. Use typed delimiters to generalize values, never arbitrary text.
4. Construct IR, compile to immutable plan, evaluate every supporting training example. Reject any conflict.
5. Holdout and promotion are separate operations. Candidate search cannot inspect final holdout until evaluation. Different candidate variants use a tuning set separate from final evaluation, or a fresh final holdout.
6. Route only exact supported layout, bounded captures and valid schema. If two eligible rules produce different outputs, abstain. Same-output overlap can return a deterministic winning rule ID; never treat overlap as independent validation evidence.
7. Unmatched inputs invoke the original function; optional labeled examples may be used later to propose a new rule, never to modify active behavior immediately.

This deliberately trades coverage for correctness. A full-layout rule may fail on harmless formatting changes; later grammar variants will require independent evidence.

### 7. Reliability, evaluation and lifecycle

```text
CANDIDATE -> VALIDATED -> APPROVED -> ACTIVE -> DISABLED
                    \-> REJECTED
ACTIVE -> rollback to previous approved generation
```

- Default mode OFF invokes only the original callback and does not retain input/output. OBSERVE explicitly opts into observing; raw retention requires separate authorization. SHADOW executes local proposal and compares with approved labels/original callback without serving local output. SERVE enables approved rules. Explicit opt-in for observing raw examples, shadow charges and local serving.
- Holdout must be representative and independent: deduplicate by source/record identity and exact input, group by source/template/time as appropriate, include unseen formats, corrupted records, adversarial delimiters and semantic ambiguity. Prevent train/holdout overlap.
- Measure local-answer coverage, accepted-result exact-match accuracy, false-accept rate, miss rate, and end-to-end accuracy including fallback, with denominators and label source.
- Promotion policy: zero observed false accepts on independent gold holdout, zero known critical false accepts, no observed end-to-end accuracy regression on the gold release suite; coverage reported separately. For the default 1% error-budget launch policy and zero observed accepted-case failures, require at least 299 independent representative accepted holdout cases per qualifying rule/format (one-sided exact 95% upper bound below 1%: 1 - 0.05^(1/n)). Stratify by rule/format; aggregate numbers cannot conceal a weak rule. Any mismatch is a mandatory promotion rejection in v0.1. Approval requires independently verified gold labels; teacher-only agreement is insufficient. Small samples remain SHADOW-only under default policy. Statistical evidence is not a proof of future correctness.
- Production audit: optional separately budgeted sampling of local hits, compare with original callback or trusted labels only when authorized. In v0.1, explicit audit calls or offline evaluation, no hidden double calls. Monitor miss rates and audited divergence. On verified critical divergence, disable the affected rule atomically and surface a counter. Never use teacher disagreement alone as proof of truth.
- Approval binds exact compiled candidate digest + scope + dataset/evaluation IDs + evaluator version + policy epoch. An artifact modification invalidates approval. Loaded rules start inactive and require explicit trusted local approval under current scope/policy before activation.
- Audit and training do not store raw inputs by default; in-memory retention explicit, bounded, user-clearable.

### 8. Native runtime, concurrency and resource bounds

Proposed Rust API: Engine::new(Policy), Engine::decide(&Scope, &str) -> Decision, propose(scope, examples), evaluate(candidate, holdout), approve(candidate, report), disable(rule), stats(scope). Return owned output values, structured errors; no panics for malformed data. Forbid unsafe code in the core; generated FFI glue is isolated and reviewed.

Engine shared through Arc. Registry uses RwLock<Arc<RuleSet>> initially: clone a snapshot under short read lock, then release and execute. Updates construct new immutable snapshots outside lock then publish atomically with generation check. No borrowed Python data while native work is detached; convert input to owned Rust data before releasing Python interpreter lock where supported by tested bindings, then reattach for output. Never invoke fallback while holding a Rust lock. Use atomic counters or bounded aggregates. Concurrent calls may finish under the snapshot observed at start; disable affects subsequent decisions.

Fast-path dispatch: task-scoped lookup -> deterministic layout/prefix index -> at most configured candidate count -> bounded VM/guards -> typed miss on limits or conflict. No full-value memoization necessary. No new regex compilation per request or persistent writes. Instrument allocation counts, queueing and lock contention. Benchmark batch API later to amortize FFI conversion.

Initial mandatory default resource limits (engineering policy, not measurements):

| Resource | Default cap |
|---|---:|
| Input text | 64 KiB |
| Output fields | 16 |
| Rules per task | 64 |
| Total tasks | 128 |
| Eligible rule attempts per request | 16; abstain on overflow |
| Rule IR | 16 KiB |
| Captured field | 4 KiB |
| Retained examples | 512/task and 8 MiB global |
| Candidate search | 1,024 candidates per fit |
| Imported artifact | 4 MiB |
| Global compiled rule budget | 32 MiB estimated |
| Audit | 0 by default |

Document effective limits and overhead; measured RSS is not implied by logical storage caps. Cap work via byte/operation budgets; wall-clock limits alone do not stop CPU work reliably. Reject over-budget imports before activation. Counter overflow handled safely. No silent eviction of active rules: explicit disable or rejection. Limit simultaneous fits to one per task and two per engine by default; excess work is explicitly rejected or queued only under a separately bounded policy. Evaluation may stream externally supplied labeled holdout records without retaining them; the example retention cap must not limit independent evaluation coverage or justify reducing the evidence threshold. Training data bounded by both count and bytes.

### 9. Privacy and security

Threat model: hostile text, malformed/corrupted artifacts, training poisoning, out-of-distribution inputs, tenant leakage, model response containing executable instructions, and resource exhaustion. Rule grammar is data-only; validate both import and compile. No shell/exec/eval. Do not silently send data anywhere. SDK invokes only the caller-supplied model function: on ordinary OFF/OBSERVE/SHADOW execution, SERVE miss, or separately authorized audit. An ordinary SERVE hit invokes no model. Consent and retention are distinct from enabling serve mode.

No hidden telemetry, user identifiers, automatic uploads, or raw prompt logging. Diagnostics use reason codes and counters. Optional disk artifact contains rule literals; those can themselves contain sensitive strings, so export must be explicit. Protect files with process/user access; encryption-at-rest is the application's responsibility in v0.1. Separate namespaces, clear/delete by scope, no cross-tenant reuse. Treat artifact checksums as integrity hints, not authenticity. Imported rule approval is not trusted.

Only pure, side-effect-free functions are eligible. Do not optimize payment, mutation, permission, medical or other high-impact decisions by default. Model fallback can itself be wrong; developer owns correctness and labels. No claim that local execution eliminates hallucinations generally.

### 10. Performance and acceptance criteria

Measure against meaningful baselines on the same hardware and dataset:
A direct provider call; B exact cache; C semantic cache where suitable; D manually written parser; E build-time compiled extractor/distill or DSPy Flex on comparable tasks; F ZeroCall. A simulated provider measures orchestration mechanics only, not real inference savings. Real provider runs require authorized credentials and a fixed budget; no network needed for deterministic CI tests.

Benchmark tiers:
- Micro: Rust VM; rule lookup; candidate fit; hot/cold path; Python FFI hit/miss; varying input lengths, rules, concurrency. Warm up; report p50/p95/p99, throughput, allocations, peak and resident memory, CPU and toolchain.
- Macro: 10k+ unseen records in at least 3 workload families, stable and changed formats, skew/new-layout streams; split train/tune/holdout; record exact-match accuracy, coverage, false acceptance, total tokens (fit+audit+fallback), call counts, end-to-end latency, cost, break-even and failure rate.
- Distribution: compressed wheel per platform, raw extension size, installed footprint, cold import, transitive runtime dependency count; no hiding bundled shared libraries.
- Stress: 1/8/32 workers, registry updates while serving, invalid artifacts and worst-case bounded inputs. Compare baseline including fallback and Python overhead.
- Accuracy metric: zero observed false accepts on the independent gold release suite; no observed end-to-end accuracy regression on that suite; report one-sided 95% confidence bounds against the 1% accepted-case error budget. Report confidence bounds and critical mismatches, not only averages. Count every optimization failure as miss or error, never hide it.
- Release performance targets: p95 local hit <1 ms for typical <=4 KiB inputs and <=16 rules, p95 miss overhead <1 ms on declared reference host; compressed platform wheel <2 MiB target, measured with release build; zero mandatory Python dependencies. If not met, report measured results and block release; only the founder may authorize a versioned target change.
- Inference reduction: 70%+ on at least one real repetitive workload at required quality, not a universal promise. Include all learning/audit calls and tokens. No claimed savings until benchmarked.

Cost model: direct baseline = sum of original inference cost. Optimized = learning + fallback + audit + native compute and storage. Break-even when avoided inference cost exceeds all overhead. Provider prompt caching/batching must be enabled consistently in both baselines where appropriate. Do not equate reduction in call count with reduction in cost.

### 11. Testing strategy and release gates

| Gate | Required evidence |
|---|---|
| Core | cargo fmt --check; clippy -D warnings; cargo test --workspace, no core unsafe |
| Rule safety | malformed, ambiguous, UTF-8, max lengths, integer overflow, adversarial delimiters, conflict and schema tests |
| Learning | unseen values, unknown formats, mixed labels, duplicates, no train/holdout overlap, insufficient support, failed promotion |
| Concurrency | simultaneous decisions and generation swaps, disable/rollback, bounded resources, no callback under lock |
| Python | native extension import, typed values, fallback exactly once, exception propagation, no silent audit, namespace isolation, installed-wheel smoke |
| Package | Windows x86_64, Linux x86_64, macOS arm64/x86_64 target matrix subject to CI availability; CPython support matrix; artifact size; clean venv install |
| Supply chain | dependency review, cargo audit or equivalent, license review, reproducible lockfiles, release notes; no publishing without owner approval |
| Performance | versioned benchmark report with hardware, datasets, seeds, baseline settings and failures |

### 12. Build sequence

All work stays in one integrated project, with reviewable checkpoints rather than separate disconnected prototypes.

1. Foundation: Cargo workspace, core types/policy, PyO3/Maturin mixed package, CI, license, architecture, native smoke tests.
2. Engine: typed IR/compiler, bounded VM, immutable registry, route and skip reasons, FFI decision bridge, Python wrapper and fallback.
3. Learning: deterministic template discovery, candidate generation, train/holdout separation, confidence calculation, explicit approval and rollback.
4. Measurement: realistic fixtures, seeded adversarial tests, native/FFI microbenchmarks, end-to-end quality/cost comparisons and wheel checks.
5. Release candidate: docs, security policy, examples, clean-wheel matrix and review. Publish crates.io/PyPI only after package name availability, ownership and release approval are confirmed.

Follow-on roadmap: optional adapter for model-assisted IR proposal (no arbitrary execution), asynchronous scanning with backpressure, online drift monitoring and sampling, more expressive rule grammar, partial inference offloading with source evidence, native Node/Java bindings. Add features only when benchmark or actual user need justifies them.

### 13. Architectural decisions (ADRs)

| ID | Decision | Reason |
|---|---|---|
| ADR-001 | Rust first, Python thin adapter | Native core from day one; avoids rewrite and enables future bindings |
| ADR-002 | Embedded, synchronous first | Small footprint; no service or runtime dependency |
| ADR-003 | Restricted typed DSL | Bounded deterministic, auditable execution; avoid arbitrary generated code |
| ADR-004 | Conservative abstention and explicit promotion | Optimize coverage subject to quality, not unsafe auto-serving |
| ADR-005 | Cold learning separated from hot execution | Prevent request latency and concurrency interference |
| ADR-006 | In-memory by default; no automatic telemetry | Privacy, simpler install, bounded memory |
| ADR-007 | One engine across languages | Keep type and behavior semantics consistent |
| ADR-008 | Label provenance and independent holdout | LLM output is not ground truth |
| ADR-009 | Text-only extraction initially | Demonstrable product before general AI optimization |

### 14. Initial state and unresolved prerequisites

- Name availability and trademark/package namespaces are not verified. ZeroCall remains a working name.
- The repository, native engine and benchmarks have not yet been built. Architecture spec only.
- Local environment inspection found Python 3.12 but no rustc or cargo on PATH. A Rust-enabled build environment or toolchain setup is required before compilation can be verified.
- Selection of final dependency versions, minimum Rust version, ABI compatibility and wheel size requires actual build and CI.
- The first differentiating hypothesis is adaptive, conservative, framework-independent program synthesis with a tiny execution path. It must be tested against existing tools; novelty and superiority are not asserted.
- No GitHub repo or public packages have been created, and no credentials are needed for this specification.

## PART III — Strict implementation, verification and delivery contract

### Article 7 — Normative behavior and executable acceptance invariants

Every case below MUST be mapped to an actual automated test. Check native state, exact output and callback counts, not only a successful return code. The architecture in Part II supplies further invariants.

**Execution**

- E01 OFF mode calls original callback once, retains no examples and returns its original value/error.
- E02 OBSERVE never substitutes output; raw example retention requires explicit permission and configured limits.
- E03 SHADOW compares candidate without serving local output; returns original callback result. Do not duplicate a model call when the original operation already yielded comparison output. Extra audit calls are opt-in and budgeted.
- E04 SERVE returns complete local output only from an approved, enabled, scope-compatible rule satisfying every guard. Callback calls on accepted hit = exactly zero.
- E05 Any safe local miss (unknown format, invalid/unsupported input, conflict, ambiguity, exhausted budget) triggers exactly one original callback. Return finite non-sensitive miss reason. No fabricated success on infrastructure or conversion errors.
- E06 Output keys/types/values exact; bool is not integer, i64 overflow fails, required fields cannot be missing, no extra keys or silent null/float/string coercion. Object key order is not semantic equality.
- E07 Validate UTF-8 boundaries, empty input, NUL, Unicode whitespace, CRLF/LF, malformed decoding, repeated delimiters, injected prefixes and appended text. No implicit trim/normalization.
- E08 Complete input grammar match required. No local hit from prefix-only match, partial schema, duplicate capture, unsupported arrays/nesting or overlong token.
- E09 Same eligible input+scope+generation produces same output. Stable tie-break for equal-output rules; conflicting outputs abstain. No random priority or hidden external state.
- E10 Disabling/rollback atomically publishes snapshot. Decisions starting after publication cannot use obsolete disabled generation. In-flight may finish under original snapshot; document/test.
- E11 Rust core no callback/network access. SDK preserves exceptions and original miss return values; do not secretly retry, wrap arbitrary errors as success or claim original model output validated when it was not.

**Learning and evaluation**

- L01 Validate scope, schema and label provenance before fit; 3 distinct supporting examples minimum. Reject ambiguous/missing alignments; duplicate records do not increase support.
- L02 Synthesize real extraction operation; test unseen values, unseen formats and changed formats; report misses instead of discarding them.
- L03 Independent train/tune/holdout, source/record/time grouping where relevant, exact duplicate detection, lock final holdout before tuning. A leaked holdout is invalid; regenerate independent evaluation, never retune on it and reuse its score as unbiased.
- L04 Evaluation cannot activate or modify serving rules. Report accepted-correct, accepted-incorrect, abstained, total records, label source, evidence identity, conditional error bounds and configured policy.
- L05 Independently verified human or deterministic gold labels needed for serve approval. Teacher labels may support proposal and agreement diagnostics, never claimed as gold truth. If only teacher labels exist, candidate remains shadow-only under default policy.
- L06 Zero observed incorrect accepted results on independent gold holdout and zero observed end-to-end accuracy regression on gold release suite. For the default 1% error upper bound at one-sided 95% confidence, with zero errors require at least 299 independent representative accepted holdout cases per qualifying rule/format. Any gold mismatch rejects promotion. No aggregate mask of bad formats. Finite evidence does not guarantee future correctness.
- L07 Report empirical conditional error and assumptions, not invented semantic confidence probabilities. New format or distribution can invalidate past reliability. Small samples inactive/shadow.
- L08 Explicit approval binds exact candidate identity, task/scope/revision, schema, dataset/evidence/evaluator identity, policy epoch and generation. Stale, cross-scope, modified or insufficient evidence cannot activate. Do not trust a mutable JSON approval boolean.
- L09 Atomic disable/rollback may only restore a previously approved, compatible generation. Revalidate after relevant schema/prompt/model/grammar/policy updates.
- L10 No silent audit/model double calls; separate audit budget. Changed observed behavior may disable rules; teacher disagreement is not proof of ground truth.
- L11 Import untrusted, size/version/schema/grammar validated, always inactive pending local approval. Malformed artifact cannot produce hit.
- L12 Cross-tenant example, rule, label and artifact separation. Clearing data by scope works and cannot leak sensitive literals in diagnostics.

**Resource/performance**

- P01 Hot path does no network, disk writes, fitting, model inference, new regex compilation or background spawning. No unbounded execution. Miss overhead measured, including no-rule case.
- P02 Short snapshot lock, no callback under native lock, detach Python interpreter only with owned Rust data, no Python access during detach. Concurrent decisions, publication, disable and callback re-entry tested.
- P03 Limits enforced before unbounded allocation/deserialization; capture/compile/search/global byte caps and aggregate caps under parallel fitting. Candidate-limit overflow abstains if conflicts unresolved. No silent eviction of active rules.
- P04 Native init and clean Python import do not require API keys, GPU, mandatory third-party Python dependencies, internet or server. No hidden downloads.
- P05 Native counters and SDK callbacks distinguished. Actual hit/miss/audit/provider exception counts, saturating overflow handling, honest denominators and zero cases. No claiming saved calls for shadow/audited calls that still hit model.
- P06 No unsafe Rust in core. FFI glue isolated and reviewed; malformed input must not crash interpreter or abort process for routine errors.

### Article 8 — Reference datasets and verification depth

Use at least three independently labeled workload families, e.g. invoice text, structured logs and support metadata/product-feed text. Include varying values, distinct sources, new templates and corrupted/ambiguous inputs. Synthetic fixtures test mechanics; they do not establish realistic provider savings. Use lawful, appropriately licensed or user-approved data; protect personal data, record label provenance and dataset versions. Training, tuning and holdout manifests are immutable once used to report final performance.

Minimum golden cases (add many more):
- Train on separate records e.g. invoice ID INV-1001 and amount 45000 paise with predictable labels, then INV-1002 with 66000 and INV-1003 with 12000. Learn actual text capture. Held-out INV-9042 with 75600 returns those exact new values, not training output.
- Duplicate delimiter, unexpected total, altered field label, missing amount, overflow or appended instruction: abstain and original callback once.
- Zero versus missing amount: zero remains zero, missing is not converted into zero. Negative and min/max i64, sign/leading-zero policy, non-ASCII numerals, scientific notation, Unicode and malformed encodings deliberately tested.
- Two eligible conflicting rules → fallback. Same text in different scope/version → no accidental reuse. Imported unapproved rule → no hit.
- Provider throws → same error propagated once; no synthetic default. Provider return on miss is not secretly corrected.
- Duplicate training input, contradictory labels, unsupported fields, teacher-only evidence, insufficient holdout, tampered report, stale generation and changed policy: prevent approval.
- For zero errors and 1%/95% threshold, n=298 is insufficient, n=299 may qualify only if independent representative gold and all other criteria met. Any wrong accepted gold result rejects. No eligible cases, zero denominators, empty metrics handled honestly.
- Long text, many tasks, concurrent fits and oversized/invalid imports: bounded safe behavior. Raw prompt absent from default logs. No unexpected local-input network call.

Mandatory test types: unit, integration, table-driven edge cases, randomized/property invariants with recorded seeds, fuzzing artifact and VM inputs, concurrency/stress, native installed-wheel end-to-end, negative promotion paths, benchmark harness and independent code review. Dev-only tooling is permitted. Measure coverage where possible, but prioritize safety-critical branches and executable invariant coverage, not vanity metrics. Every E/L/P case and ZC requirement must map to code/evidence.

Independent verification is required for release: a reviewer separate from implementation where authorized/available, or documented human independent review. Inspect actual code, tests, security, resource caps, FFI, packaging and benchmark evidence; reproduce from clean checkout. Self-reported PASS is not independent verification. If unavailable, mark pending and block public release.

### Article 9 — Benchmark and release gates

Before measuring, lock dataset splits, baseline configs, metric and reference host. No post-hoc deletion of slow, wrong or failed cases. Record CPU, memory, OS, toolchain, versions, concurrency, warm-up, iterations, seeds, sizes, rule counts, artifact identity and raw measurements. Compare same host/load/config and disclose differences. Include cold and warm, p50/p95/p99, throughput, RSS/allocations and failed cases. Repeat across runs. Distinguish native times from Python FFI overhead. Benchmark deactivated feature overhead too.

| ID | Required release outcome |
|---|---|
| RG-01 Accuracy and behavior | 100% required tests pass; zero observed wrong local acceptances on independent gold data, zero observed end-to-end gold regression; rule-level evidence and statistical bound recorded |
| RG-02 Rust quality | Format, Clippy warnings denied, all workspace tests, dependency/security/license checks pass exact commit; zero known unresolved release defects; no unsafe core |
| RG-03 Net inference reduction | At least 70% actual net model-call reduction including learn/audit on at least one real repetitive workload meeting quality gate; 90–95% stretch, not universal guarantee. Report actual token and net cost reduction separately |
| RG-04 Hot hit | p95 under 1 ms SDK-to-native-local-result on declared reference host, warm release build, typical supported <=4 KiB input and <=16 candidate rules; report Rust-only and end-to-end |
| RG-05 Miss overhead | p95 under 1 ms wrapper/decision overhead excluding original model latency on same declared workload; report full fallback latency too |
| RG-06 Footprint | Compressed wheel under 2 MiB per claimed platform; exact wheel/native/installed sizes, zero mandatory external Python dependencies; no hiding shared libraries |
| RG-07 Resources | All caps, concurrency, rollback, malformed input/import and memory tests pass; measured RSS/allocations; no unexplained growth |
| RG-08 Integration | Clean wheel install/import and actual native fit/approval/hit/miss outside repository; real SDK tests across claimed CPython/platform versions |
| RG-09 Security/privacy | Dependency vulnerabilities evaluated; license/secret scan; privacy/no hidden telemetry assertions; no known unresolved defect within released scope; no hidden retention or vendor network |
| RG-10 Documentation/review | All required behavior traced to evidence; independent review complete; clean examples, reproducible build steps and honest limitations |
| RG-11 Publication authority | Package namespace/ownership verified; founder approval for exact reviewed commit/artifact hashes; no publish/paid actions without authorization |

**NO-GO if any RG is not PASS.** A preview may be handed back with outstanding gates clearly marked; never call it production-ready. Only a versioned founder-approved amendment may change a gate. Retain original test/measurement and amendment. An unavailable tool, dataset, credential, reviewer, platform or benchmark host means BLOCKED, not PASS. Continue independent work.

Quality outranks speed. Do not skip guards or silently return cached values to hit a latency goal. 2 MiB = 2,097,152 bytes; compare exact compressed platform wheel, not source archive or core alone. Measured RSS may exceed logical storage caps due to overhead; show both. Targets represent release decisions, never already-achieved metrics.

**Cost accounting:** direct_calls = actual baseline model invocations; optimized_calls = all model-based proposal/learning calls + fallbacks + audits + other model invocations. Net call reduction = 1 − optimized_calls / direct_calls. Include amortized learning, validation, audit, native CPU/storage, and maintenance expense in the economic analysis; token/cost savings must use actual provider usage/pricing when authorized. Enable same relevant baseline provider caching/batching settings. Do not equate call reduction with cost reduction. A mock provider measures mechanics; no actual API savings claims without actual evidence. Example (hypothetical): 100,000 baseline calls, 10,000 fallbacks + 900 audit + 500 learning = 11,400 calls, 88.6% reduction. Not a ZeroCall measurement.

### Article 10 — Build and CI execution

Pin tested stable Rust toolchain/MSRV and dependency versions. Verify Python 3.10+ claims on real CPython builds including platform-specific ABI constraints. Minimum build pipeline (adjust flags for feature/linking/platform issues only with equivalent verified checks; never remove required check):

    rustc --version
    cargo --version
    python --version
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --locked
    cargo test -p zerocall-core --locked
    # Install reviewed maturin version in isolated Python environment.
    maturin develop --release --locked
    python -m unittest discover -s tests/python -v
    cargo bench -p zerocall-core --locked
    maturin build --release --locked
    # Install real wheel in fresh environment outside source tree.
    # Run import and real native fit/approval/hit/fallback tests.
    # Run approved dependency, license, vulnerability and secret checks.

PyO3 extension linking may require separate feature configurations; report and verify equivalent jobs. Release builds must be tested, not solely debug. CI actually runs commands, checks exit status, fails on mandatory failures; no continue-on-error for gates, stale results or fake CI logs. Target Windows x86_64, Linux x86_64, macOS arm64/x86_64, tested CPython versions. No unsupported platform claim. Lockfile and toolchain changes reviewed for semantic/MSRV impact.

### Article 11 — Repository deliverables and handoff

Mandatory completed project artifacts:

1. This constitution at repository root. Recommended place as AGENTS.md if agent tooling expects it, or a linked canonical ZeroCall-CONSTITUTION.md; no divergent copies.
2. Rust workspace, native Python bridge and real SDK, toolchain/lockfiles/build configuration, working source, tests, versioning and CI.
3. README with actual install/use examples, OFF/OBSERVE/SHADOW/SERVE semantics, labeling and approval thresholds, fallback, privacy, unsupported cases and performance caveats. Examples tested using installed package.
4. docs/requirements-matrix.md: every requirement ID and gate, implementation path, test/evidence path, status, exact commit identity and reviewer; include all blockers.
5. docs/adr/ for accepted architecture decisions; API docs, lifecycle, threat model, data policy, LICENSE, SECURITY, CONTRIBUTING and supported platform matrix.
6. Benchmark harness, datasets/manifests/labels/licenses, raw results, scripts, reference host details, measured quality/cost/latency/size and failures. Never fabricate benchmark.
7. Test evidence and failure history, reproducible commands, exact final branch/commit and resolved findings. No known defect may be hidden.
8. Release checklist and candidate manifest: version, reviewed SHA, wheel filenames/SHA-256 hashes/platform tags, tests, benchmark files, findings, limitations, RG status. Publish only on explicit founder GO.

Every agent handoff MUST state:

    Project: ZeroCall
    Constitution revision:
    Scope and requirement IDs:
    Base SHA / candidate SHA:
    Changed paths:
    Actual implemented behavior:
    Exact commands run and observed outcomes:
    Tests passed / failed / skipped / not run:
    Benchmark results and evidence paths:
    Accuracy, security, privacy and edge cases checked:
    Defects, limitations and blockers:
    Remaining work and next concrete action:
    Each RG: PASS / FAIL / BLOCKED / NOT_RUN:
    Release decision: GO only after ALL gates and founder approval; otherwise NO-GO.

No fake success, vague "everything done", invented progress percentage, screenshots-only validation, hiding of failures or unverified commits. If asked for status, provide facts, not marketing. If blocked, give exact consequence and required resource/decision. Do not claim an implementation exists merely because its architecture does.

### Article 12 — Final constitutional priority

1. Correctness, safe abstention and preservation of caller semantics.
2. Security, privacy and task/tenant isolation.
3. Reproducible engineering evidence and reliable integration.
4. Low latency, small footprint, actual net cost/inference reduction.
5. Coverage, automation and feature expansion.

Any feature compromising a higher priority is unacceptable. A fast wrong result is a failure. A benchmark hiding costs or wrong outputs is a failure. A green suite that never exercises the actual native runtime is a failure. A library that merely caches previous answers is not ZeroCall.

**Do not manufacture certainty. Build, test, measure, disclose, fix, and repeat. The founder expects a working, verifiable product, not an impressive-looking repository.**

**END OF BINDING SPECIFICATION — ZEROCALL / ZC-CONST-001 / REVISION 1.0**
