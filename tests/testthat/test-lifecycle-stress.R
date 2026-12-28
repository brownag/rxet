# Lifecycle stress tests (G14):
# 1. Offline FD/thread baseline stability across repeated create/close cycles.
# 2. Close-during-transfer for download (xet_open_stream_connection) and
#    close lifecycle for blocking upload/download against local_cas_server.
#
# Note: xet_upload_file() and xet_download_file() are single blocking .Call()
# calls in single-threaded R, so true mid-call xet_client_close() applies to
# xet_open_stream_connection(), while blocking upload/download cover pre-close
# rejection, immediate post-transfer close, and failed-transfer close.

skip_without_proc_self <- function() {
  skip_if_not(
    dir.exists("/proc/self/fd") && file.exists("/proc/self/status"),
    "/proc/self FD/thread inspection not available"
  )
}

proc_fd_count <- function() {
  length(list.files("/proc/self/fd"))
}

proc_thread_count <- function() {
  lines <- readLines("/proc/self/status", warn = FALSE)
  line <- grep("^Threads:", lines, value = TRUE)
  if (length(line) == 0L) return(NA_integer_)
  as.integer(sub("^Threads:\\s+", "", line[1L]))
}

wait_for_baseline <- function(base_fds, base_threads, timeout = 2) {
  deadline <- Sys.time() + timeout
  repeat {
    fds <- proc_fd_count()
    threads <- proc_thread_count()
    if (fds <= base_fds && threads <= base_threads) {
      return(list(fds = fds, threads = threads))
    }
    if (Sys.time() >= deadline) {
      return(list(fds = fds, threads = threads))
    }
    Sys.sleep(0.02)
  }
}

stress_closed_port <- function() {
  repeat {
    port <- sample(20000:40000, 1)
    conn <- suppressWarnings(tryCatch(
      socketConnection("127.0.0.1", port, open = "r", timeout = 1),
      error = function(e) NULL
    ))
    if (is.null(conn)) return(port)
    close(conn)
  }
}

make_stress_client <- function(endpoint, token = "stress_token", read_timeout = "2s") {
  vars <- c("HF_XET_CLIENT_READ_TIMEOUT", "HF_XET_CLIENT_RETRY_MAX_ATTEMPTS")
  old <- Sys.getenv(vars, unset = NA)
  on.exit({
    for (v in vars) {
      if (is.na(old[[v]])) {
        Sys.unsetenv(v)
      } else {
        do.call(Sys.setenv, stats::setNames(list(old[[v]]), v))
      }
    }
  }, add = TRUE)
  Sys.setenv(
    HF_XET_CLIENT_READ_TIMEOUT = read_timeout,
    HF_XET_CLIENT_RETRY_MAX_ATTEMPTS = "1"
  )
  xet_client_new(endpoint, token)
}

start_stress_cas <- function(env = parent.frame()) {
  old_hf_home <- Sys.getenv("HF_HOME", unset = NA)
  hf_dir <- tempfile("hf_home_")
  Sys.setenv(HF_HOME = hf_dir)
  h <- start_local_cas()
  cleanup <- function() {
    stop_local_cas(h)
    unlink(hf_dir, recursive = TRUE)
    if (is.na(old_hf_home)) {
      Sys.unsetenv("HF_HOME")
    } else {
      Sys.setenv(HF_HOME = old_hf_home)
    }
  }
  do.call(on.exit, list(bquote(.(cleanup)()), add = TRUE), envir = env)
  h
}

no_stress_part_files <- function(dir, dest) {
  pattern <- paste0("^\\.", gsub(".", "\\.", basename(dest), fixed = TRUE), "-.*\\.part$")
  length(grep(pattern, list.files(dir, all.files = TRUE))) == 0L
}

test_that("repeated client create/close cycles return FD and thread counts to baseline", {
  skip_if_not(is_compiled(), "Rust extension not available")
  skip_without_proc_self()

  # Warm up once so any one-time process initialization settles before baseline.
  warm <- xet_client_new("https://example.com", "stress-token")
  xet_client_close(warm)
  Sys.sleep(0.05)

  base_fds <- proc_fd_count()
  base_threads <- proc_thread_count()
  expect_false(is.na(base_threads))

  last_handle <- NULL
  for (i in seq_len(50L)) {
    h <- xet_client_new("https://example.com", "stress-token")
    expect_true(is.character(h) && length(h) == 1L && nzchar(h))
    xet_client_close(h)
    last_handle <- h
  }

  expect_error(xet_client_close(last_handle), "invalid")

  settled <- wait_for_baseline(base_fds, base_threads)
  expect_lte(settled$fds, base_fds)
  expect_lte(settled$threads, base_threads)
})

test_that("failed download cycles return FD and thread counts to baseline with no .part leftovers", {
  skip_if_not(is_compiled(), "Rust extension not available")
  skip_without_proc_self()

  dir <- tempfile("rxet-stress-dl-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)
  dest <- file.path(dir, "out.bin")
  endpoint <- sprintf("http://127.0.0.1:%d", stress_closed_port())
  hash <- strrep("a", 64)

  # A failed download can leave runtime resources active after client close.
  # Let the warmup drain before measuring the repeated cycles.
  idle_fds <- proc_fd_count()
  idle_threads <- proc_thread_count()
  warm <- make_stress_client(endpoint)
  expect_error(xet_download_file(warm, hash, 1024, dest))
  xet_client_close(warm)
  baseline <- wait_for_baseline(idle_fds, idle_threads, timeout = 10)

  for (i in seq_len(5L)) {
    client <- make_stress_client(endpoint)
    expect_error(xet_download_file(client, hash, 1024, dest))
    xet_client_close(client)
    expect_false(file.exists(dest))
    expect_true(no_stress_part_files(dir, dest))
  }

  settled <- wait_for_baseline(baseline$fds, baseline$threads, timeout = 10)
  expect_lte(settled$fds, baseline$fds)
  expect_lte(settled$threads, baseline$threads)
})

test_that("download stream completes after xet_client_close mid-transfer", {
  skip_without_local_cas()
  h <- start_stress_cas()

  uploader <- xet_client_new(h$endpoint, "local-test-token")
  on.exit(tryCatch(xet_client_close(uploader), error = function(e) NULL), add = TRUE)
  # Larger than the initial reader window so the tail requires another fetch.
  bytes <- make_fixture_bytes(2L * 1024L * 1024L, seed = 21L)
  info <- upload_fixture(uploader, bytes)
  xet_client_close(uploader)

  reader_client <- xet_client_new(h$endpoint, "local-test-token")
  on.exit(tryCatch(xet_client_close(reader_client), error = function(e) NULL), add = TRUE)

  conn <- xet_open_stream_connection(reader_client, info$hash, info$file_size)
  on.exit(tryCatch(close(conn), error = function(e) NULL), add = TRUE)

  head_bytes <- readBin(conn, "raw", 64L)
  expect_identical(head_bytes, bytes[1:64])

  # Close the client handle while the stream connection is mid-transfer.
  xet_client_close(reader_client)

  expect_error(
    xet_download_file(reader_client, info$hash, info$file_size, tempfile()),
    "invalid or closed"
  )
  expect_error(
    xet_open_stream_connection(reader_client, info$hash, info$file_size),
    "invalid or closed"
  )

  # The in-flight stream continues to read cleanly until EOF.
  tail_bytes <- readBin(conn, "raw", length(bytes))
  expect_identical(c(head_bytes, tail_bytes), bytes)
  expect_no_error(close(conn))
})

test_that("upload and download lifecycle handle close before, after, and on failed transfer", {
  skip_without_local_cas()
  h <- start_stress_cas()

  dir <- tempfile("rxet-stress-ul-")
  dir.create(dir)
  on.exit(unlink(dir, recursive = TRUE), add = TRUE)

  bytes <- make_fixture_bytes(65536L, seed = 22L)
  src <- file.path(dir, "in.bin")
  writeBin(bytes, src)

  # Pre-close rejection for both upload and download.
  closed_client <- make_stress_client(h$endpoint, "rxet-stress-canary-9a1b")
  xet_client_close(closed_client)
  expect_error(xet_upload_file(closed_client, src), "invalid or closed")
  expect_error(
    xet_download_file(closed_client, strrep("a", 64), 64, file.path(dir, "nope.bin")),
    "invalid or closed"
  )

  has_proc <- dir.exists("/proc/self/fd") && file.exists("/proc/self/status")
  if (has_proc) {
    Sys.sleep(0.05)
    base_fds <- proc_fd_count()
    base_threads <- proc_thread_count()
  }

  # Repeated upload+close and download+close cycles.
  expected_hash <- NULL
  for (i in seq_len(5L)) {
    ul_client <- make_stress_client(h$endpoint, "local-test-token")
    info <- xet_upload_file(ul_client, src)
    xet_client_close(ul_client)
    expect_error(xet_upload_file(ul_client, src), "invalid or closed")

    if (is.null(expected_hash)) expected_hash <- info$hash
    expect_identical(info$hash, expected_hash)
    expect_identical(info$file_size, 65536)

    dest <- file.path(dir, sprintf("out-%d.bin", i))
    dl_client <- make_stress_client(h$endpoint, "local-test-token")
    xet_download_file(dl_client, info$hash, info$file_size, dest)
    xet_client_close(dl_client)
    expect_error(xet_download_file(dl_client, info$hash, info$file_size, dest), "invalid or closed")
    expect_identical(readBin(dest, "raw", 65536L), bytes)
  }

  if (has_proc) {
    settled <- wait_for_baseline(base_fds, base_threads)
    expect_lte(settled$fds, base_fds)
    expect_lte(settled$threads, base_threads)
  }

  # Failed upload against stopped server followed by close does not leak token or FDs.
  stop_local_cas(h)
  fail_client <- make_stress_client(h$endpoint, "rxet-stress-canary-9a1b")
  err <- tryCatch(
    {
      xet_upload_file(fail_client, src)
      NULL
    },
    error = function(e) e
  )
  expect_s3_class(err, "error")
  expect_false(grepl("rxet-stress-canary-9a1b", conditionMessage(err), fixed = TRUE))
  expect_no_error(xet_client_close(fail_client))

  if (has_proc) {
    settled <- wait_for_baseline(base_fds, base_threads)
    expect_lte(settled$fds, base_fds)
    expect_lte(settled$threads, base_threads)
  }
})
