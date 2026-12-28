# Note: Any variables prefixed with `.` are used for text
# replacement in the Makevars.in and Makevars.win.in

# check the packages MSRV first
source("tools/msrv.R")

# check DEBUG and NOT_CRAN environment variables
env_debug <- Sys.getenv("DEBUG")
env_not_cran <- Sys.getenv("NOT_CRAN")

# check if the vendored zip file exists
vendor_exists <- file.exists("src/rust/vendor.tar.xz")

is_not_cran <- env_not_cran != ""
is_debug <- env_debug != ""

if (is_debug) {
  # if we have DEBUG then we set not cran to true
  # CRAN is always release build
  is_not_cran <- TRUE
  message("Creating DEBUG build.")
}

if (!is_not_cran) {
  message("Building for CRAN.")
}

# we set cran flags only if NOT_CRAN is empty and if
# the vendored crates are present.
.cran_flags <- ifelse(
  !is_not_cran && vendor_exists,
  "-j 2 --offline",
  ""
)

# when DEBUG env var is present we use `--debug` build
.profile <- ifelse(is_debug, "", "--release")
.clean_targets <- ifelse(is_debug, "", "$(TARGET_DIR)")

# We specify this target when building for webR
webr_target <- "wasm32-unknown-emscripten"

# here we check if the platform we are building for is webr
is_wasm <- identical(R.version$platform, webr_target)

# print to terminal to inform we are building for webr
if (is_wasm) {
  message("Building for WebR")
}

# we check if we are making a debug build or not
# if so, the LIBDIR environment variable becomes:
# LIBDIR = $(TARGET_DIR)/{wasm32-unknown-emscripten}/debug
# this will be used to fill out the LIBDIR env var for Makevars.in
target_libpath <- if (is_wasm) "wasm32-unknown-emscripten" else NULL
cfg <- if (is_debug) "debug" else "release"

# used to replace @LIBDIR@
.libdir <- paste(c(target_libpath, cfg), collapse = "/")

# use this to replace @TARGET@
# we specify the target _only_ on webR
# there may be use cases later where this can be adapted or expanded
.target <- ifelse(is_wasm, paste0("--target=", webr_target), "")

# On macOS, Rust objects must not claim a newer minimum OS than R links with,
# or ld warns and the .so can need symbols R's own target lacks. Take that
# minimum from R's libR.dylib, so nothing is hard-coded. A
# MACOSX_DEPLOYMENT_TARGET set by the user always wins.
.macos_target <- ""
if (Sys.info()[["sysname"]] == "Darwin" &&
  Sys.getenv("MACOSX_DEPLOYMENT_TARGET") == "") {
  libr <- file.path(R.home("lib"), "libR.dylib")
  otool <- Sys.which("otool")
  if (file.exists(libr) && nzchar(otool)) {
    lines <- system2(otool, c("-l", libr), stdout = TRUE)
    # LC_BUILD_VERSION has "minos X.Y"; LC_VERSION_MIN_MACOSX has "version X.Y"
    minos <- sub("^\\s*(minos|version) ([0-9.]+)\\s*$", "\\2",
      grep("^\\s*(minos|version) [0-9.]+\\s*$", lines, value = TRUE))
    if (length(minos) > 0) {
      .macos_target <- paste0("MACOSX_DEPLOYMENT_TARGET=", minos[1], " ")
    }
  }
}

# add panic exports only for WASM builds
.panic_exports <- ifelse(
  is_wasm,
  "CARGO_PROFILE_DEV_PANIC=\"abort\" CARGO_PROFILE_RELEASE_PANIC=\"abort\" ",
  ""
)

# read in the Makevars.in file checking
is_windows <- .Platform[["OS.type"]] == "windows"

.lld_flags <- ""
.cargo_linker_env <- ""
if (is_windows && numeric_version(current_rust_version) >= "1.101.0") {
  r <- shQuote(file.path(R.home("bin"), "R.exe"))
  cc <- system(paste(r, "CMD config CC"), intern = TRUE)
  linker <- suppressWarnings(system(paste(cc, "-Wl,--version"), intern = TRUE))
  ld <- grep("^GNU ld ", linker, value = TRUE)
  ld_version <- if (length(ld)) extract_semver(ld[1]) else NA_character_

  # GNU ld before 2.44 mislinks the native TLS used by Rust 1.101 on Windows GNU.
  if (is.na(ld_version)) {
    message("Could not identify GNU ld; Rust 1.101+ needs GNU ld 2.44 or LLD on Windows GNU.")
  } else if (numeric_version(ld_version) < "2.44") {
    rust_info <- system2("rustc", "-vV", stdout = TRUE)
    rust_host <- sub("^host: ", "", grep("^host: ", rust_info, value = TRUE))
    sysroot <- system2("rustc", c("--print", "sysroot"), stdout = TRUE)
    rust_bin <- file.path(sysroot, "lib", "rustlib", rust_host, "bin")
    lld_dir <- file.path(rust_bin, "gcc-ld")
    gcc <- file.path(rust_bin, "self-contained", "x86_64-w64-mingw32-gcc.exe")
    gnu_host <- identical(rust_host, "x86_64-pc-windows-gnu")
    if (!file.exists(file.path(lld_dir, "ld.lld.exe")) || (gnu_host && !file.exists(gcc))) {
      stop("Rust 1.101+ needs GNU ld 2.44 or Rust's bundled linkers; check ", rust_bin, ".")
    }

    quote_make_path <- function(path) {
      path <- normalizePath(path, winslash = "/", mustWork = TRUE)
      path <- gsub("`", "\\`", path, fixed = TRUE)
      path <- gsub("$", "\\$$", path, fixed = TRUE)
      paste0('"', path, '"')
    }
    lld_arg <- quote_make_path(lld_dir)
    lld_arg <- gsub("#", "\\#", lld_arg, fixed = TRUE)
    .lld_flags <- paste0("-fuse-ld=lld -B", lld_arg)
    if (gnu_host) {
      # The GNU-host compiler also loads native code from Cargo proc macros.
      .cargo_linker_env <- paste0(
        "export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=",
        quote_make_path(gcc), " && "
      )
    }
    message("Using Rust's bundled LLD with GNU ld ", ld_version, ".")
  }
}

# if windows we replace in the Makevars.win.in
mv_fp <- ifelse(
  is_windows,
  "src/Makevars.win.in",
  "src/Makevars.in"
)

# set the output file
mv_ofp <- ifelse(
  is_windows,
  "src/Makevars.win",
  "src/Makevars"
)

# delete the existing Makevars{.win/.wasm}
if (file.exists(mv_ofp)) {
  message("Cleaning previous `", mv_ofp, "`.")
  invisible(file.remove(mv_ofp))
}

# fail early with a clear message if the platform template is missing,
# instead of the opaque `cannot open the connection` from readLines()
if (!file.exists(mv_fp)) {
  stop(
    "Missing build template '", mv_fp, "' for ",
    if (is_windows) "Windows" else "Unix",
    ". Expected the template to exist in the source tree; ",
    "cannot generate '", mv_ofp, "'."
  )
}

# read as a single string
mv_txt <- readLines(mv_fp)

# replace placeholder values
new_txt <- gsub("@CRAN_FLAGS@", .cran_flags, mv_txt) |>
  gsub("@PROFILE@", .profile, x = _) |>
  gsub("@CLEAN_TARGET@", .clean_targets, x = _) |>
  gsub("@LIBDIR@", .libdir, x = _) |>
  gsub("@TARGET@", .target, x = _) |>
  gsub("@PANIC_EXPORTS@", .panic_exports, x = _) |>
  gsub("@MACOSX_TARGET@", .macos_target, x = _) |>
  gsub("@LLD_FLAGS@", .lld_flags, x = _, fixed = TRUE) |>
  gsub("@CARGO_LINKER_ENV@", .cargo_linker_env, x = _, fixed = TRUE)

message("Writing `", mv_ofp, "`.")
con <- file(mv_ofp, open = "wb")
writeLines(new_txt, con, sep = "\n")
close(con)

message("`tools/config.R` has finished.")
