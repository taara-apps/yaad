//! Asks little of the computer: background work only gets what nobody else
//! wants, and memory goes back when it isn't needed.

use std::sync::{Condvar, Mutex};

/// True while the system saves power.
static REST: Mutex<bool> = Mutex::new(false);
static WAKE: Condvar = Condvar::new();

/// Before any other thread starts.
pub fn start() {
    // Threads share two pools of memory instead of one each, and anything the
    // size of a picture goes back to the system when it's dropped.
    // SAFETY: plain settings of the allocator, on the only thread.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
}

/// This thread, and the programs it starts, work only when the processor and
/// the disk have nothing better to do. It's fine when the system says no.
pub fn background() {
    const IDLE: libc::c_int = 3 << 13;
    const THIS_THREAD: libc::c_int = 1;
    // SAFETY: the calls change how this thread is scheduled and nothing else.
    // The parameter outlives the call.
    unsafe {
        let p: libc::sched_param = std::mem::zeroed();
        libc::sched_setscheduler(0, libc::SCHED_IDLE, &p);
        libc::syscall(libc::SYS_ioprio_set, THIS_THREAD, 0, IDLE);
    }
}

/// Hand memory that isn't used back to the system.
pub fn give_back() {
    // SAFETY: only touches memory that nobody uses.
    unsafe { libc::malloc_trim(0) };
}

pub fn rest(on: bool) {
    *REST.lock().expect("rest") = on;
    WAKE.notify_all();
}

pub fn resting() -> bool {
    *REST.lock().expect("rest")
}

/// Wait while the system saves power.
pub fn wait() {
    drop(WAKE.wait_while(REST.lock().expect("rest"), |r| *r));
}
