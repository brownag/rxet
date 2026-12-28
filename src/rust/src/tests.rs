use crate::registry::Registry;
use crate::reader::{RangeSource, WindowedReader, READ_ALIGN_BYTES, READ_CACHE_BYTES, READ_WINDOW_MAX, READ_WINDOW_MIN};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::thread;
use std::time::Duration;

#[test]
fn active_upload_survives_concurrent_client_close() {
    use crate::{
        acquire_client, build_upload_commit, rxet_close_client, XetClient, CLIENTS,
    };
    use std::net::{TcpListener, TcpStream};
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;
    use xet::xet_session::{Sha256Policy, XetSessionBuilder};

    let Some(binary) = std::env::var_os("RXET_LOCAL_CAS_SERVER") else {
        eprintln!("Skipping upload lifecycle integration: RXET_LOCAL_CAS_SERVER is unset");
        return;
    };

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drop(listener);
    let mut server = Server(
        Command::new(binary)
            .args(["--in-memory", "--host", "127.0.0.1", "--port"])
            .arg(addr.port().to_string())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while TcpStream::connect(addr).is_err() {
        assert!(server.0.try_wait().unwrap().is_none(), "local CAS exited");
        assert!(Instant::now() < deadline, "local CAS did not start");
        thread::sleep(Duration::from_millis(20));
    }

    let id = uuid::Uuid::new_v4();
    let handle = id.to_string();
    CLIENTS
        .insert(
            handle.clone(),
            XetClient {
                session: XetSessionBuilder::new().build().unwrap(),
                endpoint: format!("http://{addr}"),
                token: "local-test-token".to_string(),
            },
        )
        .unwrap();
    let client = acquire_client(&handle).unwrap();
    let commit = build_upload_commit(&client).unwrap();
    let upload = commit
        .upload_stream_blocking(Some("close-during-upload".to_string()), Sha256Policy::Skip)
        .unwrap();

    // Feed enough distinct data to upload a xorb without finishing the stream.
    let mut state = id.as_u128() as u32 | 1;
    let mut written = 0;
    for _ in 0..80 {
        let block: Vec<u8> = (0..1024 * 1024)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect();
        written += block.len() as u64;
        upload.write_blocking(block).unwrap();
        if commit.progress().total_transfer_bytes_completed > 0 {
            break;
        }
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while commit.progress().total_transfer_bytes_completed == 0 {
        assert!(Instant::now() < deadline, "upload never transferred a xorb");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(upload.try_finish().is_none());

    let closing_handle = handle.clone();
    assert!(thread::spawn(move || rxet_close_client(&closing_handle).is_ok())
        .join()
        .unwrap());
    assert!(acquire_client(&handle).is_err());
    upload.write_blocking(vec![42]).unwrap();
    let metadata = upload.finish_blocking().unwrap();
    assert_eq!(metadata.xet_info.file_size, Some(written + 1));
    assert_eq!(commit.commit_blocking().unwrap().uploads.len(), 1);
}

#[test]
fn acquire_returns_clone_and_releases_lock() {
    let reg: Arc<Registry<u32>> = Arc::new(Registry::new());
    reg.insert("k".to_string(), 7).unwrap();

    let held = reg.acquire("k").unwrap().expect("key should exist");
    assert_eq!(*held, 7);

    // Hold an Arc clone in another thread while removing the entry.
    // If the registry lock were still held by acquire, remove would block.
    let (done_tx, done_rx) = mpsc::channel();
    let reg2 = Arc::clone(&reg);
    let held2 = Arc::clone(&held);
    let worker = thread::spawn(move || {
        let removed = reg2.remove("k").unwrap();
        done_tx.send(removed.map(|a| *a)).unwrap();
        drop(held2);
    });

    let removed = done_rx
        .recv_timeout(Duration::from_secs(1))
        .expect("remove must not block on the registry lock");
    assert_eq!(removed, Some(7));
    worker.join().unwrap();
    assert_eq!(*held, 7);
}

#[test]
fn acquire_unknown_key_is_none() {
    let reg: Registry<u32> = Registry::new();
    assert!(reg.acquire("missing").unwrap().is_none());
}

#[test]
fn remove_twice_second_is_none() {
    let reg: Registry<u32> = Registry::new();
    reg.insert("k".to_string(), 1).unwrap();
    assert!(reg.remove("k").unwrap().is_some());
    assert!(reg.remove("k").unwrap().is_none());
}

#[test]
fn insert_then_remove_then_acquire_none() {
    let reg: Registry<u32> = Registry::new();
    reg.insert("k".to_string(), 1).unwrap();
    assert!(reg.remove("k").unwrap().is_some());
    assert!(reg.acquire("k").unwrap().is_none());
}

#[test]
fn size_mismatch_message_names_both_sizes() {
    let raw = "Internal error: File size mismatch: expected 65537 bytes but downloaded 65536 bytes";
    assert_eq!(
        crate::transfer::size_mismatch_message(65537, raw).as_deref(),
        Some("downloaded size does not match file_size: expected 65537 bytes, got 65536 bytes")
    );
}

#[test]
fn size_mismatch_message_ignores_other_errors() {
    assert!(crate::transfer::size_mismatch_message(10, "Internal error: something else").is_none());
}

#[test]
fn size_mismatch_message_unparseable_count_is_none() {
    assert!(crate::transfer::size_mismatch_message(10, "File size mismatch: expected 10 bytes but downloaded many bytes").is_none());
}

#[test]
fn size_mismatch_message_maps_debug_panic_form() {
    let raw = "task 245 panicked with message \"assertion `left == right` failed\n  left: 65537\n right: 65536\"";
    assert_eq!(
        crate::transfer::size_mismatch_message(65537, raw).as_deref(),
        Some("downloaded size does not match file_size: expected 65537 bytes, got 65536 bytes")
    );
}

#[test]
fn size_mismatch_message_debug_panic_swapped_operands() {
    let raw = "task 9 panicked with message \"assertion `left == right` failed\n  left: 65536\n right: 65537\"";
    assert_eq!(
        crate::transfer::size_mismatch_message(65537, raw).as_deref(),
        Some("downloaded size does not match file_size: expected 65537 bytes, got 65536 bytes")
    );
}

#[test]
fn size_mismatch_message_debug_panic_neither_operand_is_expected_is_none() {
    let raw = "task 9 panicked with message \"assertion `left == right` failed\n  left: 65536\n right: 0\"";
    assert!(crate::transfer::size_mismatch_message(65537, raw).is_none());
}

#[test]
fn size_mismatch_message_other_panic_is_none() {
    let raw = "task 9 panicked with message \"index out of bounds: the len is 3\"";
    assert!(crate::transfer::size_mismatch_message(65537, raw).is_none());
}

#[test]
fn copy_chunks_fills_multiple_chunks_in_order() {
    let mut chunks = vec![vec![1u8, 2], vec![3, 4, 5]].into_iter().map(Some);
    let mut out = vec![0u8; 5];
    crate::transfer::copy_chunks(
        out.len(),
        5,
        "abc123",
        || Ok(chunks.next().flatten()),
        |offset, chunk| {
            out[offset..offset + chunk.len()].copy_from_slice(chunk);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(out, vec![1, 2, 3, 4, 5]);
}

#[test]
fn copy_chunks_zero_bytes_handles_empty_and_none_without_write() {
    let mut writes = 0usize;
    crate::transfer::copy_chunks(
        0,
        0,
        "abc123",
        || Ok(None),
        |_, _| {
            writes += 1;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(writes, 0);

    let mut chunks = vec![vec![]].into_iter().map(Some);
    crate::transfer::copy_chunks(
        0,
        0,
        "abc123",
        || Ok(chunks.next().flatten()),
        |_, _| {
            writes += 1;
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(writes, 1);
}

#[test]
fn copy_chunks_rejects_overflow_before_write() {
    let mut chunks = vec![vec![1u8, 2], vec![3, 4]].into_iter().map(Some);
    let mut writes = Vec::new();
    let err = crate::transfer::copy_chunks(
        3,
        3,
        "hash-over",
        || Ok(chunks.next().flatten()),
        |offset, chunk| {
            writes.push((offset, chunk.len()));
            Ok(())
        },
    )
    .unwrap_err();
    assert_eq!(err, "stream returned more than 3 bytes for hash hash-over");
    assert_eq!(writes, vec![(0, 2)]);
}

#[test]
fn copy_chunks_rejects_short_read() {
    let mut chunks = vec![vec![1u8, 2]].into_iter().map(Some);
    let mut out = [0u8; 4];
    let err = crate::transfer::copy_chunks(
        out.len(),
        4,
        "hash-short",
        || Ok(chunks.next().flatten()),
        |offset, chunk| {
            out[offset..offset + chunk.len()].copy_from_slice(chunk);
            Ok(())
        },
    )
    .unwrap_err();
    assert_eq!(err, "stream returned 2 bytes, expected 4 for hash hash-short");
}

#[test]
fn copy_chunks_propagates_next_and_write_errors() {
    let err = crate::transfer::copy_chunks(
        4,
        4,
        "h",
        || Err("stream read error: boom".to_string()),
        |_, _| Ok(()),
    )
    .unwrap_err();
    assert_eq!(err, "stream read error: boom");

    let mut chunks = vec![vec![1u8]].into_iter().map(Some);
    let err = crate::transfer::copy_chunks(
        4,
        4,
        "h",
        || Ok(chunks.next().flatten()),
        |_, _| Err("could not write to the allocated raw vector".to_string()),
    )
    .unwrap_err();
    assert_eq!(err, "could not write to the allocated raw vector");
}

#[test]
fn build_config_none_leaves_defaults() {
    let base = xet::xet_session::XetConfig::new();
    let cfg = crate::build_config(None, None, false).unwrap();
    assert_eq!(cfg.chunk_cache.size_bytes, base.chunk_cache.size_bytes);
    assert_eq!(cfg.client.read_timeout, base.client.read_timeout);
}

#[test]
fn build_config_zero_cache_sets_zero() {
    let cfg = crate::build_config(None, Some(0.0), false).unwrap();
    assert_eq!(cfg.chunk_cache.size_bytes, 0);
}

#[test]
fn build_config_timeout_sets_read_timeout() {
    let cfg = crate::build_config(Some(45.0), None, false).unwrap();
    assert_eq!(cfg.client.read_timeout, Duration::from_secs(45));
}

#[test]
fn build_config_high_perf_changes_concurrency() {
    let base = xet::xet_session::XetConfig::new();
    let cfg = crate::build_config(None, None, true).unwrap();
    assert_eq!(cfg.data.max_concurrent_file_ingestion, 100);
    assert_ne!(
        cfg.data.max_concurrent_file_ingestion,
        base.data.max_concurrent_file_ingestion
    );
    assert_eq!(cfg.client.ac_max_download_concurrency, 124);
    assert_eq!(cfg.chunk_cache.size_bytes, base.chunk_cache.size_bytes);
}

#[test]
fn build_config_rejects_bad_numbers() {
    assert!(crate::build_config(Some(-1.0), None, false).is_err());
    assert!(crate::build_config(None, Some(1.5), false).is_err());
    assert!(crate::build_config(None, Some(f64::NAN), false).is_err());
    assert!(crate::build_config(Some(18446744073709551616.0), None, false).is_err());
}

#[test]
fn whole_bytes_accepts_whole_numbers() {
    assert_eq!(crate::whole_bytes("f", 0.0).unwrap(), 0);
    assert_eq!(crate::whole_bytes("f", 42.0).unwrap(), 42);
}

#[test]
fn whole_bytes_rejects_bad_values_with_field_message() {
    for v in [-1.0, 1.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 18446744073709551616.0] {
        let e = crate::whole_bytes("file_size", v).unwrap_err().to_string();
        assert!(e.contains("file_size must be a finite non-negative whole number"), "{e}");
    }
}

const MIB: u64 = 1024 * 1024;

/// What `MemorySource::fetch` returns relative to the requested range.
enum Mode {
    Exact,
    Short,
    Long,
    Fail(String),
}

/// In-memory `RangeSource` that generates bytes on demand and logs each fetch.
struct MemorySource {
    size: u64,
    log: Mutex<Vec<(u64, u64)>>,
    mode: Mode,
}

/// Content of the test file at byte offset `i`.
fn byte(i: u64) -> u8 {
    (i % 251) as u8
}

impl RangeSource for MemorySource {
    fn fetch(&self, start: u64, end: u64) -> Result<Vec<u8>, String> {
        assert!(end <= self.size, "fetch past end of source");
        self.log.lock().unwrap().push((start, end));
        match &self.mode {
            Mode::Fail(msg) => Err(msg.clone()),
            Mode::Exact => Ok((start..end).map(byte).collect()),
            Mode::Short => {
                let mut data: Vec<u8> = (start..end).map(byte).collect();
                data.pop();
                Ok(data)
            }
            Mode::Long => {
                let mut data: Vec<u8> = (start..end).map(byte).collect();
                data.push(byte(end));
                Ok(data)
            }
        }
    }
}

#[test]
fn reader_first_read_fetches_base_window() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    let out = reader.read_at(0, 10).unwrap();
    assert_eq!(out, (0..10).map(byte).collect::<Vec<u8>>());
    assert_eq!(*reader.source().log.lock().unwrap(), vec![(0, size / 32)]);
}

#[test]
fn reader_second_read_in_window_is_hit() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    reader.read_at(0, 10).unwrap();
    let out = reader.read_at(100, 10).unwrap();
    assert_eq!(out, (100..110).map(byte).collect::<Vec<u8>>());
    assert_eq!(reader.source().log.lock().unwrap().len(), 1);
}

#[test]
fn reader_sequential_reads_double_readahead() {
    let size = 256 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    assert_eq!(size / 32, 8 * MIB);
    reader.read_at(0, 10).unwrap();
    reader.read_at(8 * MIB, 10).unwrap();
    reader.read_at(24 * MIB, 10).unwrap();
    assert_eq!(
        *reader.source().log.lock().unwrap(),
        vec![(0, 8 * MIB), (8 * MIB, 24 * MIB), (24 * MIB, 40 * MIB)]
    );
}

#[test]
fn reader_backward_seek_resets_readahead() {
    let size = 256 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    reader.read_at(0, 10).unwrap();
    reader.read_at(8 * MIB, 10).unwrap();
    reader.read_at(24 * MIB, 10).unwrap();
    // Spans windows (0, 8M) and (8M, 24M): a miss, outside the newest window.
    let out = reader.read_at(7 * MIB, 2 * MIB).unwrap();
    assert_eq!(out, (7 * MIB..9 * MIB).map(byte).collect::<Vec<u8>>());
    // Sequential again after the reset; reaches past 24 MiB.
    let out = reader.read_at(15 * MIB, 10 * MIB).unwrap();
    assert_eq!(out, (15 * MIB..25 * MIB).map(byte).collect::<Vec<u8>>());
    assert_eq!(
        *reader.source().log.lock().unwrap(),
        vec![
            (0, 8 * MIB),
            (8 * MIB, 24 * MIB),
            (24 * MIB, 40 * MIB),
            (7 * MIB, 15 * MIB),
            (15 * MIB, 31 * MIB),
        ]
    );
}

#[test]
fn reader_aligns_window_start_to_64_kib() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    let out = reader.read_at(70_000, 10).unwrap();
    assert_eq!(out, (70_000..70_010).map(byte).collect::<Vec<u8>>());
    // Start aligns down to READ_ALIGN_BYTES; end is offset + base readahead.
    assert_eq!(70_000 % READ_ALIGN_BYTES, 4_464);
    assert_eq!(
        *reader.source().log.lock().unwrap(),
        vec![(65_536, 70_000 + size / 32)]
    );
}

#[test]
fn reader_clamps_base_window_to_file_size() {
    let size = 100_000;
    assert!(size / 32 < READ_WINDOW_MIN);
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    let out = reader.read_at(0, 10).unwrap();
    assert_eq!(out, (0..10).map(byte).collect::<Vec<u8>>());
    assert_eq!(*reader.source().log.lock().unwrap(), vec![(0, size)]);
}

#[test]
fn reader_large_read_fetches_exact_range() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    let out = reader.read_at(0, 20 * MIB).unwrap();
    assert_eq!(out.len() as u64, 20 * MIB);
    assert_eq!(out, (0..20 * MIB).map(byte).collect::<Vec<u8>>());
    assert_eq!(*reader.source().log.lock().unwrap(), vec![(0, 20 * MIB)]);
}

#[test]
fn reader_overrun_errors_without_fetch() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    let err = reader.read_at(size - 5, 10).unwrap_err();
    assert!(err.contains("runs past the end"), "unexpected error: {err}");
    assert!(reader.source().log.lock().unwrap().is_empty());
}

#[test]
fn reader_zero_length_is_empty_without_fetch() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    assert!(reader.read_at(0, 0).unwrap().is_empty());
    assert!(reader.source().log.lock().unwrap().is_empty());
}

#[test]
fn reader_eviction_drops_oldest_window() {
    let size = 1024 * MIB;
    let reader = WindowedReader::new(
        MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
        size,
    );
    assert_eq!(size / 32, 32 * MIB);
    assert_eq!(READ_WINDOW_MAX, 16 * MIB);
    // Four 16 MiB windows fit exactly; the fifth pushes past the cap.
    assert!(4 * READ_WINDOW_MAX as usize <= READ_CACHE_BYTES);
    assert!(5 * READ_WINDOW_MAX as usize > READ_CACHE_BYTES);
    for offset in [0, 100 * MIB, 200 * MIB, 300 * MIB, 400 * MIB] {
        reader.read_at(offset, 10).unwrap();
    }
    assert_eq!(reader.source().log.lock().unwrap().len(), 5);
    // Window at 0 was evicted, so re-reading it fetches again.
    let out = reader.read_at(0, 10).unwrap();
    assert_eq!(out, (0..10).map(byte).collect::<Vec<u8>>());
    assert_eq!(
        *reader.source().log.lock().unwrap(),
        vec![
            (0, 16 * MIB),
            (100 * MIB, 116 * MIB),
            (200 * MIB, 216 * MIB),
            (300 * MIB, 316 * MIB),
            (400 * MIB, 416 * MIB),
            (0, 16 * MIB),
        ]
    );
    // Window at 400 MiB is still cached, so no fetch.
    reader.read_at(400 * MIB, 10).unwrap();
    assert_eq!(reader.source().log.lock().unwrap().len(), 6);
}

#[test]
fn reader_wrong_length_fetch_errors() {
    let size = 100 * MIB;
    for mode in [Mode::Short, Mode::Long] {
        let reader = WindowedReader::new(
            MemorySource { size, log: Mutex::new(Vec::new()), mode },
            size,
        );
        let err = reader.read_at(0, 10).unwrap_err();
        assert!(err.contains("expected"), "unexpected error: {err}");
    }
}

#[test]
fn reader_source_error_is_propagated() {
    let size = 100 * MIB;
    let reader = WindowedReader::new(
        MemorySource {
            size,
            log: Mutex::new(Vec::new()),
            mode: Mode::Fail("boom".to_string()),
        },
        size,
    );
    assert_eq!(reader.read_at(0, 10).unwrap_err(), "boom");
}

#[test]
fn reader_reports_size_it_was_built_with() {
    for size in [12345u64, 0] {
        let reader = WindowedReader::new(
            MemorySource { size, log: Mutex::new(Vec::new()), mode: Mode::Exact },
            size,
        );
        assert_eq!(reader.file_size(), size);
    }
}

#[test]
fn reader_is_open_false_for_unknown_id() {
    assert!(!crate::rxet_reader_is_open("no-such-id"));
}

#[test]
fn memory_reader_reads_bytes_at_offsets() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i % 251) as u8).collect();
    let src: Box<dyn RangeSource + Send + Sync> =
        Box::new(crate::reader::BytesSource { bytes: data.clone() });
    let reader = WindowedReader::new(src, 1000);
    assert_eq!(reader.read_at(0, 5).unwrap(), data[0..5].to_vec());
    assert_eq!(reader.read_at(500, 100).unwrap(), data[500..600].to_vec());
}

#[test]
fn memory_source_finish_is_noop() {
    let src = crate::reader::BytesSource { bytes: vec![1, 2, 3] };
    assert!(src.finish().is_ok());
}

#[test]
fn reader_finish_serializes_with_in_flight_read() {
    struct BlockingSource {
        barrier: Arc<Barrier>,
        fetch_done: Arc<AtomicBool>,
        finished: Arc<AtomicBool>,
    }

    impl RangeSource for BlockingSource {
        fn fetch(&self, start: u64, end: u64) -> Result<Vec<u8>, String> {
            self.barrier.wait();
            thread::sleep(Duration::from_millis(50));
            assert!(
                !self.finished.load(Ordering::SeqCst),
                "finish must not execute while fetch is running"
            );
            self.fetch_done.store(true, Ordering::SeqCst);
            Ok(vec![0; (end - start) as usize])
        }

        fn finish(&self) -> Result<(), String> {
            assert!(
                self.fetch_done.load(Ordering::SeqCst),
                "fetch must return before finish executes"
            );
            self.finished.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    let barrier = Arc::new(Barrier::new(2));
    let fetch_done = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicBool::new(false));

    let src = BlockingSource {
        barrier: Arc::clone(&barrier),
        fetch_done: Arc::clone(&fetch_done),
        finished: Arc::clone(&finished),
    };

    let size = 100 * MIB;
    let reader = Arc::new(WindowedReader::new(src, size));
    let reader_clone = Arc::clone(&reader);

    let worker = thread::spawn(move || {
        reader_clone.read_at(0, 10).unwrap();
    });

    barrier.wait();
    reader.finish().unwrap();
    assert!(finished.load(Ordering::SeqCst));
    worker.join().unwrap();
}

#[test]
fn relative_destination_redaction_preserves_error_words() {
    use std::path::Path;

    let text = "HTTP status mismatch at a/out.bin under a (available)";
    let (_, sanitized) = crate::transfer::strip_dest_path(text, Path::new("a/out.bin"));
    assert_eq!(sanitized, "HTTP status mismatch at <path> under <path> (available)");
}

#[cfg(any(unix, windows))]
#[test]
fn disk_write_error_enriches_errno_and_strips_dest_path() {
    use std::path::Path;
    use xet::xet_session::SessionError;

    let dest = Path::new("/tmp/rxet-secret-dir/.payload.bin-123.part");
    #[cfg(unix)]
    let cases = [
        (
            "File reconstruction error: IO Error: No space left on device (os error 28) at /tmp/rxet-secret-dir/.payload.bin-123.part",
            "ENOSPC",
            "StorageFull",
            "os error 28",
        ),
        (
            "File reconstruction error: IO Error: Permission denied (os error 13) in /tmp/rxet-secret-dir",
            "EACCES",
            "PermissionDenied",
            "os error 13",
        ),
        (
            "File reconstruction error: IO Error: Read-only file system (os error 30) at /tmp/rxet-secret-dir/.payload.bin-123.part",
            "EROFS",
            "ReadOnlyFilesystem",
            "os error 30",
        ),
    ];
    #[cfg(windows)]
    let cases = [
        (
            "File reconstruction error: IO Error: Disk full (os error 112) at /tmp/rxet-secret-dir/.payload.bin-123.part",
            "ERROR_DISK_FULL",
            "StorageFull",
            "os error 112",
        ),
        (
            "File reconstruction error: IO Error: Access denied (os error 5) in /tmp/rxet-secret-dir",
            "ERROR_ACCESS_DENIED",
            "PermissionDenied",
            "os error 5",
        ),
    ];

    for (raw, errno, kind, code) in cases {
        let err = SessionError::from(std::io::Error::other(raw));
        let formatted = crate::transfer::format_session_error(&err, "finish error", "tok-secret", Some(dest));
        assert!(formatted.contains("disk write failed"), "{formatted}");
        assert!(formatted.contains(errno), "expected {errno} in {formatted}");
        assert!(formatted.contains(kind), "expected {kind} in {formatted}");
        assert!(formatted.contains(code), "expected {code} in {formatted}");
        assert!(!formatted.contains("/tmp/rxet-secret-dir"), "{formatted}");
        assert!(!formatted.contains(".payload.bin-123.part"), "{formatted}");
    }

    let code = if cfg!(windows) { 5 } else { 13 };
    let err = SessionError::from(std::io::Error::from_raw_os_error(code));
    let path = format!("{code}/out.part");
    let formatted =
        crate::transfer::format_session_error(&err, "finish error", "", Some(Path::new(&path)));
    assert!(formatted.contains(&format!("os error {code}")), "{formatted}");

    let wz = SessionError::from(std::io::Error::new(
        std::io::ErrorKind::WriteZero,
        "write_vectored returned 0 with non-empty buffers",
    ));
    let formatted = crate::transfer::format_session_error(&wz, "finish error", "", Some(dest));
    assert!(formatted.contains("disk write failed (WriteZero)"), "{formatted}");
}

#[test]
fn network_os_error_without_dest_is_not_labeled_disk_write() {
    use xet::xet_session::SessionError;

    let err = SessionError::from(std::io::Error::other("Connection refused (os error 111)"));
    let formatted = crate::transfer::format_session_error(&err, "stream read error", "tok", None);
    assert!(!formatted.contains("disk write failed"), "{formatted}");
    assert!(formatted.contains("Connection refused (os error 111)"), "{formatted}");
}

#[test]
fn extract_http_status_matches_only_http_forms() {
    assert_eq!(
        crate::transfer::extract_http_status("Request error: HTTP status client error (401 Unauthorized)"),
        Some(401)
    );
    assert_eq!(
        crate::transfer::extract_http_status("HTTP status server error (503 Service Unavailable)"),
        Some(503)
    );
    assert_eq!(
        crate::transfer::extract_http_status("HTTP/1.1 429 Too Many Requests"),
        Some(429)
    );
    assert_eq!(
        crate::transfer::extract_http_status("HTTP 502 Bad Gateway"),
        Some(502)
    );
    assert_eq!(
        crate::transfer::extract_http_status("unexpected status code 403"),
        Some(403)
    );
    assert_eq!(
        crate::transfer::extract_http_status("expected 500 bytes, got 404"),
        None
    );
    assert_eq!(
        crate::transfer::extract_http_status("domain: http://127.0.0.1:50012/xorb/term"),
        None
    );
    assert_eq!(
        crate::transfer::extract_http_status("os error 404"),
        None
    );
    assert_eq!(
        crate::transfer::extract_http_status("status 4010"),
        None
    );
}

#[test]
fn http_status_retry_hints_and_token_redaction() {
    use std::path::Path;
    use xet::xet_session::SessionError;

    let tok = "rxet-secret-bearer-999";
    let dest = Path::new("/tmp/rxet-http-dir/.out.part");
    let cases = [
        ("Request error: HTTP status client error (401 Unauthorized) tok=rxet-secret-bearer-999", "HTTP 401", "not retryable with current token"),
        ("Request error: HTTP status client error (403 Forbidden)", "HTTP 403", "not retryable: access forbidden"),
        ("Request error: HTTP status client error (404 Not Found)", "HTTP 404", "not retryable: resource not found"),
        ("Request error: HTTP status client error (416 Range Not Satisfiable)", "HTTP 416", "not retryable: range not satisfiable"),
        ("Request error: HTTP status client error (429 Too Many Requests)", "HTTP 429", "retryable: rate limited"),
        ("Request error: HTTP status server error (500 Internal Server Error)", "HTTP 500", "retryable: transient server error"),
        ("Request error: HTTP status server error (501 Not Implemented)", "HTTP 501", "not retryable: server does not implement"),
        ("Request error: HTTP status server error (503 Service Unavailable)", "HTTP 503", "retryable: transient server error"),
        ("Request error: HTTP status client error (408 Request Timeout)", "HTTP 408", "retryable: request timed out"),
    ];

    for (raw, status_tag, hint) in cases {
        let err = SessionError::other(raw);
        let formatted = crate::transfer::format_session_error(&err, "finish error", tok, Some(dest));
        assert!(formatted.contains(status_tag), "expected {status_tag} in {formatted}");
        assert!(formatted.contains(hint), "expected {hint} in {formatted}");
        assert!(!formatted.contains(tok), "token leaked in {formatted}");
    }

    let err = SessionError::other("HTTP status client error (401 Unauthorized) at 401/out.part");
    let formatted =
        crate::transfer::format_session_error(&err, "finish error", tok, Some(Path::new("401/out.part")));
    assert!(formatted.contains("HTTP 401; not retryable with current token"), "{formatted}");
    assert!(!formatted.contains("401/out.part"), "{formatted}");

    let err = SessionError::other("network reset at tmp/status 503/out.part");
    let formatted = crate::transfer::format_session_error(
        &err, "finish error", tok, Some(Path::new("tmp/status 503/out.part")),
    );
    assert!(!formatted.contains("HTTP 503"), "{formatted}");
    assert!(!formatted.contains("status 503"), "{formatted}");

    assert!(crate::transfer::redact_token("Bearer rxet-secret-bearer-999", tok).contains("[REDACTED]"));
    assert_eq!(crate::transfer::redact_token("unchanged", ""), "unchanged");

    let mismatch = SessionError::other(
        "File size mismatch: expected 65537 bytes but downloaded 65536 bytes tok=rxet-secret-bearer-999",
    );
    assert_eq!(
        crate::transfer::format_download_error(65537, &mismatch, "finish error", tok, dest),
        "downloaded size does not match file_size: expected 65537 bytes, got 65536 bytes"
    );

    let err_with_token = SessionError::other("HTTP status client error (401 Unauthorized) rxet-secret-bearer-999");
    let out = crate::transfer::format_download_error(100, &err_with_token, "finish error", tok, dest);
    assert!(out.contains("HTTP 401"), "{out}");
    assert!(!out.contains(tok), "{out}");
    assert!(out.contains("[REDACTED]"), "{out}");

    let reset = SessionError::other("network reset");
    assert_eq!(
        crate::transfer::format_download_error(100, &reset, "download error", tok, dest),
        format!("download error: {reset}")
    );
}

#[test]
fn http_retry_hint_uses_error_variants_without_numeric_status() {
    use xet::xet_session::SessionError;

    // `SessionError` is `#[non_exhaustive]` and variants are constructed via `From` impls here.
    let timeout = SessionError::from(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"));
    assert!(crate::transfer::http_retry_hint(None, &timeout).is_none());
    assert_eq!(
        crate::transfer::http_retry_hint(Some(429), &SessionError::other("busy")),
        Some((Some(429), "retryable: rate limited; back off before retrying"))
    );
    assert_eq!(
        crate::transfer::http_retry_hint(Some(400), &SessionError::other("bad request")),
        Some((Some(400), "not retryable: client error"))
    );
}
