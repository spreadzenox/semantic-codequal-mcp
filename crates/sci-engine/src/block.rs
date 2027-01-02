//! A block of statements as a function of its own, to be executed: what it
//! reads of the function around it is a parameter, what it leaves to it is
//! returned.
use crate::copies::Place;
use crate::pair::Text;
use sci_dup::worth::{self, Seam};
use sci_uast::{flag, Kind, Lang, Node, NodeId, Op, Role, Sym, Tree, NONE};

/// Two blocks as two functions that return the same things: one shared
/// function must give back what either of its callers reads. Lines that are
/// not whole statements are no function: running a part of them would say
/// nothing of the rest.
pub fn both(a: (&Text, &Place), b: (&Text, &Place)) -> Option<[(Tree, NodeId); 2]> {
    let [mut s, mut t] = [a, b].map(|(text, place)| worth::seam(&text.record, place.unit, place.steps));
    let read = |seam: &Seam| seam.bound.iter().map(|n| seam.outputs.contains(n)).collect::<Vec<_>>();
    let (x, y) = (read(&s), read(&t));
    if s.bound.len() == t.bound.len() {
        let either = |seam: &Seam| (0..x.len()).filter(|i| x[*i] || y[*i]).map(|i| seam.bound[i]).collect();
        (s.outputs, t.outputs) = (either(&s), either(&t));
    } else {
        // Not the same statements: names tell. What only one of them gives
        // back stays, and tells them apart.
        let twin = |n: u32, of: &Seam| of.bound.iter().position(|m| word(a.0, n) == word(b.0, *m));
        let pairs: Vec<(usize, usize)> = (0..x.len()).filter_map(|i| Some((i, twin(s.bound[i], &t)?))).filter(|(i, j)| x[*i] || y[*j]).collect();
        let alone = |own: &[bool], seam: &Seam, taken: Vec<usize>| -> Vec<u32> {
            (0..own.len()).filter(|i| own[*i] && !taken.contains(i)).map(|i| seam.bound[i]).collect()
        };
        let left = alone(&x, &s, pairs.iter().map(|p| p.0).collect());
        let right = alone(&y, &t, pairs.iter().map(|p| p.1).collect());
        s.outputs = pairs.iter().map(|p| s.bound[p.0]).chain(left).collect();
        t.outputs = pairs.iter().map(|p| t.bound[p.1]).chain(right).collect();
    }
    let runs = [a.0.only(a.1.lines)?, b.0.only(b.1.lines)?];
    let ways = leaves(a.0, &runs[0]) || leaves(b.0, &runs[1]);
    Some([lift(a.0, &runs[0], &s, ways), lift(b.0, &runs[1], &t, ways)])
}

/// Can the lines be left before their end, for elsewhere than the next line?
fn leaves(text: &Text, run: &[NodeId]) -> bool {
    let tree = &text.tree;
    run.iter().flat_map(|r| tree.subtree(*r)).any(|n| match tree.node(n).kind {
        Kind::Break | Kind::Continue => true,
        // The last value of a function is a `Return` that starts where it does.
        Kind::Return => tree.child(n, Role::Value).is_none_or(|v| tree.node(v).start != tree.node(n).start),
        _ => false,
    })
}

/// Is the last of the lines the value of the block they end?
fn is_value(text: &Text, last: NodeId) -> bool {
    let (tree, node) = (&text.tree, text.tree.node(last));
    let up = |n: NodeId| text.parents.get(n as usize).copied().filter(|p| *p != NONE).unwrap_or(0);
    let value = matches!(node.kind, Kind::Name | Kind::This | Kind::Member | Kind::Index | Kind::Binary | Kind::Unary | Kind::Literal | Kind::Template | Kind::List | Kind::Tuple | Kind::Map | Kind::Composite);
    let ends = node.role == Role::Child && tree.children(text.parents[last as usize]).last() == Some(last);
    ends && match tree.lang {
        Lang::Rust => (value || node.kind == Kind::Call) && !text.source[node.end as usize..].trim_start().starts_with(';'),
        Lang::Ruby => value,
        // The block of an `if` that is read, not run.
        Lang::Kotlin => {
            let of = up(up(last));
            let of = if tree.node(of).kind == Kind::Case { up(of) } else { of };
            (value || node.kind == Kind::Call) && tree.node(of).is(flag::VALUED)
        }
        _ => false,
    }
}

fn word(text: &Text, id: u32) -> &str {
    text.record.text(id)
}

/// What the block reads of the functions around it, with where each one was
/// declared, in the order it reads them. Then what it only gives a value to,
/// though it was declared before: it may leave it as it was, and taken out of
/// its function it would write to a variable of everyone.
fn inputs(text: &Text, run: &[NodeId], seam: &Seam) -> Vec<(Sym, Option<NodeId>)> {
    let tree = &text.tree;
    let up = |n: &NodeId| Some(text.parents[*n as usize]).filter(|p| p != n && *p != NONE);
    let around: Vec<NodeId> = std::iter::successors(up(&run[0]), up).filter(|n| tree.node(*n).kind == Kind::Function).collect();
    let inside = |n: NodeId| run.iter().any(|r| tree.subtree(*r).contains(&n));
    let declared = |name: &str| {
        around.iter().flat_map(|f| tree.subtree(*f)).find(|n| {
            let node = tree.node(*n);
            let binds = node.kind == Kind::Param || node.kind == Kind::Name && node.role == Role::Target;
            binds && tree.name(*n) == name && !inside(*n)
        })
    };
    let known = |list: &[u32], name: &str| list.iter().any(|i| text.record.text(*i) == name);
    let (mut out, mut given): (Vec<(Sym, Option<NodeId>)>, Vec<_>) = Default::default();
    let mut seen: Vec<Sym> = Vec::new();
    for n in run.iter().flat_map(|r| tree.subtree(*r)).filter(|n| tree.node(*n).kind == Kind::Name) {
        let (name, sym) = (tree.name(n), tree.node(n).sym);
        // Where it comes first tells whose it is.
        if seen.contains(&sym) {
            continue;
        }
        seen.push(sym);
        if known(&seam.bound, name) && !known(&seam.inputs, name) {
            let own = |t: NodeId| tree.node(text.parents[t as usize]).kind == Kind::Let;
            let theirs = tree.node(n).role == Role::Target && !own(n);
            given.extend(declared(name).filter(|d| theirs && own(*d)).map(|d| (sym, Some(d))));
            continue;
        }
        let at = declared(name);
        if at.is_some() || known(&seam.inputs, name) {
            out.push((sym, at));
        }
    }
    out.append(&mut given);
    out
}

/// The tree of the file with one function more, and that function. `ways`: it
/// says how the lines were left, beside what they leave.
fn lift(text: &Text, run: &[NodeId], seam: &Seam, ways: bool) -> (Tree, NodeId) {
    let mut tree = text.tree.clone();
    let mut sym = |id: &u32| -> Sym {
        let name = text.record.text(*id);
        let known = tree.strings.iter().position(|s| s == name).unwrap_or(tree.strings.len());
        if known == tree.strings.len() {
            tree.strings.push(name.to_owned());
        }
        known as Sym
    };
    let inputs = inputs(text, run, seam);
    let outputs: Vec<Sym> = seam.outputs.iter().map(&mut sym).collect();
    let (start, end) = (text.tree.node(run[0]).start, text.tree.node(run[run.len() - 1]).end);
    let node = |kind, role, sym, size| Node { kind, role, op: Op::None, flags: 0, sym, size, start, end };

    // What the lines leave at `end`: a name that comes later has no value yet.
    let given = |name: Sym, end: u32| {
        let written = |n: NodeId| matches!(text.tree.node(n), Node { kind: Kind::Name, sym, start, .. } if *sym == name && *start < end);
        inputs.iter().any(|(s, _)| *s == name) || run.iter().any(|r| text.tree.subtree(*r).any(written))
    };
    let told = |way: &str, value: Option<NodeId>, end: u32, tree: &mut Tree| -> Vec<Node> {
        let mut parts = Vec::new();
        if ways {
            tree.strings.push(format!("\"{way}\""));
            parts.push(vec![Node { op: Op::Str, flags: flag::ADDED, ..node(Kind::Literal, Role::Child, tree.strings.len() as Sym - 1, 1) }]);
        }
        parts.extend(value.map(|v| text.tree.subtree(v).map(|n| *text.tree.node(n)).collect()));
        parts.extend(outputs.iter().filter(|s| given(**s, end)).map(|s| vec![node(Kind::Name, Role::Child, *s, 1)]));
        let single = parts.len() == 1;
        if single {
            parts[0][0].role = Role::Value;
        }
        let mut all = parts.concat();
        if !all.is_empty() {
            if !single {
                all.insert(0, node(Kind::Tuple, Role::Value, NONE, all.len() as u32 + 1));
            }
            all.insert(0, node(Kind::Return, Role::Child, NONE, all.len() as u32 + 1));
        }
        all
    };
    let value = run.last().copied().filter(|n| is_value(text, *n));
    let kept = &run[..run.len() - usize::from(value.is_some())];
    let mut body: Vec<Node> = Vec::new();
    for root in kept {
        let at = body.len();
        body.extend(text.tree.subtree(*root).map(|n| *text.tree.node(n)));
        // A loop outside the lines goes on, or stops, with what they leave.
        for n in text.tree.subtree(*root).rev().filter(|n| escapes(text, *n, *root)) {
            let way = if text.tree.node(n).kind == Kind::Break { "break" } else { "continue" };
            let mut said = told(way, None, text.tree.node(n).start, &mut tree);
            said[0].role = text.tree.node(n).role;
            let i = at + (n - root) as usize;
            let more = said.len() as u32 - 1;
            body[at..i].iter_mut().enumerate().filter(|(j, up)| at + j + up.size as usize > i).for_each(|(_, up)| up.size += more);
            body.splice(i..=i, said);
        }
    }
    let last = told("goes on after these lines", value, u32::MAX, &mut tree);
    let block = (1 + body.len() + last.len()) as u32;
    let at = tree.nodes.len() as NodeId;
    let mut params: Vec<Node> = Vec::new();
    for (name, declared) in &inputs {
        // Its type is written beside the name, or on the declaration.
        let holder = declared.map(|d| if text.tree.node(d).kind == Kind::Param { d } else { text.parents[d as usize] });
        let ty = holder.and_then(|h| text.tree.child(h, Role::Type)).map(|t| text.tree.subtree(t)).unwrap_or(0..0);
        let mut param = node(Kind::Param, Role::Param, *name, 1 + ty.len() as u32);
        // A local of the function around is no parameter a reader gave: mark
        // it, so a case lists the inputs and not it.
        if matches!(declared, Some(d) if text.tree.node(*d).kind != Kind::Param) {
            param.flags = flag::PRIVATE;
        }
        params.push(param);
        params.extend(ty.map(|n| *text.tree.node(n)));
    }
    let mut function = node(Kind::Function, Role::Child, NONE, 1 + params.len() as u32 + block);
    function.flags = flag::LAMBDA;
    tree.nodes.push(function);
    tree.nodes.extend(params);
    tree.nodes.push(node(Kind::Block, Role::Body, NONE, block));
    tree.nodes.extend(body);
    tree.nodes.extend(last);
    tree.nodes[0].size = tree.nodes.len() as u32;
    debug_assert_eq!(tree.check(), Ok(()));
    (tree, at)
}

/// Is `n` the `break` or the `continue` of a loop that holds `root`?
fn escapes(text: &Text, n: NodeId, root: NodeId) -> bool {
    let tree = &text.tree;
    let stops = |kind: Kind| match tree.node(n).kind {
        Kind::Break => matches!(kind, Kind::Loop | Kind::Switch | Kind::Function),
        Kind::Continue => matches!(kind, Kind::Loop | Kind::Function),
        _ => true,
    };
    let up = |id: &NodeId| Some(text.parents[*id as usize]).filter(|_| *id != root);
    !std::iter::successors(Some(n), up).any(|id| stops(tree.node(id).kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_takes_what_it_reads_and_returns_what_is_read_after() {
        let source = "def f(rows, limit):\n    skip = 2\n    total = 0\n    for row in rows:\n        if row > limit:\n            total += row\n    total = total * skip\n    print(total)\n";
        let text = Text::read("a.py", source.into()).expect("python");
        let steps = &text.record.units[1].steps;
        let first = (steps.0..steps.1).find(|s| text.record.steps[*s as usize].line == 3).expect("a statement");
        let last = (steps.0..steps.1).find(|s| text.record.steps[*s as usize].line == 8).expect("a statement");
        let place = Place { path: "a.py".into(), name: "f".into(), lines: (3, 7), unit: 1, steps: (first, last) };
        let run = text.only(place.lines).expect("whole statements");
        let (tree, f) = lift(&text, &run, &worth::seam(&text.record, 1, place.steps), false);
        assert_eq!(tree.check(), Ok(()));
        let params: Vec<&str> = tree.with_role(f, Role::Param).map(|p| tree.name(p)).collect();
        assert_eq!(params, ["rows", "limit", "skip"]);
        let body = tree.child(f, Role::Body).expect("a body");
        let last = tree.children(body).last().expect("a statement");
        assert_eq!(tree.dump(last), "(return value:(name \"total\"))");
    }

    #[test]
    fn a_case_from_blocks_lists_no_local_of_either() {
        let source = "def f(rows, limit):\n    skip = 2\n    total = 0\n    for row in rows:\n        if row > limit:\n            total += row - skip\n    return total\n\ndef g(rows, limit):\n    offset = 3\n    total = 0\n    for row in rows:\n        if row > limit:\n            total += row - offset\n            total += row\n    return total\n";
        let text = Text::read("a.py", source.into()).expect("python");
        let place = |unit: u32, lines: (u32, u32)| {
            let (from, to) = text.record.units[unit as usize].steps;
            let at = |line| (from..to).find(|s| text.record.steps[*s as usize].line == line).expect("a statement");
            Place { path: "a.py".into(), name: String::new(), lines, unit, steps: (at(lines.0), at(lines.1 + 1)) }
        };
        let (a, b) = (place(1, (4, 6)), place(2, (12, 15)));
        let [f, g] = both((&text, &a), (&text, &b)).expect("two blocks");
        let alike = sci_run::alike((&f.0, f.1), (&g.0, g.1), &sci_run::Budget::default(), 40);
        let (input, _, _, _) = alike.example.clone().expect("one differing world");
        assert!(input.contains("rows="), "{input}");
        assert!(!input.contains("skip=") && !input.contains("offset="), "{input}");
    }

    #[test]
    fn two_blocks_return_what_either_caller_reads() {
        let source = "def f(rows):\n    a = len(rows)\n    b = a + 1\n    print(a, b)\n\ndef g(lines):\n    c = len(lines)\n    d = c + 1\n    print(d)\n";
        let text = Text::read("a.py", source.into()).expect("python");
        let place = |unit: u32, lines: (u32, u32)| {
            let (from, to) = text.record.units[unit as usize].steps;
            let at = |line| (from..to).find(|s| text.record.steps[*s as usize].line == line).expect("a statement");
            Place { path: "a.py".into(), name: String::new(), lines, unit, steps: (at(lines.0), at(lines.1 + 1)) }
        };
        let (a, b) = (place(1, (2, 3)), place(2, (7, 8)));
        let [f, g] = both((&text, &a), (&text, &b)).expect("two blocks");
        assert!(matches!(sci_run::compare((&f.0, f.1), (&g.0, g.1), &sci_run::Budget::default()), sci_run::Verdict::Equal { .. }));
    }

    /// Two blocks of the first two functions of a file, compared.
    fn compared(path: &str, source: &str, lines: [(u32, u32); 2]) -> sci_run::Verdict {
        let text = Text::read(path, source.into()).expect("a file");
        let place = |lines: (u32, u32)| {
            let at = |line: u32| text.record.steps.iter().position(|s| s.line >= line).expect("a statement") as u32;
            let unit = (0..text.record.units.len()).rev().find(|u| (text.record.units[*u].steps.0..text.record.units[*u].steps.1).contains(&at(lines.0))).expect("a function");
            Place { path: path.into(), name: String::new(), lines, unit: unit as u32, steps: (at(lines.0), at(lines.1 + 1)) }
        };
        let (a, b) = (place(lines[0]), place(lines[1]));
        let [f, g] = both((&text, &a), (&text, &b)).expect("two blocks");
        assert_eq!((f.0.check(), g.0.check()), (Ok(()), Ok(())));
        sci_run::compare((&f.0, f.1), (&g.0, g.1), &sci_run::Budget { values: true, ..Default::default() })
    }

    #[test]
    fn how_the_lines_are_left_counts() {
        let equal = |v: &sci_run::Verdict| matches!(v, sci_run::Verdict::Equal { .. } | sci_run::Verdict::Mergeable { .. } | sci_run::Verdict::Same);
        let ruby = "def f(all, name)\n  one = all.find { |x| x.name == name }\n  return if one\n  render(name)\nend\n\ndef g(all, name)\n  one = all.find { |x| x.name == name }\n  one\n  render(name)\nend\n";
        let v = compared("a.rb", ruby, [(2, 3), (8, 9)]);
        assert!(!equal(&v), "{v:?}");
        let python = "def f(rows, most):\n    for row in rows:\n        n = row + 1\n        if n > most:\n            break\n        print(n)\n\ndef g(rows, most):\n    for row in rows:\n        n = row + 1\n        if n > most:\n            continue\n        print(n)\n";
        let v = compared("a.py", python, [(3, 5), (10, 12)]);
        assert!(!equal(&v), "{v:?}");
        let v = compared("a.py", &python.replace("continue", "break"), [(3, 5), (10, 12)]);
        assert!(equal(&v), "{v:?}");
    }

    #[test]
    fn what_was_declared_before_the_lines_is_no_variable_of_everyone() {
        let source = "void show(Map all) {\n  Item *base, *shared;\n  if (all.big()) {\n    base = new Item();\n    base->setText(0, all.name());\n    base->grow(all.size());\n    first->add(base);\n  } else {\n    shared = new Item();\n    shared->setText(0, all.name());\n    shared->grow(all.size());\n    second.append(shared, 4);\n  }\n}\n";
        let v = compared("a.cpp", source, [(4, 6), (9, 11)]);
        assert!(matches!(v, sci_run::Verdict::Equal { .. } | sci_run::Verdict::Same), "{v:?}");
        // `i` is declared by the lines, whatever another loop calls its own.
        let loops = "void show(Map all) {\n  for (int i = 0; i < 3; i++) start(i);\n  one.name = all.name();\n  for (int i = 0; i < 9; i++) check(one, i);\n  end();\n  two.name = all.name();\n  for (int i = 0; i < 9; i++) check(two, i);\n  end();\n}\n";
        let v = compared("a.cpp", loops, [(3, 4), (6, 7)]);
        assert!(matches!(v, sci_run::Verdict::Mergeable { .. } | sci_run::Verdict::Equal { .. }), "{v:?}");
        // Two members are not one variable.
        let v = compared("a.cpp", &source.replace("  Item *base, *shared;", ""), [(4, 6), (9, 11)]);
        assert!(!matches!(v, sci_run::Verdict::Equal { .. } | sci_run::Verdict::Same), "{v:?}");
    }

    #[test]
    fn a_part_of_the_lines_is_not_the_block() {
        let source = "def f(rows, on):\n    a = 1\n    b = len(rows)\n    if on:\n        print(a)\n        print(b)\n        print(rows)\n";
        let text = Text::read("a.py", source.into()).expect("python");
        assert!(text.only((2, 3)).is_some());
        assert!(text.only((5, 7)).is_some());
        assert!(text.only((3, 6)).is_none(), "the `if` is not whole");
        let text = Text::read("a.go", "package a\n\nfunc f(on bool) {\n\ta := 1\n\tif on {\n\t\tuse(a)\n\t\tuse(on)\n\t}\n}\n".into()).expect("go");
        assert!(text.only((4, 7)).is_some(), "only a brace is left out");
        assert!(text.only((4, 6)).is_none(), "a call is left out");
    }

    #[test]
    fn what_a_page_prints_outside_the_code_counts() {
        let source = "<?php f(); ?>\n<p class=\"a\">\n<?php out($x) ?>\n</p>\n<p class=\"b\">\n<?php out($x) ?>\n</p>\n";
        let text = Text::read("a.php", source.into()).expect("php");
        assert_eq!(text.page((2, 4)), ["<p", "class=\"a\">", "</p>"]);
        assert!(crate::pair::pages((&text, (2, 4)), (&text, (5, 7))).is_some());
        assert!(crate::pair::pages((&text, (3, 4)), (&text, (6, 7))).is_none());
    }
}
