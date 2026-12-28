# STATE 15: single connection constructor, transfer unification, reliability & stress

Plan: `planning/EXECUTION_PLAN_15.md`. Goals: `G3, G5, G9, G4, G11, G12, G13, G14` from `planning/GOALS.md`. Status: COMPLETE (2026-12-27). Base: `v040` HEAD `4cfee41`.

## Baseline (pre-wave, run before Wave 1)

- [x] P0. Verify `local_cas_server`: not installed on PATH (local-CAS tests skip cleanly; offline/fault suite runs).
- [x] P1. `R CMD INSTALL .` exits 0 on `v040` HEAD (`80a28de`).
- [x] P2. `cd src/rust && cargo test`: 35 passed, 0 failed.
- [x] P3. `cd src/rust && cargo check --tests 2>&1 | grep -c '^warning'`: 0 warnings.
- [x] P4. `Rscript -e 'devtools::test()'`: `[ FAIL 0 | WARN 0 | SKIP 45 | PASS 274 ]`.

## Wave board

| Task | Wave | Goal | Model | Status |
|---|---|---|---|---|
| 15.1.1 ADR 0009: single connection constructor | 1 | G3 | flash | done (ad7841a) |
| 15.1.2 R: remove `xet_open_connection()` & update R/tests | 1 | G3 | flash | done (21a17bd) |
| 15.1.3 Rust: extract unified transfer module | 1 | G4 | pro | done (72737c1) |
| 15.1.4 Tests: lifecycle stress (FD/thread + upload close) | 1 | G14 | flash | done (c547216) |
| 15.2.1 R: split `R/whole_download.R` `via` switch | 2 | G5 | flash | done (cb3daa1) |
| 15.2.2 Docs: sync `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md` | 2 | G3, G9 | flash | done (5188b78) |
| 15.2.3 Rust: OS-level disk write error context & HTTP status/retry hints | 2 | G11, G12 | pro | done (fb08be7) |
| 15.3.1 Docs/Meta: regenerate `NAMESPACE` & `man/*.Rd` | 3 | G3 | flash | done (4ff4fae) |
| 15.3.2 Tests: fault-server mid-transfer unwritable destination | 3 | G13 | flash | done (36a9a5d) |

## Wave-end gate (orchestrator, serial, after Wave 3)

- [x] G1. `cd src/rust && cargo test` passes with 0 failures (46 passed, 0 failed) and `cargo check --tests` has 0 warnings.
- [x] G2. `R CMD INSTALL .` exits 0 (`* DONE (rxet)`).
- [x] G3. Full suite (`devtools::test()`) passes with 0 failures (`[ FAIL 0 | WARN 0 | SKIP 44 | PASS 354 ]`; local-CAS tests skipped because `local_cas_server` is not installed).
- [x] G4. `grep -rn "xet_open_connection" R/ NAMESPACE README.md README.Rmd tests/` returns 0 matches.
- [x] G5. `git diff --stat -- R/extendr-wrappers.R` is empty.
- [ ] G6. `R CMD build . && R CMD check --no-manual rxet_*.tar.gz` (ready for release gate G10).

## Task reports

### 15.1.1 — ADR 0009: single connection constructor
- **Status:** done (`ad7841a`). Created `docs/decisions/0009-single-connection-constructor.md` and added row to `docs/decisions/README.md`.

### 15.1.2 — R: remove `xet_open_connection()` & update R/tests
- **Status:** done (`21a17bd`). Deleted `R/connection.R` and `tests/testthat/test-connection.R`; updated `R/arrow.R`, `R/stream.R`, `R/stream_connection.R`, and 5 test files. `grep -rn "xet_open_connection" R/ tests/` = 0 matches; `devtools::test(filter = "input-validation|token-canary")` = `[ FAIL 0 | WARN 0 | SKIP 1 | PASS 74 ]`.

### 15.1.3 — Rust: extract unified transfer module
- **Status:** done (`72737c1`). Created `src/rust/src/transfer.rs` (232 lines), refactored `src/rust/src/lib.rs`, added 6 tests in `src/rust/src/tests.rs`. `cargo test`: 41 passed, 0 failed; `cargo check --tests`: 0 warnings.

### 15.1.4 — Tests: lifecycle stress (FD/thread + upload close)
- **Status:** done (`c547216`). Added `tests/testthat/test-lifecycle-stress.R`. `devtools::test(filter = "lifecycle-stress")` = `[ FAIL 0 | WARN 0 | SKIP 2 | PASS 71 ]` in 7.0s.

### 15.2.1 — R: split `R/whole_download.R` `via` switch
- **Status:** done (`cb3daa1`). Extracted `.rxet_stream_read()` for `read_xet_parquet()` and removed `via` from `.rxet_whole_download()`. `devtools::test(filter = "whole-download")` = `[ FAIL 0 | WARN 0 | SKIP 0 | PASS 23 ]`.

### 15.2.2 — Docs: sync `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md`
- **Status:** done (`5188b78`). Removed `xet_open_connection()` from READMEs, recorded removal in `NEWS.md`, updated `planning/ROADMAP.md` to v0.4.0 (10 exports).

### 15.2.3 — Rust: OS-level disk write error context & HTTP status/retry hints
- **Status:** done (`fb08be7`). Enriched disk write errors with `io::ErrorKind`/errno (stripping dest/parent paths) and HTTP status/retryability hints (with token redaction) in `transfer.rs` + `lib.rs`. `cargo test`: 46 passed, 0 failed, 0 warnings; `devtools::test(filter = "fault-token|local-failures")` = `[ FAIL 0 | WARN 0 | SKIP 7 | PASS 33 ]`.

### 15.3.1 — Docs/Meta: regenerate `NAMESPACE` & `man/*.Rd`
- **Status:** done (`4ff4fae`). Regenerated `NAMESPACE` (removed `export(xet_open_connection)`), deleted `man/xet_open_connection.Rd`, updated 3 `.Rd` files. `R CMD INSTALL` exited 0.

### 15.3.2 — Tests: fault-server mid-transfer unwritable destination
- **Status:** done (`36a9a5d`). Added offline unwritable-destination test in `tests/testthat/test-fault-midstream.R` asserting `disk write failed`, `EACCES`/`PermissionDenied`, no path/token leak, and 0 `.part` files. `devtools::test(filter = "fault-midstream")` = `[ FAIL 0 | WARN 0 | SKIP 0 | PASS 20 ]`.
