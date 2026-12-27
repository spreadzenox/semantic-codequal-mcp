//! `#else` and `#elif` branches.
//!
//! The grammar parses the first branch of an `#if` and answers the others as
//! one unparsed token. They are read by parsing the file again without the
//! branches already seen: `set_included_ranges` skips text and keeps every
//! byte offset, so the nodes of the second tree fit in the first.
use sci_uast::{ts, Builder};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Range;

/// Files parsed again at most this many times; the branches left are unread.
const MAX_PARSES: usize = 48;

/// One `#if`, keyed by the first byte of its node.
#[derive(Clone, Copy)]
pub struct Group {
    pub other: Option<usize>,
    pub end: usize,
}

/// The branch behind an `#else` or `#elif`, keyed by its first byte.
pub struct Branch {
    /// The condition the branch negates, as written.
    pub test: String,
    pub elif: bool,
    pub body: Range<usize>,
    /// Already in the universal tree.
    pub done: Cell<bool>,
    tree: usize,
}

#[derive(Default)]
pub struct Branches {
    pub groups: HashMap<usize, Group>,
    pub others: BTreeMap<usize, Branch>,
    trees: Vec<ts::Tree>,
}

impl Branches {
    pub fn read(grammar: &ts::Language, source: &str, root: ts::Node<'_>, b: &mut Builder) -> Self {
        let mut out = Self::default();
        let mut parser = ts::Parser::new();
        if !source.contains('#') || parser.set_language(grammar).is_err() {
            return out;
        }
        let lines: Vec<usize> = std::iter::once(0)
            .chain(source.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        let mut seen = HashSet::new();
        let mut queue = VecDeque::new();
        let whole = 0..source.len();
        out.enqueue(root, source, &mut seen, &mut queue, vec![whole]);
        while let Some((ranges, pending)) = queue.pop_front() {
            if out.trees.len() == MAX_PARSES {
                break;
            }
            // A choice inside a first branch disappears with that branch: later.
            let (mut now, mut later, mut end) = (Vec::new(), Vec::new(), 0);
            for choice in pending {
                if choice.start < end {
                    later.push(choice);
                } else {
                    end = choice.end;
                    now.push(choice);
                }
            }
            if !later.is_empty() {
                queue.push_back((ranges.clone(), later));
            }
            let mut kept = ranges;
            for choice in &now {
                for cut in &choice.cuts {
                    kept = without(&kept, cut);
                }
            }
            let included: Vec<_> = kept.iter().map(|r| located(r, &lines)).collect();
            let tree = parser
                .set_included_ranges(&included)
                .ok()
                .and_then(|()| sci_uast::parse(&mut parser, source.as_bytes()));
            let Some(tree) = tree else { continue };
            for choice in now {
                errors(tree.root_node(), &choice.body, b);
                out.others.insert(
                    choice.other,
                    Branch {
                        test: choice.test,
                        elif: choice.elif,
                        body: choice.body,
                        done: Cell::new(false),
                        tree: out.trees.len(),
                    },
                );
            }
            out.enqueue(tree.root_node(), source, &mut seen, &mut queue, kept);
            out.trees.push(tree);
        }
        out
    }

    /// Pair the directives of one tree and queue its new unparsed branches.
    fn enqueue(
        &mut self,
        root: ts::Node<'_>,
        source: &str,
        seen: &mut HashSet<usize>,
        queue: &mut VecDeque<(Vec<Range<usize>>, Vec<Choice>)>,
        ranges: Vec<Range<usize>>,
    ) {
        let mut open: Vec<(ts::Node<'_>, Option<ts::Node<'_>>)> = Vec::new();
        let mut found = Vec::new();
        walk(root, |node| match node.kind() {
            "preproc_if" => open.push((node, None)),
            "preproc_else" => {
                if let Some(last) = open.last_mut() {
                    last.1 = Some(node);
                }
            }
            "preproc_endif" => {
                let Some((test, other)) = open.pop() else {
                    return;
                };
                let group = Group {
                    other: other.map(|n| n.start_byte()),
                    end: node.start_byte(),
                };
                self.groups.insert(test.start_byte(), group);
                if let Some(other) = other.filter(|n| seen.insert(n.start_byte())) {
                    found.extend(Choice::new(source, test, other, node));
                }
            }
            _ => {}
        });
        found.sort_by_key(|c| c.start);
        if !found.is_empty() {
            queue.push_back((ranges, found));
        }
    }

    /// The first branch below `range` not read yet.
    pub fn missed(&self, range: Range<usize>) -> Option<usize> {
        let mut inside = self.others.range(range);
        inside.find(|(_, b)| !b.done.get()).map(|(at, _)| *at)
    }

    /// The largest nodes inside the branch, in order. A declaration that only
    /// starts there, its body shared with the other branch, comes whole.
    pub fn nodes(&self, branch: &Branch) -> Vec<ts::Node<'_>> {
        let body = &branch.body;
        let whole = |node: &ts::Node<'_>| {
            let head = node.kind().ends_with("_declaration")
                && node
                    .child_by_field_name("name")
                    .is_some_and(|n| n.start_byte() >= body.start && n.end_byte() <= body.end);
            head || node.start_byte() >= body.start && node.end_byte() <= body.end
        };
        let mut out = Vec::new();
        let mut stack = vec![self.trees[branch.tree].root_node()];
        while let Some(node) = stack.pop() {
            if node.kind() != "compilation_unit" && whole(&node) {
                out.push(node);
                continue;
            }
            let mut cursor = node.walk();
            let from = stack.len();
            stack.extend(
                node.children(&mut cursor)
                    .filter(|n| n.start_byte() < body.end && n.end_byte() > body.start),
            );
            stack[from..].reverse();
        }
        out.retain(crate::meaningful);
        out
    }
}

struct Choice {
    start: usize,
    end: usize,
    other: usize,
    test: String,
    elif: bool,
    cuts: Vec<Range<usize>>,
    body: Range<usize>,
}

impl Choice {
    fn new(
        source: &str,
        test: ts::Node<'_>,
        other: ts::Node<'_>,
        endif: ts::Node<'_>,
    ) -> Option<Self> {
        let (start, at) = (test.start_byte(), other.start_byte());
        let word = at + source.get(at..)?.find(|c: char| c.is_ascii_alphabetic())?;
        let elif = source[word..].starts_with("elif");
        let line_end = |from: usize| {
            source[from..]
                .find('\n')
                .map_or(source.len(), |n| from + n + 1)
        };
        let line_start = |from: usize| source[..from].rfind('\n').map_or(0, |n| n + 1);
        let endif_line = line_start(endif.start_byte());
        let (cuts, body) = if elif {
            // Keep the `#` of `#if` and the `if` of `#elif`: the rest is an
            // ordinary `#if` for the grammar.
            (
                std::iter::once(start..word + 2).collect(),
                word + 2..endif.end_byte(),
            )
        } else {
            let body = line_end(word)..endif_line;
            // An `#elif` read as an `#if` keeps the `#` of the first line.
            let hash = test.prev_sibling().map_or(start, |n| n.start_byte());
            let cuts = vec![
                line_start(hash)..body.start,
                body.end..line_end(endif.start_byte()),
            ];
            (cuts, body)
        };
        let test = test.child_by_field_name("condition");
        Some(Self {
            start,
            end: endif.end_byte(),
            other: at,
            test: test.map_or("", |n| &source[n.byte_range()]).to_owned(),
            elif,
            cuts,
            body: body.start.min(body.end)..body.end,
        })
    }
}

fn without(ranges: &[Range<usize>], cut: &Range<usize>) -> Vec<Range<usize>> {
    ranges
        .iter()
        .flat_map(|r| [r.start..r.end.min(cut.start), r.start.max(cut.end)..r.end])
        .filter(|r| r.start < r.end)
        .collect()
}

fn located(range: &Range<usize>, lines: &[usize]) -> ts::Range {
    let point = |byte: usize| {
        let row = lines.partition_point(|l| *l <= byte) - 1;
        ts::Point::new(row, byte - lines[row])
    };
    ts::Range {
        start_byte: range.start,
        end_byte: range.end,
        start_point: point(range.start),
        end_point: point(range.end),
    }
}

/// Every node of the tree, without recursion.
fn walk<'t>(root: ts::Node<'t>, mut each: impl FnMut(ts::Node<'t>)) {
    let mut cursor = root.walk();
    loop {
        each(cursor.node());
        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return;
            }
        }
    }
}

/// Record what the grammar could not read inside `body`.
fn errors(root: ts::Node<'_>, body: &Range<usize>, b: &mut Builder) {
    if !root.has_error() {
        return;
    }
    let mut last = 0;
    walk(root, |node| {
        let (start, end) = (
            node.start_byte().max(body.start),
            node.end_byte().min(body.end),
        );
        let inside = start <= end && end >= last && node.start_byte() < body.end;
        if (node.is_error() || node.is_missing()) && inside && node.end_byte() > body.start {
            b.unread(start, end);
            last = end + 1;
        }
    });
}
