#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| llog_scan::server::fuzz::segment(data));
