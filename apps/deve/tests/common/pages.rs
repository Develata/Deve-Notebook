//! A guard for every test loop that reads pages until a listing ends.

/// No fixture lists more pages than this, so a loop past it is a runaway.
pub const MOST_PAGES: usize = 4096;

/// Stops a loop that reads pages until the listing ends. A continuation that
/// asks for a place it has asked for before, or for more places than the
/// fixture has, fails on the spot. Without it a cursor that does not advance
/// collects the same page for ever and fills the machine's memory.
pub struct Pages<P> {
    asked: Vec<P>,
    most: usize,
}

impl<P: Clone + std::fmt::Debug + PartialEq> Pages<P> {
    /// `most` is the number of places the fixture can have, with room to spare.
    pub fn new(most: usize) -> Self {
        Self {
            asked: Vec::new(),
            most,
        }
    }

    /// Record where the page just read says the next one starts.
    #[track_caller]
    pub fn follow(&mut self, next: Option<&P>) {
        let Some(next) = next else { return };
        assert!(
            !self.asked.contains(next),
            "the cursor does not advance: {next:?} was asked for before"
        );
        self.asked.push(next.clone());
        assert!(
            self.asked.len() <= self.most,
            "more than {} pages in a listing that cannot have them",
            self.most
        );
    }
}

#[test]
#[should_panic(expected = "does not advance")]
fn a_cursor_that_repeats_stops_the_loop() {
    let mut pages = Pages::new(10);
    pages.follow(Some(&1));
    pages.follow(Some(&2));
    pages.follow(Some(&1));
}

#[test]
#[should_panic(expected = "more than 3 pages")]
fn a_listing_longer_than_the_fixture_stops_the_loop() {
    let mut pages = Pages::new(3);
    for n in 0..4 {
        pages.follow(Some(&n));
    }
}
