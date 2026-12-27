# STATE 15: single connection constructor, transfer unification, reliability & stress

Plan: `planning/EXECUTION_PLAN_15.md`. Goals: `G3, G5, G9, G4, G11, G12, G13, G14` from `planning/GOALS.md`. Status: APPROVED by user 2026-12-27. Not yet executed. Base: `v040` HEAD `4cfee41`.

## Baseline (pre-wave, run before Wave 1)

- [ ] P0. Verify `local_cas_server` at `$HOME/.cargo/bin/local_cas_server`.
- [ ] P1. `R CMD INSTALL .` exits 0 on `v040` HEAD.
- [ ] P2. `cd src/rust && cargo test`: record passed/failed counts.
- [ ] P3. `cd src/rust && cargo check --tests 2>&1 | grep -c '^warning'`: record count.
- [ ] P4. `RXET_LOCAL_CAS_SERVER=$HOME/.cargo/bin/local_cas_server Rscript -e 'devtools::test()'`: record PASS, FAIL, SKIP, ERROR.

## Wave board

| Task | Wave | Goal | Model | Status |
|---|---|---|---|---|
| 15.1.1 ADR 0009: single connection constructor | 1 | G3 | flash | pending |
| 15.1.2 R: remove `xet_open_connection()` & update R/tests | 1 | G3 | flash | pending |
| 15.1.3 Rust: extract unified transfer module | 1 | G4 | pro | pending |
| 15.1.4 Tests: lifecycle stress (FD/thread + upload close) | 1 | G14 | flash | pending |
| 15.2.1 R: split `R/whole_download.R` `via` switch | 2 | G5 | flash | pending |
| 15.2.2 Docs: sync `README.Rmd`, `README.md`, `NEWS.md`, `planning/ROADMAP.md` | 2 | G3, G9 | flash | pending |
| 15.2.3 Rust: OS-level disk write error context & HTTP status/retry hints | 2 | G11, G12 | pro | pending |
| 15.3.1 Docs/Meta: regenerate `NAMESPACE` & `man/*.Rd` | 3 | G3 | flash | pending |
| 15.3.2 Tests: fault-server mid-transfer unwritable destination | 3 | G13 | flash | pending |

## Wave-end gate (orchestrator, serial, after Wave 3)

- [ ] G1. `cd src/rust && cargo test` passes with 0 failures and `cargo check --tests` has 0 warnings.
- [ ] G2. `R CMD INSTALL .` exits 0.
- [ ] G3. Full suite with `RXET_LOCAL_CAS_SERVER` passes with 0 failures.
- [ ] G4. `grep -rn "xet_open_connection" R/ NAMESPACE README.md README.Rmd tests/` returns 0 matches.
- [ ] G5. `git diff --stat -- R/extendr-wrappers.R` is empty.
- [ ] G6. `R CMD build . && R CMD check --no-manual rxet_*.tar.gz` exits 0.

## Task reports

*(Empty — populated as tasks complete.)*
