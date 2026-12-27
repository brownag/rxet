//! Shared download and stream transfer helpers.

use extendr_api::prelude::*;
use std::ops::Range;
use std::path::PathBuf;
use xet::xet_session::{XetDownloadStreamGroup, XetFileInfo, XetSession};

/// Builds a download stream group using the client's endpoint and static bearer token.
pub(crate) fn build_download_stream_group(
    session: &XetSession,
    endpoint: &str,
    token: &str,
) -> Result<XetDownloadStreamGroup, String> {
    session
        .new_download_stream_group()
        .map_err(|e| format!("download stream group error: {}", e))?
        .with_endpoint(endpoint)
        .with_token_info(token, u64::MAX)
        .build_blocking()
        .map_err(|e| format!("build download stream group error: {}", e))
}

/// Fetches one byte range `[start, end)` on `group` into a `Vec<u8>`.
/// Rejects responses longer than `end - start`; short-read checks are left to the caller.
pub(crate) fn fetch_stream_range(
    group: &XetDownloadStreamGroup,
    info: XetFileInfo,
    start: u64,
    end: u64,
) -> Result<Vec<u8>, String> {
    let expected = end - start;
    let mut stream = group
        .download_stream_blocking(info, Some(start..end))
        .map_err(|e| format!("download stream error: {}", e))?;
    stream.start();

    let mut buf = Vec::with_capacity(expected as usize);
    while let Some(chunk) = stream
        .blocking_next()
        .map_err(|e| format!("stream read error: {}", e))?
    {
        buf.extend_from_slice(&chunk);
        if buf.len() as u64 > expected {
            return Err(format!(
                "stream returned more than {expected} bytes for range {start}..{end}"
            ));
        }
    }
    Ok(buf)
}

/// Allocates an R raw vector with room for exactly `len` bytes.
/// Allocating first means an impossible request fails before any network call.
pub(crate) fn allocate_raw(len: u64) -> extendr_api::Result<Robj> {
    let len = usize::try_from(len).map_err(|_| {
        Error::Other(format!("{len} bytes does not fit in memory on this platform"))
    })?;
    Ok(<Robj as Rinternals>::alloc_vector(
        extendr_api::rtype_to_sxp(Rtype::Raw),
        len,
    ))
}

/// Copies chunks into a destination of `capacity` bytes and requires exactly `expected` bytes.
/// Pure Rust so bounds and length checks can be tested without an R runtime.
pub(crate) fn copy_chunks<F, W>(
    capacity: usize,
    expected: u64,
    file_hash: &str,
    mut next_chunk: F,
    mut write_at: W,
) -> Result<(), String>
where
    F: FnMut() -> Result<Option<Vec<u8>>, String>,
    W: FnMut(usize, &[u8]) -> Result<(), String>,
{
    let mut filled = 0usize;
    while let Some(chunk) = next_chunk()? {
        let end = filled
            .checked_add(chunk.len())
            .filter(|end| *end <= capacity)
            .ok_or_else(|| {
                format!("stream returned more than {capacity} bytes for hash {file_hash}")
            })?;
        write_at(filled, &chunk)?;
        filled = end;
    }
    if filled as u64 != expected {
        return Err(format!(
            "stream returned {filled} bytes, expected {expected} for hash {file_hash}"
        ));
    }
    Ok(())
}

/// Fills a preallocated raw vector from a chunk source and requires exactly `len` bytes.
/// Chunks are copied straight into the R vector, so the file is held once in memory.
fn fill_raw<F>(
    out: &mut Robj,
    len: u64,
    file_hash: &str,
    mut next_chunk: F,
) -> extendr_api::Result<()>
where
    F: FnMut() -> Result<Option<Vec<u8>>, String>,
{
    let capacity = out.len();
    copy_chunks(
        capacity,
        len,
        file_hash,
        &mut next_chunk,
        |filled, chunk| {
            let end = filled + chunk.len();
            out.as_raw_slice_mut()
                .ok_or_else(|| "could not write to the allocated raw vector".to_string())?
                [filled..end]
                .copy_from_slice(chunk);
            Ok(())
        },
    )
    .map_err(Error::Other)
}

/// Streams a full file (`range = None`) or byte range (`range = Some(start..end)`)
/// into a preallocated R raw vector.
pub(crate) fn stream_to_raw(
    group: &XetDownloadStreamGroup,
    file_hash: &str,
    total_size: u64,
    range: Option<Range<u64>>,
    out: &mut Robj,
) -> extendr_api::Result<()> {
    let expected = range
        .as_ref()
        .map(|r| r.end - r.start)
        .unwrap_or(total_size);
    let info = XetFileInfo::new(file_hash.to_string(), total_size);
    let mut stream = group
        .download_stream_blocking(info, range)
        .map_err(|e| Error::Other(format!("download stream error: {}", e)))?;

    stream.start();

    fill_raw(out, expected, file_hash, || {
        stream
            .blocking_next()
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(|e| format!("stream read error: {}", e))
    })
}

/// Parses the unsigned integer that follows `label` in `text`.
fn number_after(text: &str, label: &str) -> Option<u64> {
    text.split(label)
        .nth(1)?
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// Maps an hf-xet size-mismatch error to a plain message naming both sizes.
/// Returns None for any other error text, or when the downloaded count cannot be parsed.
pub(crate) fn size_mismatch_message(expected: u64, err_text: &str) -> Option<String> {
    let actual: u64 = if err_text.contains("File size mismatch") {
        err_text
            .split("downloaded ")
            .nth(1)?
            .split_whitespace()
            .next()?
            .parse()
            .ok()?
    } else if err_text.contains("panicked with message")
        && err_text.contains("assertion `left == right` failed")
    {
        // Debug-build panic form (xet-data progress_types.rs:521). Only `expected` is trusted;
        // whichever operand equals it, the other is the downloaded count.
        let left = number_after(err_text, "left: ")?;
        let right = number_after(err_text, "right: ")?;
        if left == expected {
            right
        } else if right == expected {
            left
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some(format!(
        "downloaded size does not match file_size: expected {expected} bytes, got {actual} bytes"
    ))
}

/// Maps a file-download error to a plain size-mismatch message when recognized,
/// or prefixes it with `label`.
pub(crate) fn map_download_error(expected: u64, label: &str, err_text: &str) -> String {
    match size_mismatch_message(expected, err_text) {
        Some(msg) => msg,
        None => format!("{label}: {err_text}"),
    }
}

/// Downloads one file to `dest` via a fresh file download group.
pub(crate) fn download_file_to_path(
    session: &XetSession,
    endpoint: &str,
    token: &str,
    hash: &str,
    file_size: u64,
    dest: PathBuf,
) -> Result<(), String> {
    let info = XetFileInfo::new(hash.to_string(), file_size);
    let group = session
        .new_file_download_group()
        .map_err(|e| format!("download group error: {}", e))?
        .with_endpoint(endpoint)
        .with_token_info(token, u64::MAX)
        .build_blocking()
        .map_err(|e| format!("build download group error: {}", e))?;

    group
        .download_file_to_path_blocking(info, dest)
        .map_err(|e| map_download_error(file_size, "download error", &e.to_string()))?;

    group
        .finish_blocking()
        .map_err(|e| map_download_error(file_size, "finish error", &e.to_string()))?;

    Ok(())
}
