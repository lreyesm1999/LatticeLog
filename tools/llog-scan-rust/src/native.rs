//! Versioned C ABI used by the experimental server projector.

use crate::{
    Filter, MAX_PAYLOAD, Result, invalid,
    records::{Bytes, Location, locate},
};
use std::{panic::catch_unwind, slice};

#[repr(C)]
#[derive(Clone, Copy)]
struct Selection {
    since: i64,
    until: i64,
    cursor: u64,
    flags: u32, // bit 0: descending, bit 1: cursor present
    min_level: u32,
    max_level: u32,
    capacity: u32,
}

/// The caller owns all memory. Buffers must be valid for the call, correctly aligned,
/// and non-overlapping with the output. Return the total matches or -1 on failure.
#[unsafe(no_mangle)]
unsafe extern "C" fn llog_project_block_v1(
    data: *const u8,
    data_len: usize,
    schema: *const u8,
    schema_len: usize,
    contexts: u32,
    codec: u32,
    count: u32,
    selection: *const Selection,
    output: *mut Location,
) -> i32 {
    catch_unwind(|| {
        if data.is_null()
            || selection.is_null()
            || data_len > MAX_PAYLOAD
            || schema_len > MAX_PAYLOAD
            || (schema_len != 0 && schema.is_null())
            || codec > 2
            || count > 1_000_000
        {
            return -1;
        }
        let selection = unsafe { *selection };
        if selection.flags > 3
            || selection.min_level > 24
            || selection.max_level > 24
            || selection.capacity > 10_000
            || (selection.capacity != 0 && output.is_null())
        {
            return -1;
        }
        let data = unsafe { slice::from_raw_parts(data, data_len) };
        let schema = if schema_len == 0 {
            &[]
        } else {
            unsafe { slice::from_raw_parts(schema, schema_len) }
        };
        let output = if selection.capacity == 0 {
            &mut []
        } else {
            unsafe { slice::from_raw_parts_mut(output, selection.capacity as usize) }
        };
        select(
            data,
            codec as u8,
            count,
            schema,
            contexts as usize,
            selection,
            output,
        )
        .unwrap_or(-1)
    })
    .unwrap_or(-1)
}

fn select(
    data: &[u8],
    codec: u8,
    records: u32,
    schema: &[u8],
    contexts: usize,
    selection: Selection,
    output: &mut [Location],
) -> Result<i32> {
    let mut bytes = Bytes(schema);
    let mut schemas = Vec::new();
    while !bytes.0.is_empty() {
        let len = u16::from_le_bytes(bytes.take(2)?.try_into().unwrap()) as usize;
        if len > 4096 {
            return Err(invalid("invalid projected schema length"));
        }
        schemas.push(bytes.take(len)?);
    }
    let mut found = 0;
    let descending = selection.flags & 1 != 0;
    let has_cursor = selection.flags & 2 != 0;
    let filter = Filter {
        min_severity: selection.min_level as u8,
        since: Some(selection.since),
        until: Some(selection.until),
    };
    locate(
        data,
        codec,
        records,
        (&schemas, contexts),
        filter,
        |event, row| {
            if u32::from(event.severity) > selection.max_level
                || (has_cursor
                    && if descending {
                        event.sequence >= selection.cursor
                    } else {
                        event.sequence <= selection.cursor
                    })
            {
                return;
            }
            if !output.is_empty() && (descending || found < output.len()) {
                output[found % output.len()] = row;
            }
            found += 1;
        },
    )?;
    if descending && !output.is_empty() && found > output.len() {
        // Preserve the block's file order for the managed engine, which reverses it once.
        output.rotate_left(found % output.len());
    }
    Ok(found as i32)
}
