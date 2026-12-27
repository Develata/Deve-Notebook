//! Questions on the controlling terminal, and secrets. Standard input is not asked: a
//! script's input is no answer of a person.

use super::output;
use crate::key_file::in_time;
use deve_local::key_file::Refused;
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsRawFd,
    sync::mpsc::{RecvTimeoutError, channel},
    thread,
    time::Instant,
};
use zeroize::Zeroizing;

/// The most bytes of one answer. A terminal takes no longer line either.
const LONGEST: usize = 4096;

/// The controlling terminal of the process.
pub struct Terminal(File);

impl Terminal {
    /// Open it. `None` without one.
    pub fn open() -> io::Result<Option<Self>> {
        match File::options().read(true).write(true).open("/dev/tty") {
            Ok(terminal) => Ok(Some(Self(terminal))),
            Err(error)
                if error.raw_os_error() == Some(libc::ENXIO)
                    || error.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// One that a test holds the other side of.
    #[cfg(test)]
    pub fn over(terminal: File) -> Self {
        Self(terminal)
    }

    /// Show this, which holds nothing that steers a terminal but what the caller means to.
    pub fn show(&mut self, text: &str) -> io::Result<()> {
        self.0.write_all(text.as_bytes())
    }

    /// Ask for one line, and wait for it until then. Gives it with its newline, which only
    /// the end of the input lacks.
    pub fn ask(
        &mut self,
        question: &str,
        until: Option<Instant>,
    ) -> io::Result<Zeroizing<Vec<u8>>> {
        self.forget()?;
        self.show(question)?;
        self.line(until)
    }

    /// The next line, which may have been typed already.
    pub fn line(&mut self, until: Option<Instant>) -> io::Result<Zeroizing<Vec<u8>>> {
        let from = self.0.try_clone()?;
        waited(until, move || line_of(from))
    }

    /// The same, and what is typed is not shown.
    pub fn secret(
        &mut self,
        question: &str,
        until: Option<Instant>,
    ) -> io::Result<Zeroizing<Vec<u8>>> {
        let terminal = self.0.try_clone()?;
        let _hidden = Hidden::new(&terminal)?;
        self.ask(question, until)
    }

    /// What was typed before the question is no answer to it.
    fn forget(&self) -> io::Result<()> {
        // SAFETY: the descriptor is open, and tcflush takes no pointer.
        #[allow(unsafe_code)]
        match unsafe { libc::tcflush(self.0.as_raw_fd(), libc::TCIFLUSH) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// A terminal that does not show what is typed. It does again once this is gone. A process
/// that is killed meanwhile leaves that to the shell.
struct Hidden<'a> {
    terminal: &'a File,
    before: libc::termios,
}

impl<'a> Hidden<'a> {
    fn new(terminal: &'a File) -> io::Result<Self> {
        let mut before = std::mem::MaybeUninit::uninit();
        // SAFETY: the descriptor is open, and the pointer is to a place for one termios.
        #[allow(unsafe_code)]
        let before = unsafe {
            if libc::tcgetattr(terminal.as_raw_fd(), before.as_mut_ptr()) == -1 {
                return Err(io::Error::last_os_error());
            }
            before.assume_init()
        };
        let hidden = Self { terminal, before };
        let mut quiet = before;
        quiet.c_lflag &= !libc::ECHO;
        // The end of the line is shown, or the next text would follow the question.
        quiet.c_lflag |= libc::ECHONL;
        hidden.set(&quiet)?;
        Ok(hidden)
    }

    fn set(&self, to: &libc::termios) -> io::Result<()> {
        // SAFETY: the descriptor is open, and `to` is one whole termios.
        #[allow(unsafe_code)]
        match unsafe { libc::tcsetattr(self.terminal.as_raw_fd(), libc::TCSANOW, to) } {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

impl Drop for Hidden<'_> {
    fn drop(&mut self) {
        // A terminal that is gone shows nothing any more.
        let _ = self.set(&self.before);
    }
}

/// The bytes up to a newline, that one included, or up to the end. Nothing after the newline
/// is read, and no copy stays in memory.
pub fn line_of(mut from: impl Read) -> io::Result<Zeroizing<Vec<u8>>> {
    let mut line = Zeroizing::new(Vec::with_capacity(LONGEST));
    let mut next = Zeroizing::new([0]);
    loop {
        match from.read(&mut next[..]) {
            Ok(0) => return Ok(line),
            Ok(_) if line.len() == LONGEST => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("a line has at most {LONGEST} bytes"),
                ));
            }
            Ok(_) => line.push(next[0]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
        if next[0] == b'\n' {
            return Ok(line);
        }
    }
}

/// Wait for `job` until then. Nobody can end a wait for a person or for a pipe, so it has a
/// thread of its own, which ends with the process.
pub fn waited<T: Send + 'static>(
    until: Option<Instant>,
    job: impl FnOnce() -> io::Result<T> + Send + 'static,
) -> io::Result<T> {
    let Some(until) = until else {
        return job();
    };
    in_time(Some(until))?;
    let (done, answer) = channel();
    thread::spawn(move || {
        let _ = done.send(job());
    });
    match answer.recv_timeout(until.saturating_duration_since(Instant::now())) {
        Ok(answer) => answer,
        Err(RecvTimeoutError::Timeout) => Err(Refused::Time.into()),
        Err(RecvTimeoutError::Disconnected) => unreachable!("the thread sends what it has"),
    }
}

/// Show these lines, and ask for a typed `yes`. `None` without a terminal.
pub fn confirmed(lines: &[String]) -> io::Result<Option<bool>> {
    let Some(mut terminal) = Terminal::open()? else {
        return Ok(None);
    };
    let mut question = String::new();
    for line in lines {
        question.push_str(&output::line(line));
        question.push('\n');
    }
    question.push_str("Type yes to go on: ");
    Ok(Some(*terminal.ask(&question, None)? == b"yes\n"))
}
