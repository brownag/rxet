# EXECUTION PLAN 15: single connection constructor, transfer unification, reliability & stress

Source: `planning/GOALS.md` (updated 2026-12-27). Branch: `v040` (base HEAD `4cfee41`). Drafted 2026-12-27 by plan-wave. Status: APPROVED by user 2026-12-27. Not yet executed. Start with wave 1.

## Goal & Scope

**Goal:** complete the 8 controllable local goals in `planning/GOALS.md` (`G3, G5, G9, G4, G11, G12, G13, G14`) as local commits on `v040`, leaving the package ready for the v0.4.0 merge and three-OS CI validation (`G10`).

**In scope**
- **G3 (Single exported connection constructor):** record ADR 0009, remove `xet_open_connection()` outright, update R roxygen/tests, regenerate `NAMESPACE` and `man/*.Rd`, and update README/NEWS.
- **G5 (Split whole-download lifecycle):** remove the `via = c("stream", "file")` branch from `R/whole_download.R`; give Parquet its own stream helper and keep raster/vector on the temp-file helper with single-pass validation.
- **G9 (Sync Roadmap & support-tier docs):** update `planning/ROADMAP.md` and README support tiers to match the v0.4.0 export set.
- **G4 (Unified Rust transfer module):** extract `src/rust/src/transfer.rs` owning `new_download_stream_group()` construction, optional byte-range pumping into R `raw()` vectors, and `size_mismatch_message()`.
- **G11 (OS-level disk write error context):** surface OS-level error context (e.g., `ENOSPC`, `EACCES`) on disk write failures without leaking the destination path.
- **G12 (HTTP status & retry hints):** surface HTTP status codes and retry hints where `hf-xet`'s error type exposes them, without leaking bearer tokens.
- **G13 (Mid-transfer unwritable destination fault test):** extend the offline fault-server suite to test a destination directory becoming unwritable mid-transfer with no leftover `.part` or destination file.
- **G14 (Lifecycle stress tests):** add stress tests for repeated `xet_client_new()` / `xet_client_close()` cycles (FD/thread baseline) and close-during-transfer for both upload and download.

**Out of scope**
- **G10 (Release v0.4.0 & GitHub Actions CI):** no pushing, no merging to `main`, no GitHub PR actions.
- **G6 (Classed client object in R):** remains deferred pending a real handle-misuse bug report.
- Any change to `R/extendr-wrappers.R` (no `#[extendr]` signatures change).

**Verbatim constraints**
- "YES, YES (plus as many other goals as possible); the goals should be updated and use \"G#\" goal ideantifier"
- Remove `xet_open_connection()` outright (D1).
- Local commits only on `v040`; no push (D2).
- Track `planning/*_15.md` in git as a separate `docs(planning):` commit (D3).

## Decision log

- **D1 (2026-12-27), `xet_open_connection()` fate:** remove `xet_open_connection()` outright and record in ADR 0009 (amending ADR 0001/0004). *Why:* nothing in `R/` calls it; `rawConnection(xet_stream_raw(...), "r")` is a one-liner; removes dead code and redundant tests.
- **D2 (2026-12-27), scope:** include all 8 controllable local goals (`G3, G5, G9, G4, G11, G12, G13, G14`) in one multi-wave plan on `v040` (local commits only, no push). Leave `G10` manual post-wave and `G6` deferred.
- **D3 (2026-12-27), execution & tracking:** max 4 concurrent workers in isolated git worktrees from `v040` HEAD; `flash` for R/docs/test tasks and `pro` for Rust/reliability tasks; track `planning/*_15.md` in git as a separate `docs(planning):` commit.

## Wave table

Max 4 concurrent workers. Each worker runs in its own git worktree created from `v040` HEAD. Tasks within a wave touch pairwise-disjoint files. Waves run in order.

| Wave | Task | Goal | Depends on | Files (must edit) | Model |
|---|---|---|---|---|---|
| 1 | 15.1.1 ADR 0009: single connection constructor | G3 | none | `docs/decisions/0009-single-connection-constructor.md` (new), `docs/decisions/README.md` | flash |
| 1 | 15.1.2 R: remove `xet_open_connection()` & update R/tests | G3 | none | `R/connection.R` (delete), `R/arrow.R`, `R/stream.R`, `R/stream_connection.R`, `tests/testthat/test-connection.R` (delete), `tests/testthat/test-arrow-spatial.R`, `tests/testthat/test-input-validation.R`, `tests/testthat/test-token-canary.R`, `tests/testthat/test-local-download.R`, `tests/testthat/test-live-hf.R` | flash |
| 1 | 15.1.3 Rust: extract unified transfer module | G4 | none | `src/rust/src/transfer.rs` (new), `src/rust/src/lib.rs`, `src/rust/src/tests.rs` | pro |
| 1 | 15.1.4 Tests: lifecycle stress (FD/thread + upload close) | G14 | none | `tests/testthat/test-lifecycle-stress.R` (new) | flash |
| 2 | 15.2.1 R: split `R/whole_download.R` `via` switch | G5 | 15.1.2 | `R/whole_download.R`, `R/arrow.R`, `R/spatial.R`, `tests/testthat/test-whole-download.R` | flash |
| 2 | 15.2.2 Docs: sync `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md` | G3, G9 | 15.1.1, 15.1.2 | `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md` | flash |
| 2 | 15.2.3 Rust: OS-level disk write error context & HTTP status/retry hints | G11, G12 | 15.1.3 | `src/rust/src/transfer.rs`, `src/rust/src/lib.rs`, `src/rust/src/tests.rs`, `tests/testthat/test-local-failures.R`, `tests/testthat/test-fault-token.R` | pro |
| 3 | 15.3.1 Docs/Meta: regenerate `NAMESPACE` & `man/*.Rd` | G3 | 15.1.2, 15.2.1 | `NAMESPACE`, `man/xet_open_connection.Rd` (delete), `man/read_xet_parquet.Rd`, `man/xet_stream_raw.Rd`, `man/xet_open_stream_connection.Rd` | flash |
| 3 | 15.3.2 Tests: fault-server mid-transfer unwritable destination | G13 | 15.2.3 | `tests/testthat/test-fault-midstream.R` | flash |

**Disjointness check (grep-verified):** No file appears in more than one task within any wave. `R/arrow.R` is edited in 15.1.2 (Wave 1) and 15.2.1 (Wave 2). `src/rust/src/{transfer.rs,lib.rs,tests.rs}` are edited in 15.1.3 (Wave 1) and 15.2.3 (Wave 2). `NAMESPACE` and `man/*.Rd` are regenerated only in 15.3.1 (Wave 3).

## Hazards (from recon)

- **H1 (Shared R library):** Workers must install into a worktree-local library (`R CMD INSTALL -l .development/lib .`), never the site library.
- **H2 (Local CAS server port/state):** Run full `devtools::test()` with `RXET_LOCAL_CAS_SERVER` serially at the wave-end gate, not concurrently across workers.
- **H3 (`R/extendr-wrappers.R`):** No `#[extendr]` function signature changes in this plan; `git diff --stat -- R/extendr-wrappers.R` must remain empty.
- **H4 (Uncommitted `DESCRIPTION`):** `DESCRIPTION` currently has an uncommitted `RoxygenNote: 7.3.3` line; stage or keep it clean before creating worktrees.

## Task Specs

### 15.1.1 — ADR 0009: single connection constructor
- **Repo:** rxet | **Goal:** G3 | **Depends on:** none | **Model:** flash
- **Files in scope:** `docs/decisions/0009-single-connection-constructor.md` (new), `docs/decisions/README.md`
- **Reference:** `docs/decisions/0008-require-r-4-3-for-the-package.md`
- **Spec:** Draft ADR 0009 recording the removal of `xet_open_connection()` so `xet_open_stream_connection()` is the sole exported connection constructor, amending ADR 0001/0004. Add the new row to `docs/decisions/README.md`.
- **Constraints:** Do not edit any R, Rust, or other ADR files.
- **Acceptance:** `docs/decisions/0009-single-connection-constructor.md` exists and is linked in `docs/decisions/README.md`.

### 15.1.2 — R: remove `xet_open_connection()` & update R/tests
- **Repo:** rxet | **Goal:** G3 | **Depends on:** none | **Model:** flash
- **Files in scope:** `R/connection.R` (delete), `R/arrow.R`, `R/stream.R`, `R/stream_connection.R`, `tests/testthat/test-connection.R` (delete), `tests/testthat/test-arrow-spatial.R`, `tests/testthat/test-input-validation.R`, `tests/testthat/test-token-canary.R`, `tests/testthat/test-local-download.R`, `tests/testthat/test-live-hf.R`
- **Grep anchors:** `grep -rn "xet_open_connection" R/ tests/`
- **Spec:** Delete `R/connection.R` and `tests/testthat/test-connection.R`. Update `@seealso` and prose in `R/arrow.R`, `R/stream.R`, and `R/stream_connection.R` so they no longer reference `xet_open_connection()`. Remove `xet_open_connection()` test blocks from the 5 remaining test files.
- **Constraints:** Do not edit `NAMESPACE`, `man/*.Rd`, `README*`, or `R/whole_download.R`.
- **Acceptance:** `grep -rn "xet_open_connection" R/ tests/` returns 0 matches; `R CMD INSTALL -l .development/lib .` and `env -u RXET_LOCAL_CAS_SERVER Rscript -e 'devtools::test(filter = "input-validation|token-canary")'` pass.

### 15.1.3 — Rust: extract unified transfer module
- **Repo:** rxet | **Goal:** G4 | **Depends on:** none | **Model:** pro
- **Files in scope:** `src/rust/src/transfer.rs` (new), `src/rust/src/lib.rs`, `src/rust/src/tests.rs`
- **Grep anchors:** `new_download_stream_group` (`src/rust/src/lib.rs:97,358,424`), `size_mismatch_message` (`src/rust/src/lib.rs:455`)
- **Spec:** Create `src/rust/src/transfer.rs` owning download stream group construction, optional byte-range pumping into R `raw()` vectors, and `size_mismatch_message()`. Refactor `XetReader`, `rxet_stream_raw`, `rxet_stream_range`, and `rxet_download_file` in `src/rust/src/lib.rs` to delegate to `transfer.rs`. Preserve all existing behavior and `#[extendr]` signatures. Add unit tests in `src/rust/src/tests.rs`.
- **Constraints:** Do not change `R/extendr-wrappers.R` or public R signatures.
- **Acceptance:** `cd src/rust && cargo test` passes with 0 failures and `cargo check --tests` has 0 warnings.

### 15.1.4 — Tests: lifecycle stress (FD/thread + upload close)
- **Repo:** rxet | **Goal:** G14 | **Depends on:** none | **Model:** flash
- **Files in scope:** `tests/testthat/test-lifecycle-stress.R` (new)
- **Reference:** `tests/testthat/test-phase4-lifecycle.R`
- **Spec:** Add `tests/testthat/test-lifecycle-stress.R` exercising repeated `xet_client_new()` / `xet_client_close()` cycles and asserting FD/thread counts return to baseline (where `/proc/self/fd` or platform equivalent is available, skipping cleanly otherwise), plus testing close-during-transfer for both upload and download against `local_cas_server` (skipping when `RXET_LOCAL_CAS_SERVER` is unset).
- **Constraints:** Never use `rxet:::`; keep runtime under 15 seconds.
- **Acceptance:** `RXET_LOCAL_CAS_SERVER=$HOME/.cargo/bin/local_cas_server Rscript -e 'devtools::test(filter = "lifecycle-stress")'` passes.

### 15.2.1 — R: split `R/whole_download.R` `via` switch
- **Repo:** rxet | **Goal:** G5 | **Depends on:** 15.1.2 | **Model:** flash
- **Files in scope:** `R/whole_download.R`, `R/arrow.R`, `R/spatial.R`, `tests/testthat/test-whole-download.R`
- **Grep anchors:** `via = c("stream", "file")` (`R/whole_download.R:7`)
- **Spec:** Split `.rxet_whole_download()` so `via` is removed: provide a dedicated internal stream helper (e.g. `.rxet_stream_read()`) for `read_xet_parquet()` and keep `.rxet_whole_download()` (temp-file path only) for `read_xet_raster()` and `read_xet_vector()`. Ensure handle/hash/size validation runs once per entry point without duplicate checks. Update `tests/testthat/test-whole-download.R`.
- **Constraints:** Preserve all public signatures and error behavior of `read_xet_parquet()`, `read_xet_raster()`, and `read_xet_vector()`.
- **Acceptance:** `env -u RXET_LOCAL_CAS_SERVER Rscript -e 'devtools::test(filter = "whole-download")'` passes.

### 15.2.2 — Docs: sync `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md`
- **Repo:** rxet | **Goal:** G3, G9 | **Depends on:** 15.1.1, 15.1.2 | **Model:** flash
- **Files in scope:** `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md`
- **Grep anchors:** `xet_open_connection` in `README.Rmd`, `README.md`; `v0.3.0` in `planning/ROADMAP.md`
- **Spec:** Remove `xet_open_connection()` from `README.Rmd` and `README.md` (API table, memory notes, support-tier table), record its removal in `NEWS.md` under `rxet 0.4.0`, and update `planning/ROADMAP.md` to reflect the v0.4.0 release and current export count.
- **Constraints:** Keep `README.md` in sync with `README.Rmd`.
- **Acceptance:** `grep -rn "xet_open_connection" README.Rmd README.md` returns 0 matches; `planning/ROADMAP.md` matches the 10-export v0.4.0 API.

### 15.2.3 — Rust: OS-level disk write error context & HTTP status/retry hints
- **Repo:** rxet | **Goal:** G11, G12 | **Depends on:** 15.1.3 | **Model:** pro
- **Files in scope:** `src/rust/src/transfer.rs`, `src/rust/src/lib.rs`, `src/rust/src/tests.rs`, `tests/testthat/test-local-failures.R`, `tests/testthat/test-fault-token.R`
- **Spec:** In `src/rust/src/transfer.rs` (and `lib.rs` where needed), enrich disk write failure errors with OS-level context (`io::ErrorKind` / errno such as `ENOSPC`, `EACCES`, `EROFS`) while stripping/omitting the destination path, and surface HTTP status codes and retry hints wherever `hf-xet`'s error type exposes them without leaking bearer tokens. Add Rust unit tests and R assertions in `test-local-failures.R` and `test-fault-token.R`.
- **Constraints:** Never leak the destination path in disk-write errors or the bearer token in HTTP errors; do not change `R/extendr-wrappers.R`.
- **Acceptance:** `cd src/rust && cargo test` passes; `env -u RXET_LOCAL_CAS_SERVER Rscript -e 'devtools::test(filter = "fault-token")'` and `RXET_LOCAL_CAS_SERVER=$HOME/.cargo/bin/local_cas_server Rscript -e 'devtools::test(filter = "local-failures")'` pass.

### 15.3.1 — Docs/Meta: regenerate `NAMESPACE` & `man/*.Rd`
- **Repo:** rxet | **Goal:** G3 | **Depends on:** 15.1.2, 15.2.1 | **Model:** flash
- **Files in scope:** `NAMESPACE`, `man/xet_open_connection.Rd` (delete), `man/read_xet_parquet.Rd`, `man/xet_stream_raw.Rd`, `man/xet_open_stream_connection.Rd`
- **Spec:** Run `roxygen2::roxygenise()` (or equivalent) so `NAMESPACE` drops `export(xet_open_connection)`, `man/xet_open_connection.Rd` is removed, and updated `@seealso` references are reflected in `man/*.Rd`.
- **Constraints:** Verify `git diff --stat -- R/extendr-wrappers.R` is empty.
- **Acceptance:** `grep "xet_open_connection" NAMESPACE` returns 0 matches; `R CMD INSTALL -l .development/lib .` exits 0.

### 15.3.2 — Tests: fault-server mid-transfer unwritable destination
- **Repo:** rxet | **Goal:** G13 | **Depends on:** 15.2.3 | **Model:** flash
- **Files in scope:** `tests/testthat/test-fault-midstream.R`
- **Reference:** existing tests in `tests/testthat/test-fault-midstream.R` and `tests/testthat/helper-fault-cas.R`
- **Spec:** Add an offline fault-server test where the destination directory becomes unwritable mid-transfer (skip on Windows/root if `chmod` cannot enforce read-only), asserting an error with OS-level context (without leaking the destination path), no destination file, and no leftover `.part` file.
- **Constraints:** Clean up permissions and temp directories in `on.exit()` so teardown never fails.
- **Acceptance:** `env -u RXET_LOCAL_CAS_SERVER Rscript -e 'devtools::test(filter = "fault-midstream")'` passes.

## Wave-end gate (orchestrator, serial, after Wave 3)

- `cd src/rust && cargo test` passes with 0 failures and `cargo check --tests` has 0 warnings.
- `R CMD INSTALL .` exits 0.
- `RXET_LOCAL_CAS_SERVER=$HOME/.cargo/bin/local_cas_server Rscript -e 'devtools::test()'` passes with 0 failures.
- `grep -rn "xet_open_connection" R/ NAMESPACE README.md README.Rmd tests/` returns 0 matches.
- `git diff --stat -- R/extendr-wrappers.R` is empty.
- `R CMD build . && R CMD check --no-manual rxet_*.tar.gz` exits 0.
