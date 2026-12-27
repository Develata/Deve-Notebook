//! The recovery card on the terminal: shown until it is written down, and typed in again
//! from the paper. It goes nowhere else but to a descriptor that the caller opened.

use super::{grouped, terminal, unanswered};
use crate::{
    cli::{error::Failure, prompt::Terminal},
    drill::{CardInput, Verified, drill},
    init::Presented,
    key_file::in_time,
    paper_card::PaperCard,
};
use deve_ledger::Descriptor;
use deve_local::key_file::Refused;
use deve_model::RepoId;
use std::{
    fs::File,
    io::{self, Write},
    time::Instant,
};
use zeroize::Zeroizing;

/// The top of an empty screen, and nothing to scroll back to, as far as the terminal knows
/// these commands.
const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";
const WORDS: usize = 24;
pub const WHAT: &str = "the recovery card is for a terminal";

/// The card as a person copies it.
fn text(card: &PaperCard) -> Zeroizing<String> {
    // More than it takes, so that no part of it is left where it was before it grew.
    let mut text = Zeroizing::new(String::with_capacity(1024));
    text.push_str("Deve recovery card, version ");
    text.push_str(&card.version.to_string());
    text.push_str("\n\n");
    for (n, word) in card.words.split_whitespace().enumerate() {
        let number = n + 1;
        text.push_str(if number < 10 { "  " } else { " " });
        text.push_str(&number.to_string());
        text.push(' ');
        text.push_str(word);
        match number % 4 {
            0 => text.push('\n'),
            _ => (word.len()..10).for_each(|_| text.push(' ')),
        }
    }
    text.push_str("\nnonce       ");
    text.push_str(&grouped(&card.nonce));
    text.push_str("\nrepository  ");
    text.push_str(&grouped(&card.repo));
    text.push_str("\n\nAnyone who has this card owns the repository.\n");
    text
}

/// Refuse to show a card once the time is over: that has an effect like any other step.
fn may_show(until: Option<Instant>) -> Result<(), Failure> {
    in_time(until).map_err(|_| Failure::deadline())
}

/// Why the card is not known to be on paper, once it was to be shown.
fn not_shown(error: io::Error) -> Failure {
    match Refused::of(&error) {
        Some(Refused::Time) => Failure::deadline(),
        _ => Failure::card_refused(format!("the terminal failed: {error}")),
    }
}

/// Write the card to a descriptor. It is not checked then.
pub fn give(card: &PaperCard, to: &mut File, until: Option<Instant>) -> Result<Presented, Failure> {
    may_show(until)?;
    to.write_all(text(card).as_bytes())
        .map_err(Failure::card_refused)?;
    Ok(Presented::Shown)
}

/// Show the card until its user has written it down, and offer to check the paper.
pub fn show(card: &PaperCard, until: Option<Instant>) -> Result<Presented, Failure> {
    may_show(until)?;
    show_on(terminal(WHAT)?, card, until)
}

fn show_on(
    mut terminal: Terminal,
    card: &PaperCard,
    until: Option<Instant>,
) -> Result<Presented, Failure> {
    let root = card.decode()?;
    let descriptor = Descriptor {
        root_key: root.public_key(),
        nonce: root.nonce(),
    };
    let mut why = String::new();
    loop {
        terminal.show(CLEAR).map_err(not_shown)?;
        // A terminal can take its time for that, and so can a check of the paper.
        may_show(until)?;
        terminal.show(&text(card)).map_err(not_shown)?;
        let written = terminal.ask(
            &format!("{why}\nWrite it down on paper. Type yes once you have: "),
            until,
        );
        // Whatever the answer is, the card is not left on the screen.
        let cleared = terminal.show(CLEAR);
        if *written.map_err(not_shown)? != b"yes\n" {
            return Err(Failure::card_refused("the card was not written down"));
        }
        cleared.map_err(not_shown)?;
        let check = terminal.ask(
            "Type yes to check the paper now, by typing the card in from it. Anything else skips this: ",
            until,
        );
        if *check.map_err(not_shown)? != b"yes\n" {
            return Ok(Presented::Shown);
        }
        match check_paper(&mut terminal, root.repo_id(), descriptor, until)? {
            Ok(verified) => return Ok(Presented::Verified(verified)),
            Err(failure) => {
                why = format!(
                    "\nWhat you typed is not this card: {}: {}. Compare the paper with it.\n",
                    failure.code, failure.text
                );
            }
        }
    }
}

/// Have the card typed in from the paper, and compare it with the repository. The inner
/// error is a card that is not the right one.
pub fn check_paper(
    terminal: &mut Terminal,
    pin: RepoId,
    descriptor: Descriptor,
    until: Option<Instant>,
) -> Result<Result<Verified, Failure>, Failure> {
    let input = typed(terminal, until)?;
    Ok(drill(input, pin, descriptor).map_err(Failure::from))
}

/// Ask for every field of a card. The words are shown while they are typed, since nobody
/// types 24 of them blindly, and are gone from the screen after that.
pub fn typed(terminal: &mut Terminal, until: Option<Instant>) -> Result<CardInput, Failure> {
    let failed = |error| unanswered(WHAT, &error);
    let mut ask = |question: &str| -> Result<Zeroizing<String>, Failure> {
        let line = terminal.ask(question, until).map_err(failed)?;
        Ok(tidied(&line))
    };
    // What is no number is no version either.
    let version = ask("The card's version: ")?.parse().unwrap_or(0);
    let mut words = Zeroizing::new(String::with_capacity(2 * 4096));
    let mut line = ask("Its 24 words, on one line or on several: ")?;
    loop {
        if !words.is_empty() && !line.is_empty() {
            words.push(' ');
        }
        words.push_str(&line);
        let enough = words.split(' ').count() >= WORDS;
        if enough || line.is_empty() || words.len() + 4096 >= words.capacity() {
            break;
        }
        line = tidied(&terminal.line(until).map_err(failed)?);
    }
    terminal.show(CLEAR).map_err(failed)?;
    let mut digits = |question: &str| -> Result<String, Failure> {
        let line = terminal.ask(question, until).map_err(failed)?;
        Ok(tidied(&line).replace(' ', ""))
    };
    Ok(CardInput {
        version,
        nonce: digits("Its nonce: ")?,
        repo: digits("Its repository: ")?,
        words,
    })
}

/// A line in lower case, with one space between its words and none around them. What is no
/// text is on no card.
fn tidied(line: &[u8]) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(line.len()));
    for word in std::str::from_utf8(line).unwrap_or("?").split_whitespace() {
        if !text.is_empty() {
            text.push(' ');
        }
        word.chars().for_each(|c| text.push(c.to_ascii_lowercase()));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root_payload::RootPayload;

    /// Every field is on it, each word at its number, and it fits the space that was kept.
    #[test]
    fn the_card_says_everything_that_a_restore_asks_for() {
        let card = PaperCard::encode(&RootPayload::from_seed(&[9; 32], [2; 16]));
        let shown = text(&card);
        assert_eq!(shown.capacity(), 1024, "it did not grow");
        assert!(shown.starts_with("Deve recovery card, version 1\n"));
        for (n, word) in card.words.split(' ').enumerate() {
            assert!(shown.contains(&format!(" {} {word}", n + 1)), "{}", *shown);
        }
        let digits = shown.replace(' ', "");
        assert!(digits.contains(&format!("nonce{}\n", card.nonce)));
        assert!(digits.contains(&format!("repository{}\n", card.repo)));
        assert!(shown.contains("owns the repository"));
    }

    /// D116: showing it is a step, so it does not begin once the time is over. There is no
    /// terminal here, and nobody asks for one.
    #[test]
    fn no_card_is_shown_after_the_time() {
        let card = PaperCard::encode(&RootPayload::from_seed(&[9; 32], [2; 16]));
        let to = tempfile::NamedTempFile::new().unwrap();
        let over = Some(Instant::now());
        let given = give(&card, &mut to.reopen().unwrap(), over);
        assert_eq!(given.err().unwrap().code, "DeadlineExceeded");
        assert_eq!(to.as_file().metadata().unwrap().len(), 0);
        assert_eq!(show(&card, over).err().unwrap().code, "DeadlineExceeded");
        assert!(give(&card, &mut to.reopen().unwrap(), None).is_ok());
        assert_ne!(to.as_file().metadata().unwrap().len(), 0);
    }

    /// The terminal takes nothing until the time is over, and the first thing it is given is
    /// not the card.
    #[test]
    fn no_card_follows_a_screen_that_took_too_long() {
        use std::{io::Read, os::fd::OwnedFd, os::unix::net::UnixStream, thread, time::Duration};
        let card = PaperCard::encode(&RootPayload::from_seed(&[9; 32], [2; 16]));
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        let mut full = File::from(OwnedFd::from(theirs.try_clone().unwrap()));
        theirs.set_nonblocking(true).unwrap();
        for size in [4096, 1] {
            while full.write(&vec![b'.'; size]).is_ok() {}
        }
        theirs.set_nonblocking(false).unwrap();
        drop(full);
        let until = Instant::now() + Duration::from_millis(300);
        let screen = thread::spawn(move || {
            thread::sleep(until.saturating_duration_since(Instant::now()));
            let mut seen = Vec::new();
            ours.read_to_end(&mut seen).unwrap();
            String::from_utf8(seen).unwrap()
        });
        let terminal = Terminal::over(File::from(OwnedFd::from(theirs)));
        let shown = show_on(terminal, &card, Some(until));
        let seen = screen.join().unwrap();
        assert_eq!(shown.err().unwrap().code, "DeadlineExceeded");
        assert_eq!(seen.trim_start_matches('.'), CLEAR, "and no card");
    }

    /// A terminal that fails under the card leaves it unknown whether it was seen.
    #[test]
    fn a_card_that_could_not_be_shown_was_refused() {
        let failed = not_shown(io::Error::from_raw_os_error(libc::EIO));
        assert_eq!(failed.code, "CardRefused");
        assert_eq!(not_shown(Refused::Time.into()).code, "DeadlineExceeded");
    }

    /// The longest card there can be: 24 words of eight letters.
    #[test]
    fn no_card_outgrows_its_space() {
        let card = PaperCard {
            version: u16::MAX,
            words: Zeroizing::new(["absolute"; 24].join(" ")),
            nonce: "f".repeat(32),
            repo: "f".repeat(64),
        };
        assert_eq!(text(&card).capacity(), 1024);
    }

    #[test]
    fn what_is_typed_is_compared_without_its_spaces_and_case() {
        for (typed, tidy) in [
            (&b"  Abandon\tABILITY  able \n"[..], "abandon ability able"),
            (b"\n", ""),
            (b"", ""),
            (b"\xff\n", "?"),
        ] {
            assert_eq!(&**tidied(typed), tidy);
        }
    }
}
