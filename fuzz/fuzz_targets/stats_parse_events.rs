#![no_main]

use libfuzzer_sys::fuzz_target;

#[global_allocator]
static A: image_forge_fuzz::guard::Guard = image_forge_fuzz::guard::Guard;

fuzz_target!(|data: &[u8]| image_forge_fuzz::runs::stats_parse_events_run(data));
