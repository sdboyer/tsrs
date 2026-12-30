# hypercase spike: dissecting tsrs and tsgo

A design note for representing tsrs's tests in
[hypercase](https://github.com/sdboyer/hypercase), so that tsgo (the Go
compiler in microsoft/TypeScript's `tsc/`) and tsrs write their outputs for
the same inputs side by side, and hypercase compares them. It records what
the analysis found, the design that follows, and what the thin slice showed.
Pin: microsoft/TypeScript 715a8bf8 (7.1.2), hypercase 58b654db.

How the relations below were traced: x/tools `callgraph -algo=vta` over
`tsc/internal/testrunner`'s tests, gopls (`call_hierarchy`, `references`,
`workspace_symbol`) over `ts-ref/tsc`, rust-analyzer call hierarchies over
tsrs, and `cargo metadata` for the crate graph.

## 1. Triage

Each bucket of tests, with its size, its intent, and a verdict. A bucket is
converted only when both are clear: how it maps onto hypercase's concepts,
and what conversion improves.

| Bucket | Size | Intent | Verdict |
|---|---|---|---|
| Compiler + conformance | 13,213 files (7,265 + 5,948) → 15,854 configured variants; 47,556 reference baselines | tsrs's compiler matches tsgo's on upstream's own corpus | **Convert** |
| Stage oracles (scanner, AST, binder, printer, sourcemap, …) | the compiler corpus + libs | localize a difference to the stage that introduces it | **Convert**, as dump tests over Program |
| tsrs's project corpora (regressions, flow-memo, split-check, instantiation-budget, slow-checks, contentmapper) | ~180 | reproductions of tsrs bugs, judged against pinned tsgo's `tsc -p` output | **Convert** |
| tsc / tsbuild / watch scenarios | 775 baselines | incremental and build behavior, step by step | Defer |
| Fourslash | 4,398 Go test files, 1,788 baselines | language-server behavior | Defer |
| Lint (tsgolint port) | 62 rules | rule diagnostics match tsgolint's | Defer |
| Node API | 1,254 SDK tests, 16 goldens | the JS API behaves alike on both servers | No |
| Determinism snapshots, wasm diff | 22 projects; sampled cases | the same output across runs, schedules and builds | Defer (hyperproperties) |
| Per-crate integration tests | ~2,000 `#[test]` | unit-level behavior with inline asserts | No |

**Compiler + conformance.** Maps directly: the harness-format test file is a
corpus type; each `// @opt: a, b` configuration a variant; one test per
baseline kind (`errors`, `types`, `symbols`, `js`, …), each named alike in Go
and Rust, so hypercase's built-in cross-check compares them. tsrs's skip list
becomes probes, `known-differences.txt` becomes markers on the cases they
concern, and `fast-baselines` a mode's tests. What improves: today tsrs's
outputs are never committed, results land in `target/test-results/`, and pass
counts are copied into `docs/COMPATIBILITY.md` by hand. Converted, every case
has a committed outcome in both languages, a change to tsrs shows as a ranked
diff across inputs (`hypercase report`), and a pin bump shows what upstream
changed, case by case, before tsrs is touched.

**Stage oracles.** Each is a Go program and a Rust example that print the
same dump, compared by hash, run by hand. Converted, they become tests of the
same name in both languages over the same cases, run on every change, so a
`.types` difference arrives with the answer to whether the AST or the binder
already differed.

**Project corpora.** Expected outputs are captured by hand from pinned tsgo,
and the same fixtures are checked in four places (`tools/regressions.sh`, the
determinism sweep, tsrs_cli tests, the wasm diff). Converted, the Go side is
written by an update, not by hand, and the fixtures reach Program, so they get
the compiler cube's tests too.

**Deferred and declined.** tsc scenarios are sequences of edits, which
hypercase's variants (independent edits of one base) don't model, and their
Go side is a Go-only recorder whose product Rust reads, which hypercase
doesn't support yet (a sparse converter). Fourslash's inputs are Go test
bodies, and one Go harness drives either server: the implementation varies
under one harness, which is a custom dimension, not hypercase's language.
Lint is a third upstream (tsgolint) and could join at Program later. Node
API and per-crate tests have no corpus to speak of.

## 2. Ledger of the converted buckets

| Bucket | Inputs: who, where | Expectations: who, how, where | Tolerance today |
|---|---|---|---|
| Compiler + conformance | upstream; `tsc/testdata/tests/cases/{compiler,conformance}`, read in place from `ts-ref` | upstream's Go harness via `baseline.Run`; `tsc/testdata/baselines/reference`, read in place | `SKIPPED_TESTS` (42), `CONCURRENT_SKIPPED_TESTS` (3), `SKIPPED_EMIT_TESTS` (8), `options::unsupported_reason`, `known-differences.txt` (5) + accepted files, `fast-baselines` (14) |
| Stage oracles | the same corpus, split into units | Go programs in `tools/oracle/*`, copied into `ts-ref/tsc/cmd/` to build; Rust `crates/*/examples/*_oracle.rs` | none; manual |
| Project corpora | tsrs; `testdata/<corpus>/<case>/` | by hand from pinned tsgo, `expected.txt` (+ `expected.fast.txt`) | none |

Upstream's reference baselines are, by construction, the Go side's outputs
at the pin: every upstream suite writes through
`internal/testutil/baseline/baseline.go` `Run`, which compares with the
reference and writes a local file only on a difference, and `hereby
baseline-accept` copies local to reference.

## 3. Types and flows

`cargo metadata` shows tsrs's crates mirror tsgo's packages stage for stage
(scanner → parser → binder → checker → transformers, printer, declarations →
compiler; tsoptions, module and modulespecifiers beside them).

The harness, from the call graph of `runSingleConfigTest`:

```text
test file ──makeUnitsFromTest──▶ units (+ tsconfig unit, symlinks, global options)
          ──GetFileBasedTestConfigurations──▶ one configuration per variant
units + configuration ──newCompilerTest──▶ root files, other files, harness + compiler options
          ──harnessutil.CompileFiles──▶ CompilationResult
                 pre-emit Program ─▶ diagnostics
                 post-emit Program ─▶ emit ─▶ diagnostics again
CompilationResult ──verifyDiagnostics──▶ .errors.txt      (tsbaseline.DoErrorBaseline)
                  ──verifyTypesAndSymbols──▶ .types, .symbols (DoTypeAndSymbolBaseline)
                  ──verifyJavaScriptOutput──▶ .js (+ .d.ts, DtsFileErrors: recompiles)
                  ──verifySourceMapOutput/Record──▶ .js.map, .sourcemap.txt
                  ──verifyModuleResolution──▶ .trace.json
                  ──verifyContentMapper──▶ .contentmapper
```

Inside Program, per gopls: parsing happens in the file loader
(`fileLoader.parseSourceFile`), with `ast.SourceFileParseOptions` carrying
`ExternalModuleIndicatorOptions` derived from the compiler options
(`moduleDetection`, `jsx`) and from file metadata the loader computes (module
format from the package.json scope). Binding happens on demand per file
(`binder.BindSourceFile`, called from `Program.bindSourceFiles` and
`GetBindDiagnostics`). So the real order is Compilation → Program (resolve +
parse) → bind → check → emit, and a file's AST depends on its configuration
and its package scope: a parse stage cannot sit before configuration.

What upstream's harness needs from `*testing.T`, per the call graph:
`CompileFiles` uses `t.Context()`, `t.Fatal` and `t.Helper`; every `verify*`
step runs inside `t.Run`; `DoTypeAndSymbolBaseline` opens `t.Run("type")` and
`t.Run("symbol")`; `SkipUnsupportedCompilerOptions` calls `t.Skipf` after
compiling. Only `GetErrorBaseline` returns its text; every other baseline
exists only as the argument to `baseline.Run`, which fails the test on a
difference from the reference, or with "new baseline created" where there is
none.

tsrs's harness has the same shape, per rust-analyzer's call hierarchy of
`run_single_config_test` (`crates/tsrs_testrunner/src/compile.rs`):
`make_units_from_test` → `find_configuration` → `parse_test_ts_config` →
`split_units` → `compile_files` (a `vfstest` map file system with the
bundled libs, an output-recording file system, `new_compiler_host`,
`compile_files_with_host_emit` for Program and emit, then
`fuzz_check_order`) → `do_error_baseline`, `verify_types_and_symbols`,
`verify_javascript_output`, `verify_source_maps`, `content_mapper_baseline`.
Unlike upstream's, it returns its baselines as values
(`ItemResult::Baseline`), so a hypercase test can commit them directly. Its
one caller is `worker::run_item_with`.

The stage oracles don't go through Program. `binder_oracle`'s `dump_unit`
parses each unit with default `ExternalModuleIndicatorOptions` and binds it
directly; `ast_oracle`'s `dump` rebuilds the options from command-line
flags. Both approximate what the file loader computes from the
configuration and the package scope. Dump tests over Program's source files
use the loader's real options, which is a second reason, beside the order
above, to make the AST and binder dumps tests over Program rather than
converters before it.

## 4. Design

**Input types.** Two, each a directory under the corpus root
`hypercase/corpus/testdata/`:

- `compiler`: one upstream compiler test. `in/test/<its path under
  tsc/testdata>` holds the harness-format file; a variant per configuration
  that has reference baselines holds `in/configuration/name`, the
  configuration as upstream's harness names it (`target=es2015`). The base
  holds what the variants share; a test whose directives give several
  configurations runs none unconfigured, so its base runs nothing past the
  units (hypercase#277).
- `project`: one of tsrs's project corpora, or an issue's reproduction, its
  files under `in/project/`.

**Converters and tests**, the same names, descriptions and outputs in both
languages. The slice's graph is the first block; `hypercase-spike-dumps` adds the
second, whose stages the `program`, `load`, `parse` and `bind` bullets describe:

```text
compiler ──units──▶ Units ──compile──▶ Baselines ──▶ errors, types, symbols, js
project  ──▶ tsc

(hypercase-spike-dumps)
compiler ──units──▶ Units ──program──▶ ProgramOf ──▶ ast, binder
                      └────parse───▶ Parsed ──▶ bind
project  ──load───▶ ProgramOf ──▶ ast, binder
```

- `units` reads upstream's file at the pin, after checking that the
  archive holds it, splits it as the harness does, and writes `units.txt`.
- `compile` runs the compiler-test harness in the case's configuration:
  upstream's own runner in Go (through `T.Testing`, section 6), tsrs's port
  in Rust. Its baselines are the four tests' outputs, named as upstream
  names them.
- `program` builds the harness's program; `load` builds the program `tsc
  -p` builds for a project. The two are the convergence point: `ast` and
  `binder`, the AST and binder oracles' dumps of the files the input wrote,
  run over both corpora.
- `parse` parses each unit alone with options rebuilt from the directives,
  as the AST oracle does, and writes its dump; `bind` binds those files and
  writes the binder dump. With `ast` and `binder` they are the "explore
  both" comparison (section 7).
- `tsc` runs `tsc -p . --pretty false --singleThreaded` on a project, and
  writes what a regression's `expected.txt` holds. A tsconfig that sets
  `checkers` drops `--singleThreaded`, and `fast-random-2`'s variants give
  tsrs fast-mode arguments in its place (Perturbations, section 7).

The command line hands its program to test hooks only on its incremental
path (`testing.OnProgram`, in both languages), so `load` builds the program
as the non-incremental path does, and `tsc` checks the command line
itself.

**Tolerances.** tsrs's skip lists become probes where the input can never
apply (none in the slice: the importer takes only configurations with
reference baselines). `known-differences.txt` becomes accepted differences
on the cross-language comparison: a `differences` section in the input's
archive, one line per test (section 6). Its `kind` column has no
counterpart yet: a `varies` entry, whose output depends on scheduling, is an
execution axis (below). Bugs become gaps. The pass
floors go: every case is in the matrix.

**Execution axes** (checker count, the fast preset, check order) enter the
slice as perturbations of projects: `checkers-4`, `fast-random-2` and
`reversed-files` (section 7). Fast mode and the checker assignment are
process-wide (`tsrs_core::fast`, a `OnceLock` for the assignment), and so is
the harness's checker count (`TEST_CHECKERS`), so a run of each needs its own
process: the Rust `tsc` runs `fast-random-2`'s cases in a child process. A
custom dimension (hypercase#102) would make each axis one dimension of the
same cases.

## 5. Two repositories

Upstream's inputs and the Go side's outputs live in microsoft/TypeScript;
tsrs's outputs and its own corpora live here. The slice's shape:

- **A Go harness in tsrs.** `hypercase/` is a module named
  `github.com/microsoft/TypeScript/tsc/tsrshypercase`, with a `replace` to
  `ts-ref/tsc`; its package is `hypercase/go/corpus`. The module contains the corpus, `hypercase/corpus`,
  because `go test` doesn't recheck a file outside the module before it
  reuses a cached result: with the module at `hypercase/go`, a cached pass
  outlived an edit that failed the run (hypercase#282). What the harness
  reads from `ts-ref` (upstream's inputs and reference baselines) is outside
  it still, so a run after the pin moves needs `-count=1`. Go applies its internal-package rule by import path, so the
  module imports `tsc/internal/testrunner`, `harnessutil`, `execute` and
  `compiler` directly; the same package under another module path fails
  with "use of internal package not allowed". Nothing is copied into
  `ts-ref`, unlike the oracles. Its registry lands at tsrs's top,
  `testdata/hypercase/go/`, beside Rust's, so hypercase's one-repository
  rule holds.
- **A Rust harness in a workspace of its own**, `hypercase/rust`, because
  hypercase's exact `serde_json` pin and its `arbitrary_precision` feature
  would otherwise change serde_json for every tsrs crate in a test build
  (hypercase#276). Its lockfile is seeded from tsrs's, so every other shared
  dependency resolves to tsrs's version, and its target directory is tsrs's.
- **Imported inputs.** `hypercase/import.mjs` copies 31 upstream tests and
  10 regressions into archives, at the pin it verifies. Half of upstream's
  inputs lack a final newline, which an archive can't hold
  (hypercase#275); the importer adds one, and the harnesses run upstream's
  file. A native adapter reading upstream's layout at the pin would remove
  the copy and the name map (hypercase#271).
- **The witness** (`hypercase/witness.mjs`): the Go side's baselines must
  equal upstream's reference baselines, and each project's `tsc` output the
  `expected.txt` tsrs captured from tsgo.

The design is filed as hypercase#271.

## 6. hypercase changes

| Change | Issue | State |
|---|---|---|
| A case runs Go code that needs a `*testing.T`: `hypercase.ChildProcess()` runs the package's cases in a child process, where `T.Testing(f)` gives f its own `*testing.T` | hypercase#270 | draft PR hypercase#289; works with concurrent inputs; open: `t.Setenv`/`t.Chdir` under both options, and review findings (on the issue) |
| Accepted differences on the cross-language comparison: a `differences` section, one line per test's pair of cases, citing a document; a line whose cases agree again fails as stale | hypercase#257 | draft PR hypercase#290; open review findings on the issue. Both branches are merged into branch `tsrs-spike`, which both harnesses use |
| One hypercube across two repositories | hypercase#271 | design |
| Outputs in hypercase's own subtree, so identical files share a git object | hypercase#248 | open |
| An archive can't hold a file with no final newline | hypercase#275 | filed |
| The Rust crate's serde_json pin and features | hypercase#276 | filed |
| The base of an input whose every run is a variant | hypercase#277 | filed |
| A Rust run prints a passing summary before its failing root check | hypercase#278 | filed |
| Outputs that depend on what the process ran before | hypercase#279 | filed |
| Concurrent inputs, for a corpus of this size | hypercase#263 | merged (PR 264); numbers added. The Rust harness's registered functions are `Arc` |
| The stack of concurrent inputs' archive threads | hypercase#280 | filed |
| `go test` caches a pass across archive edits when the corpus root is outside the module | hypercase#282 | filed |
| Execution axes as custom dimensions | hypercase#102 | open; tsrs's case added |

## 7. Slice results

The slice: 31 upstream compiler tests (42 cases with their configuration
variants), chosen to cover configurations, a tsconfig unit, JSX, declaration
emit, module settings, the one input whose difference tsrs accepts
(`regexInvalidUtf8WithUnicodeFlag`), a test with fast-preset baselines
(`circularBaseTypesCheckOrder`, run here in the default mode only) and the
input that needs the deepest stack (`binderBinaryExpressionStress`, under
Stack below), plus 11 of tsrs's regressions and oxc-project/tsrs#1481's
reproduction as projects. 7 tests (the `units` and `compile` converters, and
`errors`, `types`, `symbols`, `js` and `tsc`), 366 cases per language with
the projects' perturbation variants. The stage dumps that "explore both"
added (`program`, `load`, `parse`, `bind`, `ast` and `binder`) are on the
branch `hypercase-spike-dumps`, where the findings below that need them were
made; they were most of the slice's bytes and CPU and none of its parity
claim.

**Witness.** The Go side's 138 baselines equal upstream's reference
baselines; all 11 regression projects' `tsc` output equals tsrs's `expected.txt`,
and the reproduction's equals the `expected.txt` that oxc-project/tsrs#1503
adds for it. The
Rust side's baselines equal the references but for the three that
`known-differences.txt` lists, and its 11 projects' output matches too.

**Cross-language check.** The two languages commit identical files for every
case but 9: five fast-mode variants (under Fast mode below) and four on
`regexInvalidUtf8WithUnicodeFlag`: `units`, `js`, `types` and `symbols`.
tsrs reads the invalid byte 0x80 as U+FFFD, and each output that quotes the
source shows it. `known-differences.txt` lists only the three baselines;
`units` is the same difference, and with the dumps, so were `parse`, `ast`,
`bind` and `binder`. The archive's `differences` section accepts all 4, each line naming the
test's Go and Rust cases, `docs/DEFAULTS.md#command-line` (where tsrs
documents the behavior) and the reason; both languages' runs pass. Removing
one line fails both runs at that test; a line for a test whose cases agree
(`errors`) fails both as stale.

With the dumps, the check found one difference besides: the binder dump printed private
names with the class symbol's id (`@@#23@#field` against `@@#25@#field`),
which comes from a process-wide counter, so it depended on what each
harness had run before. The dumps now renumber the ids; hypercase#279 asks
for a check that would catch such an output in one language.

**Explore both** (on `hypercase-spike-dumps`). Over the 42 compiler cases:

- `bind` and `binder` agree in every case. The rebuilt options gave the same
  binder results as the program's real ones throughout the slice.
- `parse` and `ast` differ in 13 cases, only in node flags that later
  stages set: the binder's HasImplicitReturn and ExportContext, and
  ThisNodeOrAnySubNodesHasError, which a checker query computes. No
  structure, diagnostic or module-indicator line differs.

So the dump over Program shows the parser's product after the binder and
checker have changed it, and the rebuilt `parse` shows it alone. The
rebuilt options were right for every case here; the slice has no input whose
module detection depends on a package.json scope, where they could be wrong.

**Injected faults** (Rust, each reverted, with the dumps):

| Fault | Cases that failed |
|---|---|
| The parser ignores a line break after a modifier keyword | `asi-abstract`: `parse`, `ast`, `bind`, `binder`, `errors`, `types`, `symbols` |
| The checker drops TS2774 | `uncalled-function-checks-in-conditional`: `errors` |

The faults localize, read as signatures: a parser fault fails `parse` and
most of what follows; a checker fault fails `errors` alone, with every dump
agreeing. hypercase lists the failed cases alike; the converter graph doesn't
connect `parse` to `ast`, since the parser runs inside `program` and
`compile` too, so the signature is the reader's to know. When the checker
fault removed the input's only diagnostics, the error baseline vanished, and
an update leaves a vanished output's section in place: it has to be deleted
by hand.

**Convergence.** `ast` and `binder` run over both corpora in both
languages, and agree on all 11 projects.

**Scale.**

| | slice | full corpus, extrapolated |
|---|---|---|
| Archives | 40, 2.2 MiB | |
| Outputs per compiler case, both languages | 20.7 KiB (6.3 KiB baselines, the rest dumps) | ~320 MiB for 15,854 cases (~98 MiB without dumps) |
| Go run, one input at a time | 2.2–2.9 s | ~13 min (by case count) |
| Rust run, `dev` profile (opt-level 0), one input at a time | 8.3–9.2 s (8.9–9.7 s CPU) | ~39 min of CPU (below) |
| Rust run, tsrs's `ci` profile (optimized), one input at a time | 0.8–1.0 s (0.9–1.1 s CPU) | ~7 min of CPU (below) |

The table's figures are for the slice before `binderBinaryExpressionStress`
joined it (40 archives, 541 cases). The slice's tests are smaller than
upstream's average, so storage is a floor.
972 KiB of the 973 KiB each language writes is identical to the other's, and
inside one archive git can't share it; hypercase#248's subtree would halve
it. The Go side's baselines duplicate upstream's references, which `ts-ref`
already holds.

**Where the time goes.** The harness is its own workspace, so it builds with
tsrs's `dev` profile (opt-level 0) unless told otherwise; tsrs's `ci`
profile cuts the slice's Rust run six- to ninefold. Against tsrs-test, over
the slice's 31 upstream tests with the same outputs (tsrs-test compares only
error baselines unless `--baselines` asks for more), CPU on the host, two
runs of each, the harness registering successively more tests:

| Rust, the slice's 31 upstream tests | `dev` | `ci` |
|---|---|---|
| tsrs-test, `--baselines types,symbols,js`, one worker | 2.5 s | |
| harness: `units`, `compile` and the four baseline tests | 1.8–2.1 s | 0.22 s |
| \+ `program`, `ast`, `binder` | 4.4 s | 0.73 s |
| \+ `parse`, `bind` (the whole harness) | 6.6 s | 1.15 s |

The harness's share that checks parity costs what tsrs-test costs: hypercase
itself adds little. Two thirds of the harness's CPU in `dev`, four fifths in
`ci`, is the stage-dump work that exploring both routes added, which
tsrs-test doesn't do: `program` compiles each configuration a second time to
get a Program, though `compile`'s result holds one, and `parse` and `bind`
parse and bind again with rebuilt options. tsrs-test's full suite, `dev`,
with the same outputs, took 109 s on 18 workers (879 s of CPU), about 350
times its slice; scaled by that ratio, the whole harness would take about 39
minutes of CPU in `dev` and 7 in `ci`, and its parity share about 80 s in
`ci`, one input at a time. The Go figure includes the second run of
upstream's harness per input.

**Stack.** tsrs-test runs its items in worker processes on 256 MiB stacks;
hypercase runs a Rust case on the main thread (8 MiB), and the concurrent
inputs PR (hypercase#263) on 8 MiB archive threads (hypercase#280). tsrs-test's full suite,
rebuilt with 8 MiB worker stacks, crashed on 2 of its 15,854 items with a
stack overflow (with error baselines alone and with types, symbols and js), `binderBinaryExpressionStress` and its JS twin; with 2 MiB,
on 7 items of 5 tests (adding `flowLoopDepthCheckOrder`,
`flowLoopTooDeepCheckOrder` and `largeControlFlowGraph`). Imported into the
slice, the 5 tests gave the same split in the harness: with `dev` the main
thread's 8 MiB overflowed on the two stress tests and aborted the whole run,
16 MiB passed; with `ci`, 4 MiB passed and 2 MiB overflowed. The harness now
runs `hypercase::main` on a thread with tsrs-test's stack, and keeps
`binderBinaryExpressionStress` as the input that needs it. Concurrent
inputs can't take that fix from the harness: the archive threads' stack is
the PR's. With the dumps, the stress test's archive was 4.0 MiB, 3.7 MiB of it the
`parse` and `ast` dumps in both languages, whose indentation grows with the
expression's depth; without them it is 292 KiB.

**Concurrent inputs** (measured with the dumps). Against hypercase's main, with the harness's
registered functions moved to `Arc` (none needed more to be `Send + Sync`)
and `concurrent_inputs()` registered, the `ci` build on 18 threads took the
slice from 1.90 s to 1.33 s (medians of 5, the test binary run directly; main
can't read the `differences` section, so one archive's cases dropped out).
Without `binder-binary-expression-stress`, from 1.34 s to 0.58 s, of which
0.31 s is fixed (a run that matches no test). An archive's cases run in
order, so the largest archive bounds the run: here the stress test, whose
dumps are 3.7 MiB. The `dev` build aborted on that archive's 8 MiB thread
(hypercase#280).

**What tsrs tracks today, for comparison.** CI gates parity with the
conformance job (both checker modes and a scheduling sweep, under
`known-differences.txt` and `fast-baselines`), the regression script, the
fourslash gate's pass floor, and the Node API comparison; the repository
and DefinitelyTyped comparisons write markdown reports to their job
summaries; parity counts live in `docs/COMPATIBILITY.md`, measured by hand.
Nothing records a per-case outcome over time. Converted, each case's outcome
is committed in both languages, and `hypercase report` ranks the changes
between two revisions.

**Perturbations.** The project corpus has four, declared in both
languages (`hypercase/go/corpus/perturb_test.go`,
`hypercase/rust/tests/corpus/perturb.rs`):
- `checkers-4` sets `"checkers": 4` in the tsconfig. `tsc` then drops
  `--singleThreaded`, which in tsgo overrides an explicit `checkers`
  (checkerpool.go).
- `reversed-files` reverses a tsconfig's `files` list. 5 of the 11 projects
  list two or more files.
- `mutated` applies one `tools/mutate` edit per source file through
  `hypercase/mutate-one.mjs`. Both languages run that script, so their
  variants match.
- `fast-random-2` adds `tsrs/args`, which holds `--fast --checkers 2
  --checkerAssignment random:2`. tsrs's `tsc` takes those arguments in place
  of `--singleThreaded`, in a child process of the test binary, since fast
  mode and the checker assignment are process-wide; tsgo's ignores the file.
  So the language comparison holds tsrs's fast output to tsgo's
  single-threaded output, as tsrs's determinism job holds a regression's
  fast runs to `expected.txt` where it keeps no `expected.fast.txt`.

Each variant runs through `tsc`, and Go and Rust agree on every variant of
the first three. `union-too-complex-cross-product` joined the slice
because tsgo's output there depends on the checker count. Its base reports
nothing, and its `checkers-4` variant reports TS2590 at x/zz.ts, in both
languages. A Rust harness that kept `--singleThreaded` for the variant failed
the normal run at that project and at
`base-type-cycle-reset-indexed-access`.

**Fast mode.** Five projects' `fast-random-2` variants differ from tsgo, the
same in ten runs of ten. In four (`base-type-cycle-entry`,
`base-type-cycle-reset-indexed-access`, `indexed-access-during-base-cycle`,
`union-too-complex-cross-product`), tsrs's output equals the regression's
`expected.fast.txt`: fast mode differs there by design. The fifth is
oxc-project/tsrs#1481's reproduction, written by hand as the archive
`shared-results-nested-iterables`, where tsrs drops the TS2345 tsgo reports.
None of the five can be marked as known, so normal runs fail on them. A gap
on the case is closed, since its test passes; a gap on the variant itself
(`perturbation/fast-random-2/rust *`) is closed too, since both languages
make the same variant; and a `differences` line can't name a
perturbation's variant (hypercase#305). hypercase#129 records the shape
for one language; the cross-language case is a comment on it. The
determinism job would catch oxc-project/tsrs#1481 as well, once the
reproduction is a regression, which oxc-project/tsrs#1503 adds.

**Differential mutation yield.** Perturbations checked against live tsgo are
the one capability the slice would add that tsrs's runners lack, so their
yield was measured first, on main with the `ci` build against tsgo built
from `ts-ref` at the pin. Earlier campaigns found nothing: `tools/mutate`
on the private monorepo (4,379 sites, 0 full-text differences;
`notes/fix-mutation.md`) and parser fuzzing (320,000 mutants, 0;
`docs/RUST.md`).

| Corpus | Inputs | Mutated sites | tsgo diagnostics | Differences |
|---|---|---|---|---|
| `testdata/regressions` (`tools/mutate`, 3 seeds) | 128 cases with `.ts` sources | 647 | 1,992 | 8, all checker count (below) |
| Bench catalog (`tools/mutate`, 5–6 seeds) | Compiler suite, date-fns, drizzle-orm, typeorm, mikro-orm, xstate | 3,951 | 42,872 | 0 |
| Compiler conformance, unmutated (`tsrs-test materialize`, both CLIs) | 8,075 cases | — | — | 0 |
| Same cases, one mutation per source file, 3 seeds | 20,178 mutants | 20,178+ | — | 0 |

The conformance driver compares exit code and full output with both sides
`--singleThreaded`. Adding `--strict` to tsrs's side made 42 of the first 300
cases differ, so a difference would show. The 8 regression differences come
from `tools/mutate` running tsgo `--singleThreaded` and tsrs at its default
4 checkers on inputs written to be checker-sensitive (`shared-results-*`,
`union-too-complex-cross-product`): at equal checker counts tsrs printed what
tsgo printed in every one. The bench runs gave tsrs `--singleThreaded`
too, except for the Compiler suite.

So the mutation finds that perturbations would turn into lasting tests don't
exist on current main. That rules out bug-finding as the net benefit of
converting tsrs. What's left is consolidating about six tolerance formats and
a dozen runners into one model, and what a reviewer sees, which the replays
below show.

**Hand-kept expectations.** tsrs keeps 182 `expected*.txt` files (1,096
lines) over 173 project cases, each captured by a person running pinned tsgo
(`CONTRIBUTING.md`): 140 regressions (149 files, 965 lines), 26 flow-memo, 3
split-check, 3 contentmapper and 1 instantiation-budget. Beside them are
`known-differences.txt` (5 entries, 10 accepted copies, 234 lines),
`fast-baselines` (14 files, 582 lines) and the tsctests `known-failures.txt`
(28 entries). For the slice's 11 regression projects, the 15 captured files (92 lines)
become 66 output files that the two updates write (228 more for the
perturbation variants), none by hand. The regex case's 3 accepted entries and
3 copies (21 lines) become 4 `differences` lines and no copies. Every capture
still matches pinned tsgo, so the gain is that an update re-derives them at
each pin, not their volume. Of the slice's descriptions, 7 projects reuse
their integration test's header, 4 were written for the import, the
reproduction's was written by hand, and the 31 compiler ones are generated.

**Replays.** Branches of the fork replay real changes, each a sequence of
commits that `hypercase view` and the GitHub diffs compare. The first two start
from the slice before `fast-random-2` joined it, so each shows only its own
change; `hypercase-replay-shipped-bug` and `hypercase-replay-pin-move` are the
same two with the dumps.

- `replay-shipped-bug` undoes oxc-project/tsrs#1395's fix in `flow.rs`. The
  Rust run fails at `assignment-at-file-start` and at its `checkers-4` and
  `mutated` variants. After the Rust update accepts the new output, both
  languages' runs fail the cross-language check at the same three cases.
- `replay-pin-move` replays oxc-project/tsrs#1426 (7.1.1-rc to 7.1.2) in three
  states:
  1. tsrs before the port, at the old pin. All 42 cases agree, and their
     outputs equal those at 7.1.2.
  2. The pin moves, with the three tests 7.1.2 added
     (`declarationEmitNonIdentifierExportName*`) imported, and tsrs's code
     unchanged. The cross-language check fails at 9 comparisons (`errors`,
     `js`, `types`, `symbols`), where tsrs emits `import("./dep").a b` and
     tsgo reports TS4023.
  3. With the port, the Rust update makes all 9 agree.

  The harness needs no change for the port. With the dumps, the `program`
  converter's call to `parse_test_ts_config` took one line for the parameter
  the port added. The re-import at the old pin showed that `import.mjs`
  dropped an archive's `differences` section, and it now keeps the sections
  people write.
- `replay-fast-fix` cherry-picks oxc-project/tsrs#1503 onto the slice and runs
  the Rust update. One case changes, the reproduction's `fast-random-2`
  variant, and its comparison with tsgo agrees again; the four by-design
  disagreements remain.

The replays show a gap in `hypercase report`: it counts the cases whose
Rust output changed, with "0 cases fail", and doesn't flag that they now
disagree with Go (hypercase#301). `hypercase view` gives the comparison the
standing `differs`, but lists the cases under "approve". The view pages for
the slice and each replay are published at https://sdboyer.github.io/tsrs/,
about 17 MB each. With the dumps, the slice's page was 65 MB: 52.8 MB of that
was every archive's files as highlighted HTML, 3.2 times the text in markup
and 1.57 times more in JSON's HTML escaping.

## Appendix: what the spike changed in the conversion skill

The conversion skill (`.claude/skills/convert-to-hypercase/SKILL.md` in
hypercase, branch `convert-skill`) was written as the plan stood when
planning ended, then revised as the spike tested its assumptions. Each
revision and its evidence:

- **A4 (flow graph): check where each stage really runs and what it
  reads.** The plan drew tsgo as parse → bind → Program. The call graph and
  gopls show parse inside Program's file loader, reading configuration and
  package scope, and bind on demand inside Program (section 3).
- **A5 (converters): a stage inside a later one is a dump test, not a
  converter.** Follows from the A4 finding; the AST and binder dumps become
  tests over Program. Whether they localize failures as well as a converter
  chain would stays open until the slice's injected faults.
- **A6 (tests): find what the code needs from the test framework, and how
  the harness hands back outputs.** Upstream's harness needs a real
  `*testing.T` (`t.Run`, `t.Skipf`, `t.Fatal`, `t.Context`), which no
  wrapper can supply, and exposes only the error baseline as a return value
  (section 3).
- **Two repositories: the internal-import trick is confirmed.** The module
  `github.com/microsoft/TypeScript/tsc/tsrshypercase` in `hypercase/go/`,
  with a `replace` to `ts-ref/tsc`, builds a package importing
  `tsc/internal/testrunner`; the same package under `example.com/` fails
  with "use of internal package not allowed".
- **Open questions: a converter for a stage that runs inside a later one.**
  Asked how the slice should treat the AST and binder dumps, given the A4
  finding, Sam answered "for the purposes of the spike, could we explore
  both?" The slice builds `parse` and `bind` converters off the units, with
  options rebuilt from the test's directives as today's oracles do, beside
  `ast` and `binder` tests over Program. The skill now lists comparing the
  two as an open question.
- **Surprises: the archive's bytes.** An archive can't hold a file with no
  final newline (hypercase#275): 6,633 of upstream's 13,215 inputs and
  7,661 of its 7,675 error baselines. Every slice archive holds carriage
  returns, which need `*.txtar -text`. The skill now has the person count
  these before designing an import.
- **A4: what the entry point hands back.** `tsc -p`'s command line hands
  its program to test hooks only on its incremental path, in both
  languages, so `load` assembles the program as the non-incremental path
  does, and the `tsc` test checks the command line itself (section 4).
- **A5: both ways to test a stage inside a later one, read as
  signatures.** Settles the "explore both" question for this slice: the
  rebuilt `parse` isolates the parser, the dump over Program shows later
  stages' flags too, and the two agree on everything else; injected faults
  localize as signatures, not along a chain (section 7). Also: check dumps
  for process-wide state, after the binder dump's private-name ids
  (hypercase#279).
- **A6: `T.Testing`, recovering outputs, single inputs.** hypercase#270's
  child process runs upstream's harness unmodified; outputs are recovered
  as the local file or the reference (137 of 137 equal the references);
  steering a runner with no single-input API by its filter misattributes a
  failure to the first configuration's case.
- **A10: provenance against intent.** Imported upstream tests get
  provenance only; 7 of the 10 regressions got intent from their
  integration tests' header comments.
- **A11, two repositories, thin slice: measured.** Dumps are two thirds of
  the output bytes; runs are one input at a time (hypercase#263), and the
  build profile mattered more than that: the Rust slice ran ten times
  faster under tsrs's optimized `ci` profile than under `dev`; the
  project runner's 256 MiB stacks matter (an unoptimized harness overflowed
  8 MiB on upstream's deepest input), found by rerunning tsrs-test with
  smaller stacks; the
  serde_json effect is confirmed (hypercase#276) and the separate workspace
  works, with its lockfile seeded from tsrs's and its dependencies under
  `[dev-dependencies]`; a Rust run can print `test result: ok` and fail
  (hypercase#278).
- **A8: accepted differences built.** The `differences` section replaced
  "no mechanism exists yet"; one line per test, so the slice's one known
  difference took 8 lines; scheduling-dependent tolerances go to the
  execution axes.
- **Two repositories: the Go module contains the corpus.** A module below
  the corpus let `go test` reuse a pass after an archive edit
  (hypercase#282).
- **Open questions.** The configured-base question is filed
  (hypercase#277); the converter-against-dump questions are answered for
  this slice and folded into A5.
- **Generic, judgment only (2026-12-30).** Review on hypercase#288: a skill
  every adopter loads should hold only the judgment no command gives, and
  name where hypercase answers each fact; Sam: nothing specific to tsrs
  belongs in it. The skill dropped the concept table, every path, archive
  limit, issue number and tsrs-derived passage (the Go internal-package
  module, serde_json, stacks, compiler examples), halving it to 1,589 words.
  The commands its old text stood in for are hypercase#294–#297. Triage now
  counts parity with a clearer way to read and review it as a reason to
  convert (Sam: the argument is the UX, not new correctness), which fits
  tsrs's measured mutation yield of zero.
- **High-effort review (2026-12-30).** 12 findings on hypercase#288, 11
  fixed: the skill named mechanisms main lacks (accepted differences,
  equality claims on perturbations, execution axes, two-repository shapes
  `Root` refuses), misused `callgraph`, and would have carried a private
  project's answers into public issues. Where the skill lives for adopters
  is Sam's decision.
