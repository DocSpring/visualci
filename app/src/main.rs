//! The app's binary. Its memory comes from jemalloc, not glibc's malloc: glibc kept the pages a burst of image work
//! freed, so a web pod's memory rose with each burst and never fell (the OOM of 9 Dec 2026). jemalloc's background
//! thread hands freed pages back to the system about a second after they're freed.

use std::process::ExitCode;

#[cfg(not(target_env = "msvc"))]
#[global_allocator]
static ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

/// jemalloc's settings, read when it starts: its background thread (the crate's `background_threads` feature) purges
/// pages freed a second ago, dirty and muzzy. A C string, as jemalloc reads it; tests/memory.rs has the same.
#[cfg(not(target_env = "msvc"))]
#[allow(non_upper_case_globals)]
#[unsafe(export_name = "_rjem_malloc_conf")]
pub static malloc_conf: Option<&'static std::ffi::c_char> =
    Some(unsafe { &*c"dirty_decay_ms:1000,muzzy_decay_ms:1000".as_ptr() });

fn main() -> ExitCode {
    app::configure().run()
}
