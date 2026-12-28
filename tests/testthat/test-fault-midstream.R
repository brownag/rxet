# Mid-stream term drop (6.2.1). The fault server sends a valid V1 reconstruction,
# then the first half of the term body, then closes. No real endpoint is used.

# Run call_fn(client) against a fresh fault server with a private HF_HOME.
# Returns the error or value, plus elapsed seconds. Cleanup is on.exit.
run_fault_case <- function(call_fn) {
  old_hf_home <- Sys.getenv("HF_HOME", unset = NA)
  Sys.setenv(HF_HOME = tempfile("hf_home_"))
  on.exit({
    if (is.na(old_hf_home)) Sys.unsetenv("HF_HOME") else Sys.setenv(HF_HOME = old_hf_home)
  }, add = TRUE)

  h <- start_fault_cas()
  on.exit(stop_fault_cas(h), add = TRUE)
  client <- make_fault_client(h$endpoint)
  on.exit(xet_client_close(client), add = TRUE)

  start <- Sys.time()
  res <- tryCatch(call_fn(client), error = function(e) e)
  elapsed <- as.numeric(difftime(Sys.time(), start, units = "secs"))
  list(res = res, elapsed = elapsed, reqs = fault_requests(h))
}

test_that("mid-stream term drop: xet_download_file errors, no dest, no .part", {
  skip_if_not(is_compiled(), "Rust extension not available")
  skip_if_not_installed("processx")

  dir <- tempfile("rxet-fault-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)
  dest <- file.path(dir, "out.bin")

  out <- run_fault_case(function(client) {
    xet_download_file(client, FAULT_HASH, FAULT_TERM_LEN, dest)
    NULL
  })

  expect_s3_class(out$res, "error")
  expect_false(grepl(FAULT_TOKEN, conditionMessage(out$res), fixed = TRUE))
  expect_lt(out$elapsed, 60)
  expect_true(any(grepl("^GET /xorb/", out$reqs)))
  expect_false(file.exists(dest))
  expect_length(list.files(dir, all.files = TRUE, pattern = "\\.part$"), 0)
})

test_that("mid-stream term drop: xet_stream_raw errors and returns no value", {
  skip_if_not(is_compiled(), "Rust extension not available")
  skip_if_not_installed("processx")

  out <- run_fault_case(function(client) xet_stream_raw(client, FAULT_HASH, FAULT_TERM_LEN))

  expect_s3_class(out$res, "error")
  expect_false(is.raw(out$res))
  expect_false(grepl(FAULT_TOKEN, conditionMessage(out$res), fixed = TRUE))
  expect_lt(out$elapsed, 60)
  expect_true(any(grepl("^GET /xorb/", out$reqs)))
})

test_that("failed publication preserves the destination and removes the staged download", {
  dir <- tempfile("rxet-publish-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)
  dest <- file.path(dir, "out.bin")
  existing <- file.path(dest, "existing")

  testthat::local_mocked_bindings(
    rxet_download_file = function(handle, hash, file_size, tmp) {
      writeBin(as.raw(1), tmp)
      dir.create(dest)
      writeLines("keep", existing)
    },
    .package = "rxet"
  )

  expect_no_warning(expect_error(
    xet_download_file("test-handle", strrep("a", 64), 1, dest),
    "^could not move download into place$"
  ))
  expect_identical(readLines(existing), "keep")
  expect_length(list.files(dir, all.files = TRUE, pattern = "\\.part$"), 0)
})

test_that("a file-size limit fails after a partial staging write and cleans up", {
  skip_on_os("windows")
  skip_without_local_cas()
  bash <- Sys.which("bash")
  skip_if(!nzchar(bash), "bash is required to set the child file-size limit")

  dir <- tempfile("rxet-write-limit-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)
  old_hf_home <- Sys.getenv("HF_HOME", unset = NA)
  Sys.setenv(HF_HOME = file.path(dir, "hf-home"))
  on.exit({
    if (is.na(old_hf_home)) Sys.unsetenv("HF_HOME") else Sys.setenv(HF_HOME = old_hf_home)
  }, add = TRUE)

  h <- start_local_cas()
  on.exit(stop_local_cas(h), add = TRUE)
  client <- xet_client_new(h$endpoint, FAULT_TOKEN)
  on.exit(xet_client_close(client), add = TRUE)
  # Use fresh chunks even if another test already initialized hf-xet caches.
  seed <- sample.int(.Machine$integer.max, 1)
  info <- upload_fixture(client, make_fixture_bytes(256L * 1024L, seed))
  script <- file.path(dir, "download.R")
  dest <- file.path(dir, "out.bin")
  progress <- file.path(dir, "progress")
  writeLines(c(
    "args <- commandArgs(TRUE)",
    "library(rxet, lib.loc = args[1])",
    "client <- xet_client_new(args[2], args[3])",
    "download <- xet_download_file",
    "native <- get('rxet_download_file', envir = environment(download))",
    "env <- new.env(parent = environment(download))",
    "env$rxet_download_file <- function(handle, hash, size, tmp) {",
    "  on.exit(writeLines(as.character(file.info(tmp)$size), args[7]))",
    "  native(handle, hash, size, tmp)",
    "}",
    "environment(download) <- env",
    "err <- tryCatch(download(client, args[4], as.numeric(args[5]), args[6]),",
    "                error = conditionMessage)",
    "xet_client_close(client)",
    "if (!is.character(err) || identical(err, args[6])) quit(status = 1)",
    "cat(err)"
  ), script)

  out <- processx::run(
    bash,
    c("-c", 'trap "" XFSZ; ulimit -f 16 && exec "$@"', "rxet-write-limit",
      file.path(R.home("bin"), "Rscript"), "--vanilla", script,
      dirname(find.package("rxet")), h$endpoint, FAULT_TOKEN, info$hash,
      as.character(info$file_size), dest, progress),
    timeout = 60000
  )
  written <- as.numeric(readLines(progress))
  expect_gt(written, 0)
  expect_lt(written, info$file_size)
  expect_match(out$stdout, "disk write failed")
  expect_match(out$stdout, "EFBIG|os error 27")
  expect_false(grepl(dir, out$stdout, fixed = TRUE))
  expect_false(grepl(FAULT_TOKEN, out$stdout, fixed = TRUE))
  expect_false(file.exists(dest))
  expect_length(list.files(dir, all.files = TRUE, pattern = "\\.part$"), 0)
})

test_that("unwritable destination: xet_download_file reports OS error without path leak", {
  skip_if_not(is_compiled(), "Rust extension not available")
  skip_if_not_installed("processx")
  skip_on_os("windows")

  dir <- tempfile("rxet-ro-")
  dir.create(dir)
  on.exit({
    Sys.chmod(dir, "0755")
    unlink(dir, recursive = TRUE)
  }, add = TRUE)
  Sys.chmod(dir, "0555")
  skip_if(file.access(dir, 2) == 0, "directory remains writable (e.g., running as root)")

  dest <- file.path(dir, "out.bin")
  out <- run_fault_case(function(client) {
    xet_download_file(client, FAULT_HASH, FAULT_TERM_LEN, dest)
    NULL
  })

  expect_s3_class(out$res, "error")
  msg <- conditionMessage(out$res)
  expect_match(msg, "disk write failed")
  expect_match(msg, "EACCES|PermissionDenied|os error 13")
  expect_false(grepl(dest, msg, fixed = TRUE))
  expect_false(grepl(dir, msg, fixed = TRUE))
  expect_false(grepl(FAULT_TOKEN, msg, fixed = TRUE))
  expect_lt(out$elapsed, 60)
  expect_false(file.exists(dest))
  expect_length(list.files(dir, all.files = TRUE, pattern = "\\.part$"), 0)
})
