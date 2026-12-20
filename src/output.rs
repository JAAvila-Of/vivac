//! The sole owner of standard output for line-by-line rendering.
//!
//! `println!` writes through `Stdout`'s `LineWriter`, which flushes -- one
//! syscall -- on every newline. `tree` at 10 000 nodes composes 6845 lines in
//! under 12 ms and then spent roughly twice that just handing them to the
//! terminal one at a time, which is most of why it broke its own 50 ms
//! budget.
//!
//! `outln!` is the replacement. Every line goes into a `BufWriter` around the
//! stream instead of straight to the OS, and nothing reaches the terminal
//! until [`flush`] runs. `main` calls it on every path out -- success or
//! failure -- because `std::process::exit` skips `Drop`, and an unflushed
//! buffer would vanish with it rather than reach the reader.
//!
//! The buffer wraps `Stdout`, not a `StdoutLock`: a lock cannot live in a
//! `static` -- it is neither `Send` nor `Sync`, tied to the thread that took
//! it -- and holding one for the run's whole length would leave nothing free
//! to lock for the one-shot writes below the moment this buffer's first line
//! landed. `Stdout` itself locks internally, once per flush rather than once
//! per line, which is the same saving without that risk.
//!
//! A small number of one-shot writes (`USAGE`, an `Outcome`, the brief) stay
//! on plain `print!`: they hand the whole text over in a single call already,
//! so `LineWriter` never flushes mid-render for them, and they are gone
//! before this module's buffer is ever touched in the same run.

use std::io::{self, BufWriter, Write};
use std::sync::{Mutex, OnceLock};

/// How much of what a command prints goes inside the data frame (`d4610`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Framing {
    /// Every line of the output is data.
    Whole,
    /// Only the lines written inside [`data`] are.
    Marked,
}

struct Out {
    stream: BufWriter<io::Stdout>,
    /// `Some` while the output is being held to go inside a frame at [`flush`].
    framing: Option<Framing>,
    /// Whether the lines being written now are data.
    inside: bool,
    /// What is held: each run of lines, and whether it is data.
    held: Vec<(bool, String)>,
}

fn handle() -> &'static Mutex<Out> {
    static HANDLE: OnceLock<Mutex<Out>> = OnceLock::new();
    HANDLE.get_or_init(|| {
        Mutex::new(Out {
            stream: BufWriter::new(io::stdout()),
            framing: None,
            inside: false,
            held: Vec::new(),
        })
    })
}

/// Holds the output back until [`flush`], so that what is data goes out
/// between the tags of one frame. Called once, before anything is written,
/// and only when [`crate::frame::decide`] said the output goes in a frame.
pub fn frame(how: Framing) {
    let mut w = handle().lock().unwrap_or_else(|e| e.into_inner());
    w.framing = Some(how);
    w.inside = how == Framing::Whole;
}

/// Runs `write`, and the lines it writes are data. Without a frame to put
/// them in it only runs.
pub fn data<T>(write: impl FnOnce() -> T) -> T {
    let before = {
        let mut w = handle().lock().unwrap_or_else(|e| e.into_inner());
        let framed = w.framing.is_some();
        std::mem::replace(&mut w.inside, framed)
    };
    let out = write();
    handle().lock().unwrap_or_else(|e| e.into_inner()).inside = before;
    out
}

/// Writes one line into the buffer. Nothing reaches the terminal until
/// [`flush`] runs.
///
/// A broken pipe (`vivac tree | head`) is swallowed here rather than left to
/// panic the way `println!` does: the read end is gone, there is nobody left
/// to tell, and the right thing is to finish quietly instead of tearing down
/// with a panic message on a pipe that already closed.
pub fn write_line(args: std::fmt::Arguments) {
    let mut w = handle().lock().unwrap_or_else(|e| e.into_inner());
    if w.framing.is_some() {
        let inside = w.inside;
        if w.held.last().is_none_or(|(is_data, _)| *is_data != inside) {
            w.held.push((inside, String::new()));
        }
        let run = &mut w.held.last_mut().expect("a run was just pushed").1;
        let _ = std::fmt::Write::write_fmt(run, args);
        run.push('\n');
        return;
    }
    let _ = w.stream.write_fmt(args);
    let _ = w.stream.write_all(b"\n");
}

/// Empties the buffer onto the real stream.
///
/// Called once by `main` on every path out, success or failure, and once
/// more before a failure writes to stderr, so a refusal never overtakes the
/// output that came before it.
pub fn flush() {
    let mut w = handle().lock().unwrap_or_else(|e| e.into_inner());
    if !w.held.is_empty() {
        let held = std::mem::take(&mut w.held);
        let parts: Vec<(bool, &str)> = held.iter().map(|(d, t)| (*d, t.as_str())).collect();
        let text = crate::frame::render(&parts);
        let _ = w.stream.write_all(text.as_bytes());
    }
    let _ = w.stream.flush();
}

/// Writes one line through the sole owner of standard output, in place of
/// `println!` -- see the module doc for why.
macro_rules! outln {
    () => {
        $crate::output::write_line(format_args!(""))
    };
    ($($arg:tt)*) => {
        $crate::output::write_line(format_args!($($arg)*))
    };
}
pub(crate) use outln;
