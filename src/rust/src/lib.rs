use extendr_api::prelude::*;
use xet::xet_session::{
    Sha256Policy, XetConfig, XetDownloadStreamGroup, XetFileInfo, XetSession, XetSessionBuilder,
};
use std::sync::Arc;
use std::panic;
use uuid::Uuid;

mod reader;
mod registry;
mod transfer;
#[cfg(test)]
mod tests;
use reader::{BytesSource, RangeSource, WindowedReader};
use registry::Registry;

struct XetClient {
    session: XetSession,
    endpoint: String,
    token: String,
}

/// Fetches ranges of one file through a download stream group, so every read
/// shares the same connection pool and auth token.
struct XetStreamSource {
    group: XetDownloadStreamGroup,
    info: XetFileInfo,
    token: String,
}

impl RangeSource for XetStreamSource {
    /// Downloads one contiguous range through a new stream on the shared group.
    fn fetch(&self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        if std::env::var("RXET_DEBUG").map(|v| v == "1").unwrap_or(false) {
            rprintln!("xet reader fetch {}..{}", start, end);
        }
        transfer::fetch_stream_range(&self.group, self.info.clone(), start, end, &self.token)
    }

    fn finish(&self) -> Result<(), String> {
        self.group
            .finish_blocking()
            .map(|_| ())
            .map_err(|e| transfer::format_session_error(&e, "stream finish error", &self.token, None))
    }
}

extern "C" {
    /// Builds the custom R connection declared in `src/connection.c`.
    #[allow(improper_ctypes)]
    fn rxet_connection_new(
        read_fun: extendr_api::SEXP,
        close_fun: extendr_api::SEXP,
        size: f64,
    ) -> extendr_api::SEXP;
}

/// Opens a reader over bytes held in memory and returns its id.
/// Internal (no `xet_` prefix, so not exported); used by offline tests.
/// @noRd
#[extendr]
fn rxet_memory_reader_open(bytes: Raw) -> extendr_api::Result<String> {
    let data = bytes.as_slice().to_vec();
    let size = data.len() as u64;
    let source: Box<dyn RangeSource + Send + Sync> = Box::new(BytesSource { bytes: data });
    let key = Uuid::new_v4().to_string();
    READERS
        .insert(key.clone(), WindowedReader::new(source, size))
        .map_err(Error::Other)?;
    Ok(key)
}

/// Opens a reader for on-demand range reads and returns its handle.
/// @noRd
#[extendr]
fn rxet_open_reader(handle: &str, file_hash: &str, file_size: f64) -> extendr_api::Result<String> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let size = whole_bytes("file_size", file_size)?;
        let client = acquire_client(handle)?;

        let group = transfer::build_download_stream_group(
            &client.session,
            &client.endpoint,
            &client.token,
        )
        .map_err(Error::Other)?;

        let source: Box<dyn RangeSource + Send + Sync> = Box::new(XetStreamSource {
            group,
            info: XetFileInfo::new(file_hash.to_string(), size),
            token: client.token.clone(),
        });
        let reader = WindowedReader::new(source, size);

        let key = Uuid::new_v4().to_string();
        READERS.insert(key.clone(), reader).map_err(Error::Other)?;
        Ok(key)
    }))
}

/// Reads exactly `length` bytes at `offset` from an open reader.
/// @noRd
#[extendr]
fn rxet_reader_read(reader_handle: &str, offset: f64, length: f64) -> extendr_api::Result<Robj> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let offset = whole_bytes("offset", offset)?;
        let length = whole_bytes("length", length)?;
        let reader = READERS
            .acquire(reader_handle)
            .map_err(Error::Other)?
            .ok_or_else(|| Error::Other("invalid or closed reader handle".to_string()))?;
        Ok(reader.read_at(offset, length).map_err(Error::Other)?.into_robj())
    }))
}

/// Closes a reader and releases its stream group.
/// @noRd
#[extendr]
fn rxet_close_reader(reader_handle: &str) -> extendr_api::Result<()> {
    let reader = READERS
        .remove(reader_handle)
        .map_err(Error::Other)?
        .ok_or_else(|| Error::Other("invalid or closed reader handle".to_string()))?;
    let _ = reader.finish();
    Ok(())
}

/// Wraps an open reader in a seekable R connection.
/// `read_fun(offset, length)` must return a raw vector; `close_fun()` runs on close.
/// The file size comes from the reader.
/// @noRd
#[extendr]
fn rxet_stream_connection(read_fun: Robj, close_fun: Robj, reader_handle: &str) -> extendr_api::Result<Robj> {
    if !read_fun.is_function() {
        return Err(Error::Other("read_fun must be a function".to_string()));
    }
    if !close_fun.is_function() {
        return Err(Error::Other("close_fun must be a function".to_string()));
    }
    let reader = READERS
        .acquire(reader_handle)
        .map_err(Error::Other)?
        .ok_or_else(|| Error::Other("invalid or closed reader handle".to_string()))?;
    let size = reader.file_size();
    drop(reader);
    let con = unsafe { rxet_connection_new(read_fun.get(), close_fun.get(), size as f64) };
    Ok(unsafe { Robj::from_sexp(con) })
}

/// Reports whether a reader handle is still registered.
/// @noRd
#[extendr]
fn rxet_reader_is_open(reader_handle: &str) -> bool {
    matches!(READERS.acquire(reader_handle), Ok(Some(_)))
}

/// Wraps a closure in panic::catch_unwind and converts panics to readable R errors.
fn safe_exec<F, T>(f: F) -> extendr_api::Result<T>
where
    F: FnOnce() -> extendr_api::Result<T> + panic::UnwindSafe,
{
    match panic::catch_unwind(f) {
        Ok(result) => result,
        Err(err) => {
            let msg = if let Some(s) = err.downcast_ref::<&str>() {
                s.to_string()
            } else if let Some(s) = err.downcast_ref::<String>() {
                s.clone()
            } else {
                "Unknown Rust panic occurred during execution".to_string()
            };
            Err(Error::Other(format!("Rust Panic: {}", msg)))
        }
    }
}

lazy_static::lazy_static! {
    static ref CLIENTS: Registry<XetClient> = Registry::new();
    // Boxed trait object so stream and memory sources share one registry.
    // `Send + Sync` are required: this is a `static`, and `Registry` stores `Arc<T>`.
    static ref READERS: Registry<WindowedReader<Box<dyn RangeSource + Send + Sync>>> = Registry::new();
}

/// Look up a client by handle and return an owned `Arc`.
/// The registry lock is released when this function returns, so blocking
/// network calls never hold the lock.
fn acquire_client(handle: &str) -> extendr_api::Result<Arc<XetClient>> {
    CLIENTS
        .acquire(handle)
        .map_err(Error::Other)?
        .ok_or_else(|| Error::Other("invalid or closed client handle".to_string()))
}

/// Converts an R double to a whole u64, rejecting non-finite, negative, fractional or >= 2^64 values.
/// The error names only the field, never the value.
fn whole_bytes(field: &str, v: f64) -> extendr_api::Result<u64> {
    if v.is_finite() && v >= 0.0 && v.fract() == 0.0 && v < 18446744073709551616.0 {
        Ok(v as u64)
    } else {
        Err(Error::Other(format!(
            "{field} must be a finite non-negative whole number"
        )))
    }
}

/// Build the per-client configuration. Starts from the environment
/// (`XetConfig::new()`), applies the high-performance preset if requested,
/// then lets explicit arguments override the fields they set.
fn build_config(
    timeout_sec: Option<f64>,
    cache_bytes: Option<f64>,
    high_perf: bool,
) -> extendr_api::Result<XetConfig> {
    let mut config = XetConfig::new();
    if high_perf {
        config = config.with_high_performance();
    }
    if let Some(t) = timeout_sec {
        let n = whole_bytes("timeout_sec", t)?;
        config = config
            .with_config("client.read_timeout", format!("{}s", n))
            .map_err(|_| Error::Other("could not apply timeout_sec".to_string()))?;
    }
    if let Some(c) = cache_bytes {
        let n = whole_bytes("cache_bytes", c)?;
        config = config
            .with_config("chunk_cache.size_bytes", n)
            .map_err(|_| Error::Other("could not apply cache_bytes".to_string()))?;
    }
    Ok(config)
}

/// Initialize a Xet storage client with endpoint and authentication token.
/// Configuration starts from the HF_XET_* environment, then the optional
/// arguments are applied (high-performance preset first, explicit values last).
/// Returns a UUID string handle that identifies the client session.
/// @noRd
#[extendr]
fn rxet_init_client(
    endpoint: &str,
    token: &str,
    timeout_sec: Option<f64>,
    cache_bytes: Option<f64>,
    high_perf: bool,
) -> extendr_api::Result<String> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let config = build_config(timeout_sec, cache_bytes, high_perf)?;

        let session = XetSessionBuilder::new_with_config(config)
            .build()
            .map_err(|e| Error::Other(format!("XetSession build failed: {}", e)))?;

        let client = XetClient {
            session,
            endpoint: endpoint.to_string(),
            token: token.to_string(),
        };

        let handle = Uuid::new_v4().to_string();
        CLIENTS.insert(handle.clone(), client).map_err(Error::Other)?;

        // Print debug message only if RXET_DEBUG=1
        if std::env::var("RXET_DEBUG").map(|v| v == "1").unwrap_or(false) {
            rprintln!("XET Client initialized: {}", handle);
        }
        Ok(handle)
    }))
}

/// Close and free a Xet storage client
/// @noRd
#[extendr]
fn rxet_close_client(handle: &str) -> extendr_api::Result<()> {
    CLIENTS
        .remove(handle)
        .map_err(Error::Other)?
        .ok_or_else(|| Error::Other("invalid or already-closed client handle".to_string()))?;
    Ok(())
}

/// Download an entire file from Xet storage into memory without disk writes
/// Uses xet-core's streaming API to fetch file in chunks and return as R raw vector.
/// @noRd
#[extendr]
fn rxet_stream_raw(
    handle: &str,
    file_hash: &str,
    file_size: f64,
) -> extendr_api::Result<Robj> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let size_bytes = whole_bytes("file_size", file_size)?;

        drop(acquire_client(handle)?);
        let mut out = transfer::allocate_raw(size_bytes)?;
        let client = acquire_client(handle)?;

        let group = transfer::build_download_stream_group(
            &client.session,
            &client.endpoint,
            &client.token,
        )
        .map_err(Error::Other)?;

        transfer::stream_to_raw(&group, file_hash, size_bytes, None, &client.token, &mut out)?;

        Ok(out)
    }))
}

/// Stream a specific byte range of a file directly into memory as R data
/// Downloads only the chunks needed to reconstruct the requested byte range.
/// @noRd
#[extendr]
fn rxet_stream_range(
    handle: &str,
    file_hash: &str,
    total_size: f64,
    start_offset: f64,
    end_offset: f64,
) -> extendr_api::Result<Robj> {
    safe_exec(panic::AssertUnwindSafe(|| {
        // Validate inputs
        let total = whole_bytes("file_size", total_size)?;
        let start = whole_bytes("start_offset", start_offset)?;
        let end = whole_bytes("end_offset", end_offset)?;
        if start > total {
            return Err(Error::Other(format!(
                "invalid start offset: {} (file size: {})",
                start, total
            )));
        }
        if end <= start || end > total {
            return Err(Error::Other(format!(
                "invalid end offset: {} (must be > start {} and <= file size {})",
                end, start, total
            )));
        }
        let size = end.checked_sub(start).ok_or_else(|| {
            Error::Other(format!("invalid byte range: end {end} is before start {start}"))
        })?;

        drop(acquire_client(handle)?);
        let mut out = transfer::allocate_raw(size)?;
        let client = acquire_client(handle)?;

        let group = transfer::build_download_stream_group(
            &client.session,
            &client.endpoint,
            &client.token,
        )
        .map_err(Error::Other)?;

        transfer::stream_to_raw(&group, file_hash, total, Some(start..end), &client.token, &mut out)?;

        Ok(out)
    }))
}

/// Download a file from Xet storage to a local path
/// @noRd
#[extendr]
fn rxet_download_file(
    handle: &str,
    hash: &str,
    file_size: f64,
    dest_path: &str,
) -> extendr_api::Result<()> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let size = whole_bytes("file_size", file_size)?;

        let client = acquire_client(handle)?;
        let dest = std::path::PathBuf::from(dest_path);

        transfer::download_file_to_path(
            &client.session,
            &client.endpoint,
            &client.token,
            hash,
            size,
            dest,
        )
        .map_err(Error::Other)
    }))
}

/// Upload a local file to Xet storage
/// @noRd
#[extendr]
fn rxet_upload_file(handle: &str, src_path: &str) -> extendr_api::Result<Robj> {
    safe_exec(panic::AssertUnwindSafe(|| {
        let client = acquire_client(handle)?;

        let src = std::path::PathBuf::from(src_path);

        let commit = client
            .session
            .new_upload_commit()
            .map_err(|e| {
                Error::Other(transfer::format_session_error(
                    &e,
                    "upload commit error",
                    &client.token,
                    None,
                ))
            })?
            .with_endpoint(&client.endpoint)
            .with_token_info(&client.token, u64::MAX)
            .build_blocking()
            .map_err(|e| {
                Error::Other(transfer::format_session_error(
                    &e,
                    "build upload commit error",
                    &client.token,
                    None,
                ))
            })?;

        let _upload = commit
            .upload_from_path_blocking(src, Sha256Policy::Skip)
            .map_err(|e| {
                Error::Other(transfer::format_session_error(
                    &e,
                    "upload error",
                    &client.token,
                    None,
                ))
            })?;

        let report = commit.commit_blocking().map_err(|e| {
            Error::Other(transfer::format_session_error(
                &e,
                "commit error",
                &client.token,
                None,
            ))
        })?;

        if report.uploads.len() != 1 {
            return Err(Error::Other(format!(
                "expected exactly one uploaded file, got {}",
                report.uploads.len()
            )));
        }

        let meta = report
            .uploads
            .values()
            .next()
            .ok_or_else(|| Error::Other("no upload metadata in report".to_string()))?;

        let result = list!(
            hash = meta.xet_info.hash.clone(),
            file_size = meta.xet_info.file_size.unwrap_or(0) as f64
        );
        Ok(result.into_robj())
    }))
}

extendr_module! {
    mod rxet;
    fn rxet_init_client;
    fn rxet_close_client;
    fn rxet_download_file;
    fn rxet_upload_file;
    fn rxet_stream_raw;
    fn rxet_stream_range;
    fn rxet_open_reader;
    fn rxet_reader_read;
    fn rxet_close_reader;
    fn rxet_stream_connection;
    fn rxet_reader_is_open;
    fn rxet_memory_reader_open;
}
