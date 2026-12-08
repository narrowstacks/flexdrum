//! Standard output that ends quietly when the reader goes away (`flexctl ... | head`).
//!
//! Rust ignores SIGPIPE, so `println!` on a closed pipe panics. On Unix `main` restores the
//! default signal; everywhere else (and for writes that return the error instead, such as
//! `writeln!` on a locked stdout) a broken pipe is treated as a quiet exit, with the code a
//! shell reports for SIGPIPE.

use std::error::Error;
use std::fmt;
use std::io::{self, Write};

/// What a shell reports for a process ended by SIGPIPE (128 + 13).
pub(crate) const BROKEN_PIPE_EXIT: u8 = 141;

/// `println!` for stdout that exits quietly on a broken pipe. Shadows the std macro in every
/// module declared after `#[macro_use] mod out;`.
macro_rules! println {
    () => { $crate::out::write_stdout(format_args!(""), true) };
    ($($arg:tt)*) => { $crate::out::write_stdout(format_args!($($arg)*), true) };
}

/// `print!` counterpart of the `println!` above.
macro_rules! print {
    ($($arg:tt)*) => { $crate::out::write_stdout(format_args!($($arg)*), false) };
}

pub(crate) fn write_stdout(args: fmt::Arguments, newline: bool) {
    let mut out = io::stdout().lock();
    if let Err(e) = emit(&mut out, args, newline) {
        if is_broken_pipe(&e) {
            std::process::exit(i32::from(BROKEN_PIPE_EXIT));
        }
        eprintln!("error: writing to stdout: {e}");
        std::process::exit(1);
    }
}

fn emit(out: &mut impl Write, args: fmt::Arguments, newline: bool) -> io::Result<()> {
    out.write_fmt(args)?;
    if newline {
        out.write_all(b"\n")?;
    }
    Ok(())
}

pub(crate) fn is_broken_pipe(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::BrokenPipe
}

/// Whether an error returned up to `main` is a broken pipe on stdout.
pub(crate) fn is_broken_pipe_error(e: &(dyn Error + 'static)) -> bool {
    let mut cur = Some(e);
    while let Some(err) = cur {
        if err.downcast_ref::<io::Error>().is_some_and(is_broken_pipe) {
            return true;
        }
        cur = err.source();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_to_a_closed_pipe_is_a_broken_pipe() {
        let (reader, mut writer) = io::pipe().unwrap();
        drop(reader);
        let e = emit(&mut writer, format_args!("hello"), true).unwrap_err();
        assert!(is_broken_pipe(&e), "{e:?}");
        let boxed: Box<dyn Error> = Box::new(e);
        assert!(is_broken_pipe_error(boxed.as_ref()));
    }

    #[test]
    fn emit_adds_the_newline_only_when_asked() {
        let mut buf = Vec::new();
        emit(&mut buf, format_args!("a{}", 1), true).unwrap();
        emit(&mut buf, format_args!("b"), false).unwrap();
        assert_eq!(buf, b"a1\nb");
    }

    #[test]
    fn other_errors_are_not_a_broken_pipe() {
        let e: Box<dyn Error> = Box::new(io::Error::other("disk full"));
        assert!(!is_broken_pipe_error(e.as_ref()));
        let e: Box<dyn Error> = "plain".into();
        assert!(!is_broken_pipe_error(e.as_ref()));
    }
}
