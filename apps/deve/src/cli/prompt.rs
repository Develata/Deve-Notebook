//! A question on the controlling terminal. Standard input is not asked: a script's input
//! is no answer of a person.

use super::output;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
    os::fd::AsRawFd,
};

/// Ask for a typed `yes`, in one line. `None` without a terminal.
pub fn confirmed(question: &str) -> io::Result<Option<bool>> {
    let mut terminal = match File::options().read(true).write(true).open("/dev/tty") {
        Ok(terminal) => terminal,
        Err(error)
            if error.raw_os_error() == Some(libc::ENXIO)
                || error.kind() == io::ErrorKind::NotFound =>
        {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    // What was typed before the question is no answer to it.
    // SAFETY: the descriptor is open, and tcflush takes no pointer.
    #[allow(unsafe_code)]
    if unsafe { libc::tcflush(terminal.as_raw_fd(), libc::TCIFLUSH) } == -1 {
        return Err(io::Error::last_os_error());
    }
    write!(terminal, "{}\nType yes to go on: ", output::line(question))?;
    // The whole line, or the shell would get the rest.
    let mut line = Vec::new();
    BufReader::new(terminal).read_until(b'\n', &mut line)?;
    Ok(Some(line == b"yes\n"))
}
