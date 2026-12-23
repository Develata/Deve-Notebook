//! A question on the controlling terminal. Standard input is not asked: a script's input
//! is no answer of a person.

use super::output::printable;
use std::{
    fs::File,
    io::{self, BufRead, BufReader, Write},
};

/// Ask for a typed `yes`. `None` without a terminal.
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
    write!(terminal, "{}\nType yes to go on: ", printable(question))?;
    // The whole line, or the shell would get the rest.
    let mut line = Vec::new();
    BufReader::new(terminal).read_until(b'\n', &mut line)?;
    Ok(Some(line == b"yes\n"))
}
