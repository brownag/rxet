# 0009. Remove xet_open_connection() so xet_open_stream_connection() is the sole connection constructor

- **Status:** Accepted
- **Date:** 2026-12-27
- **Supersedes:** none
- **Superseded by:** none
- **Amends:** 0001 (the exported connection constructor in the experimental list), 0004 (v0.2.0 export set)

## Context

`xet_open_connection()` downloads an entire file into a `raw()` vector via
`xet_stream_raw()` and wraps it in `rawConnection(..., open = "r")`. Because
`rawConnection()` copies that vector at construction, peak RAM is roughly twice
the file size and no bytes are fetched lazily.

ADR 0006 introduced `xet_open_stream_connection()`, a seekable, read-only
custom R connection backed by `R_new_custom_connection()` (R >= 4.3.0) that
fetches byte ranges on demand. ADR 0008 later set `Depends: R (>= 4.3)` for the
whole package and removed the pre-4.3 fallback, so every supported installation
can use `xet_open_stream_connection()`.

Keeping both constructors left `NAMESPACE` with 11 exports and two connection
entry points, even though nothing in `R/` calls `xet_open_connection()`.

## Decision

1. Remove `xet_open_connection()` outright: delete `R/connection.R`,
   `tests/testthat/test-connection.R`, and `man/xet_open_connection.Rd`, and
   drop `export(xet_open_connection)` from `NAMESPACE`.
2. `xet_open_stream_connection()` is the sole exported connection constructor,
   bringing the public export count from 11 (after ADR 0006) back to 10 for
   v0.4.0.
3. Callers that explicitly want an in-memory connection over a whole file can
   build one directly with
   `rawConnection(xet_stream_raw(handle, file_hash, file_size), open = "r")`.
4. Remove remaining `xet_open_connection()` references from `R/`, `tests/`,
   `README.Rmd`, `README.md`, `NEWS.md`, and `planning/ROADMAP.md`.

## Consequences

- Callers of `xet_open_connection()` break in v0.4.0 and must switch to
  `xet_open_stream_connection()` for lazy ranged reads or
  `rawConnection(xet_stream_raw(...), "r")` for whole-file in-memory buffering.
- The package retains one connection implementation and one connection test
  path, eliminating dead code, duplicate documentation, and redundant tests.
- Amends ADR 0001: `xet_open_connection` is removed from the experimental
  export list.
- Amends ADR 0004: the v0.2.0 10-export surface is updated for v0.4.0 so
  `xet_open_stream_connection()` replaces `xet_open_connection()` as the
  connection constructor in the 10-export set.
