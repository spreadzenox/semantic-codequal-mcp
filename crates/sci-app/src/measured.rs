//! What is told of how often an answer is right, by kind: how many of 100 are true, and how many a careful maintainer would act on.
//!
//! Two questions, since readers answer them apart: a copy is nearly always one, and three in four are worth a change.
//! The chances that sci computes put its answers in order and choose those it tells. As figures they
//! were wrong for whole groups (bench/v5/shares/RESULTS.md), so nobody is told them where answers of
//! the kind were read. A measure of each kind and nothing more: no curve goes through these answers. All those of four
//! draws of repositories together, by two readers each: bench/v5/shares/FRESH4.md.
use sci_dup::Rank;
use sci_engine::copies::{Family, LEAST};

/// Of 100 such answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    /// Those that are what is said of them.
    pub holds: u8,
    /// Those that a careful maintainer would act on.
    pub worth: u8,
}

/// The families that `sci duplicates` tells of a whole project, up to which its copies are few, then usual, then many.
/// Where there are many, unused code is worth taking out more often.
const SIZES: [usize; 2] = [15, 50];

/// Which of the three. When the copies were not counted: the usual one.
#[derive(Clone, Copy, Debug)]
pub struct Size(usize);

impl Default for Size {
    fn default() -> Self {
        Self(1)
    }
}

impl Size {
    pub fn of(families: &[Family]) -> Self {
        let told = families.iter().filter(|f| f.told && f.likely()).count();
        Self(SIZES.iter().filter(|s| told >= **s).count())
    }
}

/// Copies told by `sci duplicates`, of eight statements or more and of fewer; true, and worth merging in each size.
const LONG: [(u8, u8); 3] = [(99, 64), (99, 71), (99, 71)];
const SHORT: [(u8, u8); 3] = [(99, 49), (99, 51), (99, 52)];
/// Those it keeps back: one reader, whole functions that are in another file too.
const KEPT: Share = Share { holds: 99, worth: 32 };
/// Statements from which a copy is long: chosen for `sci audit`, before these were read.
const STATEMENTS: u32 = 8;
/// What `sci audit` states: copies, and unused code of 16 lines or more.
const COPY: [(u8, u8); 3] = [(99, 79), (99, 79), (99, 77)];
const UNUSED: [(u8, u8); 3] = [(85, 66), (85, 66), (98, 83)];

/// What `check` and `find` say to reuse.
pub const REUSE: Share = Share { holds: 97, worth: 58 };
/// What `sci guard` tells of a commit. The same pair may have another figure
/// in `check`: each says the share that was read among its own answers.
pub const GUARD: Share = Share { holds: 85, worth: 51 };
/// What `sci unused` calls safe to remove: one question for both.
pub const REMOVED: u8 = 85;
/// Corrections that a reader would merge as they are: 92 of 125.
pub const CORRECTION: u8 = 74;

fn at(kind: [(u8, u8); 3], size: Size) -> Share {
    let (holds, worth) = kind[size.0];
    Share { holds, worth }
}

pub fn copy(size: Size) -> Share {
    at(COPY, size)
}

pub fn unused(size: Size) -> Share {
    at(UNUSED, size)
}

/// Of a family of copies. Too few of those between tests were read, and none of the code of others.
pub fn family(f: &Family, size: Size) -> Option<Share> {
    match f.rank {
        Rank::Test | Rank::Foreign | Rank::Either => None,
        _ if f.chance < LEAST => Some(KEPT),
        _ if f.statements >= STATEMENTS => Some(at(LONG, size)),
        _ => Some(at(SHORT, size)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sci_dup::Level;

    #[test]
    fn a_family_has_the_share_of_its_kind() {
        let family = |rank, statements, chance| {
            let f = Family { level: Level::Exact, rank, places: Vec::new(), statements, saved: 9, chance, within: None, also: Vec::new(), part: false, told: true, verdict: None, why: None, others: Vec::new(), differ: None };
            super::family(&f, Size(1)).map(|r| r.worth)
        };
        assert_eq!((family(Rank::Code, 8, 0.6), family(Rank::Code, 7, 0.8), family(Rank::Code, 30, 0.4)), (Some(71), Some(51), Some(32)));
        assert_eq!((family(Rank::Test, 9, 0.8), family(Rank::Foreign, 9, 0.8)), (None, None));
    }
}
