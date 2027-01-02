//! How an agent sorts a list of sci: the words that were given to the agents whose
//! choice was measured. The same steps and the same marks for every list; what is
//! looked for, and how much of it others found, are of each.

pub struct Sorting {
    /// What the list is, up to `wrong often`.
    pub read: &'static str,
    /// How to read a line, when to keep it, and what is left out.
    pub keep: &'static str,
    /// What says much before anything is opened: `Names and paths`.
    pub says: &'static str,
    /// What to open, and what else to know when it is open.
    pub open: (&'static str, &'static str),
    /// When several lines tell the same.
    pub several: &'static str,
    /// A and B are kept, C is not.
    pub marks: [&'static str; 3],
    /// How many places two people wrote who had read all the code: without it an agent is too strict.
    pub others: &'static str,
}

impl Sorting {
    pub fn text(&self) -> String {
        let Self { read, keep, says, open: (open, then), several, marks: [a, b, c], others } = self;
        format!(
            "{read} wrong often: most lines are not worth a change. Find those that are.\n{keep}\n\
             1. Read the whole list first and mark what may be worth it. {says} say much; do not stop at the first lines, good ones are found down to the end.\n\
             2. Open the code of every line you marked, at the lines given, {open}. Never keep a line whose code you have not read.{then}\n\
             3. When several lines {several}\n\
             Give each line you open one of three marks:\n  A = {a};\n  B = {b};\n  C = {c}.\n\
             Keep A and B. {others}"
        )
    }

    /// For the few lines of one change, read at the end of a day's work: `read` says what they are and how to read one.
    pub fn short(&self, read: &str) -> String {
        let [a, b, c] = self.marks;
        format!(
            "{read}\nOpen both places of a line before you judge it, then mark it:\n  A = {a};\n  B = {b};\n  C = {c}.\n\
             For A and B, call or extend what was there, or write it once for both; leave C as it is. No line is worth a change by itself: an empty choice is an answer."
        )
    }
}
