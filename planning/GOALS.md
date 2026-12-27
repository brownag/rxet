# Project Goals (`planning/GOALS.md`)

Last Updated: 2026-12-27
Source State: `planning/STATE_14.md` (PR #3 review resolved, commits `adb09e5`..`061865a`, plus `ae3f05b`..`4cfee41`); `planning/ROADMAP.md`; full workspace audit 2026-12-27.

Dependency graph:
- `G3 -> [G5, G9, G10]` (G3 unblocks splitting `R/whole_download.R`, finalizing Roadmap/README support-tier docs, and releasing v0.4.0 with one connection constructor).
- `G4 -> [G11, G12]` (centralizing Rust transfer construction and error mapping makes OS-level disk error context and HTTP status/retry hints single-point changes).
- `G11 -> [G13]` (OS-level disk error context defines what the unwritable-destination fault test asserts).
- `G14` is independent. `G6` is deferred. `G1`, `G2`, `G7`, and `G8` are pruned as shipped.

## Circled Goal (Active)

- **[G3]** One exported connection constructor: `xet_open_stream_connection()` is the only public connection constructor; `xet_open_connection()` is removed or becomes internal, ADR 0009 records the export-set change, and all references in `R/`, `README.Rmd`, `README.md`, and `tests/` point to the streaming constructor.
  - Why now: ADR 0008 (R >= 4.3 floor) is already shipped on `v040`. Removing `xet_open_connection()` before v0.4.0 merges unblocks G5, lets G9 record the final export count once, and avoids shipping a duplicate constructor in G10.
  - Exit criteria:
    - `docs/decisions/0009-*.md` records the export-set change amending ADR 0001/0004.
    - `NAMESPACE` exports only `xet_open_stream_connection()` (no `export(xet_open_connection)`).
    - `grep -rn "xet_open_connection" R/ NAMESPACE README.md README.Rmd tests/` shows no stale public references.
    - `R CMD INSTALL .`, `cd src/rust && cargo test`, and `RXET_LOCAL_CAS_SERVER=... Rscript -e 'devtools::test()'` pass with 0 failures.
  - First action: draft `docs/decisions/0009-single-connection-constructor.md` deciding whether `xet_open_connection()` is removed outright or kept internal, then update `R/connection.R` and its callers.

## Sequenced Goals (Dependency DAG)

- **[G5]** Split the whole-download module's `via` switch: `R/whole_download.R` no longer branches on `via = c("stream", "file")`; Parquet uses a dedicated stream-connection helper while raster and vector share the temp-file helper, and input validation runs once per entry point.
  - Depends on: G3

- **[G9]** Sync Roadmap and support-tier documentation: `planning/ROADMAP.md` reflects the current release and exported function count, and README support tiers match `NAMESPACE` exports.
  - Depends on: G3

- **[G10]** Release v0.4.0 and validate three-OS CI matrix: the `v040` branch (including `DESCRIPTION`) is merged to `main`, the three-OS `R-CMD-check` workflow passes green with `local_cas_server` on Ubuntu, macOS, and Windows, and `R CMD check --no-manual` reports 0 errors/warnings/notes.
  - Depends on: G3, G9

- **[G4]** Unified Rust transfer module: a dedicated Rust transfer module owns `new_download_stream_group()` construction, optional byte-range pumping into R `raw()` vectors, and `size_mismatch_message()` mapping; `XetReader`, `rxet_stream_raw`, `rxet_stream_range`, and `rxet_download_file` in `src/rust/src/lib.rs` all delegate to it with `cargo test` and `devtools::test()` passing.
  - Notes: The `end <= start` range-rule alignment is already shipped (`src/rust/src/lib.rs:404`). Remaining duplication: `new_download_stream_group()` at lines 97, 358, 424 and `size_mismatch_message()` at line 455.

- **[G11]** OS-level error context on disk write failures: disk write failures during `xet_download_file()` include OS-level context (e.g. `ENOSPC`, `EACCES`) without leaking the destination path, verified by unit tests.
  - Depends on: G4

- **[G12]** HTTP status and retry hints in transfer errors: transfer errors surface HTTP status codes and retry hints wherever `hf-xet`'s error type exposes them, without leaking bearer tokens, verified by fault-server tests.
  - Depends on: G4

- **[G13]** Fault-server test for mid-transfer unwritable destination: the offline fault-server suite tests a destination directory becoming unwritable mid-transfer and verifies an error is raised with no leftover `.part` or destination file.
  - Depends on: G11

## Independent Backlog

- **[G14]** Lifecycle stress tests: tests exercise repeated `xet_client_new()` / `xet_client_close()` cycles asserting file descriptor and thread counts return to baseline, and cover closing a client during an active upload as well as download.

## Deferred

- **[G6]** Classed client object: `xet_client_new()` returns a validated classed R object instead of a bare character UUID so closed or invented handles are caught in R before reaching Rust.
  - Trigger: a handle misuse (closed or invented handle reaching Rust) is reported as a bug.
  - Notes: Contradicts the opaque-UUID handle design in `AGENTS.md` and ADR 0001/0004; reopening requires a new ADR.

## Blocked / Pruned

- **[G2]** The stream connection module owns the open, size and close lifetime of a lazy range reader, and the C connection is tested offline through its closure seam.
  - Status: Pruned (shipped, 2026-11-08)
  - Reason: `ffebca3`, `f98b732`, `37279bf`, `8a10f3b` (ADR 0007).

- **[G1]** Put the reader window policy behind a fetch seam (`RangeSource`, in-memory adapter, fetch-log tests).
  - Status: Pruned (already shipped)
  - Reason: `src/rust/src/reader.rs` and the `RangeSource` seam exist.

- **[G7]** Whole-download reader module (arrow, raster, vector share one lifecycle).
  - Status: Pruned (already shipped)
  - Reason: `e61cccb` added the internal whole-download module. Its remaining split is G5.

- **[G8]** One validation module for handle, hash, size and range rules.
  - Status: Pruned (already shipped)
  - Reason: `6b91cdd` added `R/validate.R`; `a25577e` removed the duplicated 2 GiB cap.
