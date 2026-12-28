//! Shared download and stream transfer helpers.

use extendr_api::prelude::*;
use std::ops::Range;
use std::path::{Path, PathBuf};
use xet::xet_session::{SessionError, XetDownloadStream, XetDownloadStreamGroup, XetFileInfo, XetSession};

/// Redacts exact occurrences of a non-empty bearer token from error text.
pub(crate) fn redact_token(text: &str, token: &str) -> String {
    if token.is_empty() || !text.contains(token) {
        text.to_string()
    } else {
        text.replace(token, "[REDACTED]")
    }
}

fn push_safe_parent(candidates: &mut Vec<String>, path: &Path) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty()
            && parent != Path::new(".")
            && parent.parent().is_some()
        {
            candidates.push(parent.to_string_lossy().into_owned());
            if let Ok(canon) = parent.canonicalize() {
                if canon.parent().is_some() {
                    candidates.push(canon.to_string_lossy().into_owned());
                }
            }
        }
    }
}

/// Returns details for classification and display. Full paths cannot supply
/// error codes; bare relative parent names can also be legitimate diagnostic text.
pub(crate) fn strip_dest_path(text: &str, dest: &Path) -> (String, String) {
    let mut candidates = vec![dest.to_string_lossy().into_owned()];
    push_safe_parent(&mut candidates, dest);
    if let Ok(abs) = std::path::absolute(dest) {
        candidates.push(abs.to_string_lossy().into_owned());
        push_safe_parent(&mut candidates, &abs);
    }
    candidates.retain(|s| !s.is_empty());
    candidates.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    candidates.dedup();

    let mut out = text.to_string();
    let mut relative_parents = Vec::new();
    for candidate in candidates {
        if Path::new(&candidate).is_absolute() {
            out = out.replace(&candidate, "<path>");
        } else if candidate.contains(['/', '\\']) {
            out = replace_relative_path(&out, &candidate);
        } else {
            relative_parents.push(candidate);
        }
    }
    let detail = out.clone();
    for parent in relative_parents {
        out = replace_relative_path(&out, &parent);
    }
    (detail, out)
}

fn replace_relative_path(text: &str, candidate: &str) -> String {
    let mut redacted = String::new();
    let mut copied = 0;
    let is_path_char = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '.');
    for (start, _) in text.match_indices(candidate) {
        let end = start + candidate.len();
        let before = text[..start].chars().next_back();
        let after = text[end..].chars().next();
        if before.is_some_and(|c| is_path_char(c) || matches!(c, '/' | '\\'))
            || after.is_some_and(is_path_char)
        {
            continue;
        }
        redacted.push_str(&text[copied..start]);
        redacted.push_str("<path>");
        copied = end;
    }
    redacted.push_str(&text[copied..]);
    redacted
}

fn os_error_code_name(code: i32) -> Option<&'static str> {
    #[cfg(unix)]
    {
        match code {
            1 => return Some("EPERM"),
            2 => return Some("ENOENT"),
            5 => return Some("EIO"),
            13 => return Some("EACCES"),
            17 => return Some("EEXIST"),
            20 => return Some("ENOTDIR"),
            21 => return Some("EISDIR"),
            22 => return Some("EINVAL"),
            23 => return Some("ENFILE"),
            24 => return Some("EMFILE"),
            27 => return Some("EFBIG"),
            28 => return Some("ENOSPC"),
            30 => return Some("EROFS"),
            32 => return Some("EPIPE"),
            #[cfg(target_os = "linux")]
            122 => return Some("EDQUOT"),
            #[cfg(any(
                target_os = "macos",
                target_os = "freebsd",
                target_os = "openbsd",
                target_os = "netbsd",
                target_os = "dragonfly"
            ))]
            69 => return Some("EDQUOT"),
            _ => {}
        }
    }
    #[cfg(windows)]
    {
        match code {
            2 => return Some("ERROR_FILE_NOT_FOUND"),
            3 => return Some("ERROR_PATH_NOT_FOUND"),
            5 => return Some("ERROR_ACCESS_DENIED"),
            19 => return Some("ERROR_WRITE_PROTECT"),
            32 => return Some("ERROR_SHARING_VIOLATION"),
            112 => return Some("ERROR_DISK_FULL"),
            183 => return Some("ERROR_ALREADY_EXISTS"),
            _ => {}
        }
    }
    None
}

fn extract_os_error_code(text: &str) -> Option<i32> {
    for part in text.split("(os error ").skip(1) {
        if let Some((digits, _)) = part.split_once(')') {
            if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
                if let Ok(code) = digits.parse::<i32>() {
                    return Some(code);
                }
            }
        }
    }
    None
}

fn disk_write_context(is_io_variant: bool, text: &str) -> Option<String> {
    let looks_like_io = is_io_variant
        || text.contains("IO Error:")
        || text.contains("I/O error:")
        || text.contains("write_vectored returned 0");
    if !looks_like_io {
        return None;
    }
    if let Some(code) = extract_os_error_code(text) {
        let kind = std::io::Error::from_raw_os_error(code).kind();
        let mut parts = Vec::with_capacity(3);
        if let Some(sym) = os_error_code_name(code) {
            parts.push(sym.to_string());
        }
        parts.push(format!("{kind:?}"));
        parts.push(format!("os error {code}"));
        return Some(format!("disk write failed ({})", parts.join(", ")));
    }
    let kind_hint = if text.contains("write_vectored returned 0") {
        Some("WriteZero")
    } else if text.contains("No space left on device") {
        Some("StorageFull")
    } else if text.contains("Permission denied") {
        Some("PermissionDenied")
    } else if text.contains("Read-only file system") {
        Some("ReadOnlyFilesystem")
    } else {
        None
    };
    match kind_hint {
        Some(kind) => Some(format!("disk write failed ({kind})")),
        None => Some("disk write failed".to_string()),
    }
}

fn parse_http_status_at(s: &str) -> Option<u16> {
    let bytes = s.as_bytes();
    if bytes.len() < 3 || !bytes[..3].iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if bytes.len() > 3 && bytes[3].is_ascii_digit() {
        return None;
    }
    let code = s[..3].parse::<u16>().ok()?;
    (100..=599).contains(&code).then_some(code)
}

/// Extracts an unambiguous HTTP status code (100..=599) from an error string.
pub(crate) fn extract_http_status(text: &str) -> Option<u16> {
    for prefix in [
        "HTTP status client error (",
        "HTTP status server error (",
        "HTTP status redirection (",
        "HTTP status informational (",
        "HTTP status unknown status (",
    ] {
        for rest in text.split(prefix).skip(1) {
            if let Some(code) = parse_http_status_at(rest) {
                return Some(code);
            }
        }
    }
    for rest in text.split("HTTP/").skip(1) {
        if let Some((_, after_ver)) = rest.split_once(' ') {
            if let Some(code) = parse_http_status_at(after_ver) {
                return Some(code);
            }
        }
    }
    for rest in text.split("HTTP ").skip(1) {
        if let Some(code) = parse_http_status_at(rest) {
            return Some(code);
        }
    }
    let lower = text.to_ascii_lowercase();
    for prefix in ["status code ", "status "] {
        for rest in lower.split(prefix).skip(1) {
            if let Some(code) = parse_http_status_at(rest) {
                return Some(code);
            }
        }
    }
    None
}

/// Maps an extracted HTTP status and `hf-xet` `SessionError` variant to a retry hint.
/// `hf-xet 1.7.0` does not expose `Retry-After` headers, so no delay value is synthesized.
pub(crate) fn http_retry_hint(
    status: Option<u16>,
    err: &SessionError,
) -> Option<(Option<u16>, &'static str)> {
    match (status, err) {
        (Some(429), _) | (None, SessionError::RateLimited(_)) => {
            Some((Some(429), "retryable: rate limited; back off before retrying"))
        }
        (Some(501), _) => {
            Some((Some(501), "not retryable: server does not implement this request"))
        }
        (Some(code @ 500..=599), _) => {
            Some((Some(code), "retryable: transient server error"))
        }
        (None, SessionError::ServerError(_)) => {
            Some((None, "retryable: transient server error (HTTP 5xx)"))
        }
        (Some(408), _) => Some((Some(408), "retryable: request timed out")),
        (None, SessionError::Timeout(_)) => Some((None, "retryable: request timed out")),
        (Some(401), _) => {
            Some((Some(401), "not retryable with current token: refresh credentials"))
        }
        (None, SessionError::Authentication(_)) => {
            Some((None, "not retryable with current token: refresh credentials"))
        }
        (Some(403), _) => Some((Some(403), "not retryable: access forbidden")),
        (Some(404), _) => Some((Some(404), "not retryable: resource not found")),
        (None, SessionError::NotFound(_)) => Some((None, "not retryable: resource not found")),
        (Some(416), _) => Some((Some(416), "not retryable: range not satisfiable")),
        (Some(code @ 400..=499), _) => Some((Some(code), "not retryable: client error")),
        _ => None,
    }
}

/// Formats an `hf-xet` error with token redaction, optional destination path stripping,
/// OS-level disk-write context (only when `dest.is_some()`), and HTTP status/retry hints.
pub(crate) fn format_session_error(
    err: &SessionError,
    label: &str,
    token: &str,
    dest: Option<&Path>,
) -> String {
    format_transfer_detail(err, label, token, dest, redact_token(&err.to_string(), token))
}

fn format_transfer_detail(
    err: &SessionError,
    label: &str,
    token: &str,
    dest: Option<&Path>,
    mut sanitized: String,
) -> String {
    let status;
    if let Some(path) = dest {
        let (detail, display) = strip_dest_path(&sanitized, path);
        sanitized = display;
        if let Some(ctx) = disk_write_context(matches!(err, SessionError::Io(_)), &detail) {
            return redact_token(&format!("{label}: {ctx}: {sanitized}"), token);
        }
        status = extract_http_status(&detail);
    } else {
        status = extract_http_status(&sanitized);
    }
    if let Some((status, hint)) = http_retry_hint(status, err) {
        let tag = match status {
            Some(code) => format!("HTTP {code}; {hint}"),
            None => hint.to_string(),
        };
        return redact_token(&format!("{label}: [{tag}] {sanitized}"), token);
    }
    redact_token(&format!("{label}: {sanitized}"), token)
}

/// Formats a file-download error, keeping plain size-mismatch phrasing ahead of other enrichment.
pub(crate) fn format_download_error(
    expected: u64,
    err: &SessionError,
    label: &str,
    token: &str,
    dest: &Path,
) -> String {
    let sanitized = redact_token(&err.to_string(), token);
    if let Some(msg) = size_mismatch_message(expected, &sanitized) {
        return redact_token(&msg, token);
    }
    format_transfer_detail(err, label, token, Some(dest), sanitized)
}

/// Builds a download stream group using the client's endpoint and static bearer token.
pub(crate) fn build_download_stream_group(
    session: &XetSession,
    endpoint: &str,
    token: &str,
) -> Result<XetDownloadStreamGroup, String> {
    session
        .new_download_stream_group()
        .map_err(|e| format_session_error(&e, "download stream group error", token, None))?
        .with_endpoint(endpoint)
        .with_token_info(token, u64::MAX)
        .build_blocking()
        .map_err(|e| format_session_error(&e, "build download stream group error", token, None))
}

fn start_download_stream(
    group: &XetDownloadStreamGroup,
    info: XetFileInfo,
    range: Option<Range<u64>>,
    token: &str,
) -> Result<XetDownloadStream, String> {
    let mut stream = group
        .download_stream_blocking(info, range)
        .map_err(|e| format_session_error(&e, "download stream error", token, None))?;
    stream.start();
    Ok(stream)
}

/// Fetches one byte range `[start, end)` on `group` into a `Vec<u8>`.
/// Rejects responses longer than `end - start`; short-read checks are left to the caller.
pub(crate) fn fetch_stream_range(
    group: &XetDownloadStreamGroup,
    info: XetFileInfo,
    start: u64,
    end: u64,
    token: &str,
) -> Result<Vec<u8>, String> {
    let expected = end - start;
    let mut stream = start_download_stream(group, info, Some(start..end), token)?;

    let mut buf = Vec::with_capacity(expected as usize);
    while let Some(chunk) = stream
        .blocking_next()
        .map_err(|e| format_session_error(&e, "stream read error", token, None))?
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
    token: &str,
    out: &mut Robj,
) -> extendr_api::Result<()> {
    let expected = range
        .as_ref()
        .map(|r| r.end - r.start)
        .unwrap_or(total_size);
    let info = XetFileInfo::new(file_hash.to_string(), total_size);
    let mut stream = start_download_stream(group, info, range, token).map_err(Error::Other)?;

    fill_raw(out, expected, file_hash, || {
        stream
            .blocking_next()
            .map(|chunk| chunk.map(|bytes| bytes.to_vec()))
            .map_err(|e| format_session_error(&e, "stream read error", token, None))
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
        .map_err(|e| format_session_error(&e, "download group error", token, Some(&dest)))?
        .with_endpoint(endpoint)
        .with_token_info(token, u64::MAX)
        .build_blocking()
        .map_err(|e| format_session_error(&e, "build download group error", token, Some(&dest)))?;

    group
        .download_file_to_path_blocking(info, dest.clone())
        .map_err(|e| format_download_error(file_size, &e, "download error", token, &dest))?;

    group
        .finish_blocking()
        .map_err(|e| format_download_error(file_size, &e, "finish error", token, &dest))?;

    Ok(())
}
