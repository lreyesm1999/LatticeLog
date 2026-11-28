//! Versioned C ABI of the native store writer, for hosts that load the engine as a library (it was written for the
//! former .NET SDK's native engine). A batch arrives as latticelog.jsonl text: a header line, the context and
//! schema lines it references, and its records. The store assigns the sequence numbers, so record `seq` values are
//! replaced. Every function catches panics; errors are reported as UTF-8 text in the caller's buffer.
use super::{
    exchange::{CanonicalImport, read_document, read_line},
    store::{Store, StoreOptions},
};
use std::{
    io::{self, Cursor},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    slice,
};

pub struct NativeWriter {
    store: Store,
}

/// Copies `message` (truncated, NUL-terminated) into the caller's buffer.
unsafe fn report(message: &str, buffer: *mut u8, capacity: usize) {
    if buffer.is_null() || capacity == 0 {
        return;
    }
    let bytes = message.as_bytes();
    let mut length = bytes.len().min(capacity - 1);
    while length > 0 && !message.is_char_boundary(length) {
        length -= 1;
    }
    // SAFETY: the caller guarantees `buffer` holds `capacity` writable bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, length);
        *buffer.add(length) = 0;
    }
}

fn guarded<T>(
    error: *mut u8,
    capacity: usize,
    failed: T,
    body: impl FnOnce() -> io::Result<T>,
) -> T {
    match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(value)) => value,
        Ok(Err(e)) => {
            // SAFETY: forwarded from the caller's contract.
            unsafe { report(&e.to_string(), error, capacity) };
            failed
        }
        Err(_) => {
            // SAFETY: forwarded from the caller's contract.
            unsafe { report("the native writer panicked", error, capacity) };
            failed
        }
    }
}

/// Opens (creating when needed) the store at the UTF-8 path. Returns null on failure.
///
/// # Safety
/// `path` must point to `path_len` readable bytes; `error` to `error_capacity` writable bytes (or be null).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn llog_writer_open_v1(
    path: *const u8,
    path_len: usize,
    error: *mut u8,
    error_capacity: usize,
) -> *mut NativeWriter {
    guarded(error, error_capacity, std::ptr::null_mut(), || {
        if path.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "path is null"));
        }
        // SAFETY: the caller guarantees `path_len` readable bytes.
        let bytes = unsafe { slice::from_raw_parts(path, path_len) };
        let text = std::str::from_utf8(bytes)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path is not UTF-8"))?;
        let store = Store::open(Path::new(text), StoreOptions::SERVER)?;
        Ok(Box::into_raw(Box::new(NativeWriter { store })))
    })
}

/// Appends one batch (latticelog.jsonl text). `fsync` non-zero makes it durable before returning. Writes the
/// store's last sequence to `last_sequence` and returns the records written, or -1 on failure.
///
/// # Safety
/// `writer` must come from [`llog_writer_open_v1`] and not be closed; `data` must point to `data_len` readable
/// bytes; `last_sequence` to a writable u64 (or be null); `error` as above. Calls on one writer must not overlap.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn llog_writer_append_v1(
    writer: *mut NativeWriter,
    data: *const u8,
    data_len: usize,
    fsync: i32,
    last_sequence: *mut u64,
    error: *mut u8,
    error_capacity: usize,
) -> i64 {
    guarded(error, error_capacity, -1, || {
        if writer.is_null() || (data.is_null() && data_len != 0) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "null argument"));
        }
        // SAFETY: the caller guarantees a live writer and `data_len` readable bytes.
        let (writer, bytes) = unsafe { (&mut *writer, slice::from_raw_parts(data, data_len)) };
        let mut import = CanonicalImport::default();
        import.unsynced = true;
        let mut input = Cursor::new(bytes);
        let mut line = Vec::new();
        let mut sequence = 0u64;
        while read_line(&mut input, &mut line)? {
            let Some(mut document) = read_document(&line)? else {
                continue;
            };
            if document["type"] == "record" {
                sequence += 1;
                document["seq"] = serde_json::json!(sequence.to_string());
            }
            import.push(&document, true, &mut writer.store)?;
        }
        let written = import.finish(&mut writer.store)?;
        if fsync != 0 {
            writer.store.sync()?;
        }
        if !last_sequence.is_null() {
            // SAFETY: the caller guarantees a writable u64.
            unsafe { *last_sequence = writer.store.last_sequence() };
        }
        Ok(written as i64)
    })
}

/// Makes everything appended so far durable. Returns 0, or -1 on failure.
///
/// # Safety
/// As for [`llog_writer_append_v1`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn llog_writer_sync_v1(
    writer: *mut NativeWriter,
    error: *mut u8,
    error_capacity: usize,
) -> i32 {
    guarded(error, error_capacity, -1, || {
        if writer.is_null() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "null writer"));
        }
        // SAFETY: the caller guarantees a live writer.
        unsafe { &mut *writer }.store.sync()?;
        Ok(0)
    })
}

/// The store's last sequence (0 for an empty store or a null writer).
///
/// # Safety
/// `writer` must come from [`llog_writer_open_v1`] and not be closed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn llog_writer_last_sequence_v1(writer: *const NativeWriter) -> u64 {
    if writer.is_null() {
        return 0;
    }
    // SAFETY: the caller guarantees a live writer.
    unsafe { &*writer }.store.last_sequence()
}

/// Seals the active segment and releases the writer. Returns 0, or -1 when sealing failed (the writer is
/// released either way).
///
/// # Safety
/// `writer` must come from [`llog_writer_open_v1`]; it must not be used afterwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn llog_writer_close_v1(
    writer: *mut NativeWriter,
    error: *mut u8,
    error_capacity: usize,
) -> i32 {
    if writer.is_null() {
        return 0;
    }
    guarded(error, error_capacity, -1, || {
        // SAFETY: the caller hands over ownership of a live writer.
        let mut writer = unsafe { Box::from_raw(writer) };
        writer.store.finish()?;
        Ok(0)
    })
}
