//! What reading one file may cost. A grammar can loop for ever on fifteen bytes
//! (`<e<E/z>{[:o]:}` and one more, in TSX), or keep every reading of a list of
//! `<`; so work is counted, not timed: the same file always stops at the same
//! place, on any machine.
//!
//! Counting misses what a step costs: asking a node of a list of 60,000 for its
//! parent reads the list. So a file also has [`TIME`], of this thread's own CPU:
//! ten times the slowest real file, a limit that only made-up files meet.
use crate::ts;
use rustix::time::{clock_gettime, ClockId};
use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Once;
use std::time::Duration;

/// Steps every file may take, and steps more for each of its bytes. Four times
/// what the most demanding of 26,000 files takes (0.44 a byte).
const LEAST: u64 = 50_000;
const EACH: u64 = 2;

/// Memory the parser may hold for a file, and more for each of its bytes: a list
/// of `A<` in C takes gigabytes before its steps run out.
const ROOM: usize = 64 << 20;
const ROOM_EACH: usize = 100;

const TIME: Duration = Duration::from_secs(5);

/// What ran out: 1 is the time, 2 the steps, 3 the room.
const BY_TIME: u8 = 1;
const BY_STEPS: u8 = 2;
const BY_ROOM: u8 = 3;

thread_local! {
    static LEFT: Cell<u64> = const { Cell::new(u64::MAX) };
    static UNTIL: Cell<Duration> = const { Cell::new(Duration::MAX) };
    static CALLS: Cell<u32> = const { Cell::new(0) };
    /// Bytes tree-sitter took on this thread and did not give back.
    static HELD: Cell<isize> = const { Cell::new(0) };
    /// One of `BY_TIME`, `BY_STEPS`, `BY_ROOM` for the file being read.
    static WHY: Cell<u8> = const { Cell::new(0) };
    /// The steps and the room the file being read was given.
    static BUDGET: Cell<u64> = const { Cell::new(0) };
    static ROOMY: Cell<usize> = const { Cell::new(0) };
}

/// The limit that stopped the reading, as it is told.
pub fn limit() -> String {
    match WHY.get() {
        BY_STEPS => format!("{} steps", BUDGET.get()),
        BY_ROOM => format!("{} bytes", ROOMY.get()),
        _ => format!("{} s", TIME.as_secs()),
    }
}

/// The allocator of tree-sitter is the one of C; this only looks at the sizes.
mod counted {
    use super::{c_void, HELD};

    extern "C" {
        fn malloc(size: usize) -> *mut c_void;
        fn calloc(count: usize, size: usize) -> *mut c_void;
        fn realloc(old: *mut c_void, size: usize) -> *mut c_void;
        fn free(old: *mut c_void);
        #[cfg_attr(target_vendor = "apple", link_name = "malloc_size")]
        fn malloc_usable_size(at: *mut c_void) -> usize;
    }

    /// SAFETY: `at` is null, which has no size, or comes from the functions above.
    unsafe fn count(at: *mut c_void, sign: isize) -> *mut c_void {
        HELD.set(HELD.get().wrapping_add(sign * malloc_usable_size(at) as isize));
        at
    }
    pub unsafe extern "C" fn take(size: usize) -> *mut c_void {
        count(malloc(size), 1)
    }
    pub unsafe extern "C" fn clear(many: usize, size: usize) -> *mut c_void {
        count(calloc(many, size), 1)
    }
    pub unsafe extern "C" fn grow(old: *mut c_void, size: usize) -> *mut c_void {
        count(old, -1);
        count(realloc(old, size), 1)
    }
    pub unsafe extern "C" fn give(old: *mut c_void) {
        free(count(old, -1));
    }
}

/// The CPU time of this thread.
pub fn now() -> Duration {
    clock_gettime(ClockId::ThreadCPUTime).try_into().unwrap_or_default()
}

/// A new file of that many bytes starts on this thread.
pub fn start(bytes: usize) {
    static ONCE: Once = Once::new();
    // SAFETY: they hand everything to the functions they replace, so what was
    // taken before this line may be given back after it.
    ONCE.call_once(|| unsafe {
        ts::set_allocator(Some(counted::take), Some(counted::clear), Some(counted::grow), Some(counted::give));
    });
    LEFT.set(LEAST + EACH * bytes as u64);
    BUDGET.set(LEFT.get());
    WHY.set(0);
    UNTIL.set(now() + TIME);
}

pub fn left() -> u64 {
    LEFT.get()
}

/// Pay for `steps`; `false` once there is nothing left.
pub fn burn(steps: u64) -> bool {
    let was = LEFT.get();
    LEFT.set(was.saturating_sub(steps));
    if was > 0 && LEFT.get() == 0 && WHY.get() == 0 {
        WHY.set(BY_STEPS);
    }
    CALLS.set(CALLS.get().wrapping_add(1));
    if CALLS.get() % 128 == 0 {
        look_at_the_time();
    }
    LEFT.get() > 0
}

fn look_at_the_time() {
    if now() > UNTIL.get() {
        if LEFT.get() > 0 {
            WHY.set(BY_TIME);
        }
        LEFT.set(0);
    }
}

/// What the parser is given at once: a comment nobody closes is read again by
/// each step, so the time is looked at each time a piece is asked for.
const PIECE: usize = 256 << 10;

/// Parse with what is left; `None` when that is not enough.
pub fn parse(parser: &mut ts::Parser, text: &[u8]) -> Option<ts::Tree> {
    if left() == 0 {
        return None;
    }
    ROOMY.set(ROOM + ROOM_EACH * text.len());
    let full = HELD.get() + ROOMY.get() as isize;
    let mut stop = |_: &ts::ParseState| {
        look_at_the_time();
        if HELD.get() > full {
            if LEFT.get() > 0 {
                WHY.set(BY_ROOM);
            }
            return true;
        }
        !burn(1)
    };
    let options = ts::ParseOptions::new().progress_callback(&mut stop);
    let mut feed = |at: usize, _: ts::Point| {
        look_at_the_time();
        if left() == 0 {
            return &[][..];
        }
        text.get(at..text.len().min(at + PIECE)).unwrap_or(&[])
    };
    let tree = parser.parse_with_options(&mut feed, None, Some(options));
    if tree.is_none() {
        // Else the next text would be read from where this one stopped.
        parser.reset();
    }
    // With nothing left, the text ended too early for the parser.
    tree.filter(|_| left() > 0)
}
