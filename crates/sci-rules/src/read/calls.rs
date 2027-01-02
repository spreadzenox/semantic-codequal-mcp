//! What other languages write with brackets, Java, Kotlin and Swift write with a call:
//! `listOf("a", "b")`, `mapOf("a" to 1)`, `Map.of("a", 1)`, `"…".toRegex()`.
use super::*;

/// How a call lists what it holds.
#[derive(Clone, Copy, PartialEq)]
enum Holds {
    Each,
    /// A key, then its value.
    Turns,
}

impl Reader<'_> {
    fn holds(&self, id: NodeId) -> Option<Holds> {
        let tree = self.tree;
        let callee = tree.child(id, Role::Callee).filter(|_| matches!(tree.lang, Lang::Java | Lang::Kotlin))?;
        let (name, of) = (tree.name(callee), tree.child(callee, Role::Object).map(|o| tree.name(o)));
        match (of, name) {
            (None, _) => (name.ends_with("Of") && ["list", "set", "array", "map", "sequence", "List", "Set", "Array", "Map"].iter().any(|w| name[..name.len() - 2].ends_with(w))).then_some(Holds::Each),
            (Some("Map" | "ImmutableMap"), "of") => Some(Holds::Turns),
            (Some("Map" | "ImmutableMap"), "ofEntries") | (Some("Arrays"), "asList") | (Some("List" | "Set" | "Stream" | "EnumSet" | "ImmutableList" | "ImmutableSet"), "of") => Some(Holds::Each),
            _ => None,
        }
    }

    fn arguments(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.tree.with_role(id, Role::Arg)
    }

    /// A table written with a call.
    pub(super) fn called(&self, id: NodeId, out: &mut Facts) {
        match self.holds(id) {
            Some(Holds::Each) => self.entries(id, self.arguments(id), out),
            Some(Holds::Turns) => {
                let all: Vec<NodeId> = self.arguments(id).take(MOST).collect();
                let items = all.chunks_exact(2).filter_map(|two| Some(Item { key: self.constant(two[0])?, value: self.value(two[1], 1) }));
                let items: Vec<Item> = items.collect();
                if 2 * items.len() > all.len() / 2 {
                    self.push(id, Shape::Map, items, out);
                }
            }
            None => {}
        }
    }

    /// `"a" to 1`, `Pair("a", 1)`, `Map.entry("a", 1)`
    pub(super) fn two(&self, id: NodeId) -> Option<Item> {
        let tree = self.tree;
        let callee = tree.child(id, Role::Callee).filter(|_| matches!(tree.lang, Lang::Java | Lang::Kotlin))?;
        let mut given = self.arguments(id);
        let (key, value) = match tree.name(callee) {
            "to" => (tree.child(callee, Role::Object)?, given.next()?),
            "Pair" | "entry" => (given.next()?, given.next()?),
            _ => return None,
        };
        Some(Item { key: self.constant(key)?, value: self.value(value, 1) })
    }

    /// The constants of a list given as one value.
    pub(super) fn joined(&self, id: NodeId, depth: u32) -> Option<String> {
        let each = self.holds(id) == Some(Holds::Each);
        let parts: Option<Vec<String>> = self.arguments(id).filter(|_| each).map(|a| self.value(a, depth + 1)).collect();
        parts.map(|p| p.join(" ")).filter(|p| !p.is_empty())
    }

    /// The text of `NSRegularExpression(pattern: "…")` or `"…".toRegex()`.
    pub(super) fn regular(&self, id: NodeId) -> Option<NodeId> {
        let tree = self.tree;
        let callee = tree.child(id, Role::Callee)?;
        match (tree.lang, tree.name(callee)) {
            (Lang::Kotlin, "toRegex") => tree.child(callee, Role::Object),
            (Lang::Swift, "NSRegularExpression") => self.arguments(id).find(|a| tree.name(*a) == "pattern").and_then(|a| tree.child(a, Role::Value)),
            _ => None,
        }
    }

    /// Whether a call anchors the pattern it is given at both ends, as a
    /// full match does. The pattern may come in through a name that holds
    /// it, compiled or plain.
    pub(super) fn anchored(&self, id: NodeId) -> bool {
        let (start, end) = (self.tree.node(id).start, self.tree.node(id).end);
        let inside = |part: NodeId| {
            let n = self.tree.node(part);
            start >= n.start && end <= n.end
        };
        let given = |call: NodeId| {
            if !self.whole_call(call) {
                return false;
            }
            let callee = self.tree.child(call, Role::Callee).unwrap_or(NONE);
            callee != NONE
                && (self.tree.with_role(call, Role::Arg).next().is_some_and(|a| inside(a))
                    || self.tree.child(callee, Role::Object).is_some_and(|o| inside(o)))
        };
        if self.up(id).take(10).any(|a| self.tree.node(a).kind == Kind::Call && given(a)) {
            return true;
        }
        let Some((name, key, by_function)) = self.bound(id) else { return false };
        (0..self.tree.nodes.len() as NodeId).any(|call| {
            if self.tree.node(call).kind != Kind::Call || !self.whole_call(call) {
                return false;
            }
            let here = if by_function {
                self.enclosing(call, Kind::Function)
            } else {
                self.enclosing(call, Kind::Class)
            };
            (key.is_none() && !by_function || here == key) && self.named_in(call, &name)
        })
    }

    fn whole_call(&self, call: NodeId) -> bool {
        let name = self.tree.child(call, Role::Callee).map_or("", |c| self.tree.name(c));
        match name {
            "fullmatch" | "wholeMatch" => true,
            "matches" => matches!(self.tree.lang, Lang::Java | Lang::Kotlin),
            _ => false,
        }
    }

    fn enclosing(&self, id: NodeId, kind: Kind) -> Option<NodeId> {
        self.up(id).find(|a| self.tree.node(*a).kind == kind)
    }

    /// The name that holds `id`, and the function or class its uses must share.
    fn bound(&self, id: NodeId) -> Option<(String, Option<NodeId>, bool)> {
        let (mut cur, mut steps) = (id, 0);
        while steps < 24 {
            steps += 1;
            let above = self.parents[cur as usize];
            if above == NONE {
                return None;
            }
            let node = self.tree.node(above);
            if matches!(node.kind, Kind::Let | Kind::Assign) && self.tree.node(cur).role == Role::Value {
                let name = self.tree.child(above, Role::Target).map_or("", |t| self.tree.name(t));
                if name.is_empty() {
                    return None;
                }
                return Some(match self.enclosing(above, Kind::Function) {
                    Some(f) => (name.to_owned(), Some(f), true),
                    None => (name.to_owned(), self.enclosing(above, Kind::Class), false),
                });
            }
            if matches!(node.kind, Kind::Function | Kind::Class) {
                return None;
            }
            cur = above;
        }
        None
    }

    fn named_in(&self, call: NodeId, name: &str) -> bool {
        let callee = self.tree.child(call, Role::Callee).unwrap_or(NONE);
        let mut parts: Vec<NodeId> = self.tree.with_role(call, Role::Arg).take(1).collect();
        if callee != NONE {
            parts.extend(self.tree.child(callee, Role::Object));
        }
        parts.iter().flat_map(|p| self.tree.subtree(*p)).any(|n| self.tree.node(n).kind == Kind::Name && self.tree.name(n) == name)
    }

    /// Whether what a text is given to reads it as a pattern: also `name.matches("…")`
    /// and `name.range(of: "…", options: .regularExpression)`.
    pub(super) fn matched(&self, id: NodeId, text: &str) -> bool {
        let tree = self.tree;
        let Some(call) = self.up(id).take(2).find(|p| tree.node(*p).kind == Kind::Call) else { return false };
        let named = |a: NodeId| tree.subtree(a).any(|n| tree.name(n) == "regularExpression");
        let first = || tree.child(call, Role::Arg) == Some(id);
        self.regular(call) == Some(id)
            || match tree.lang {
                Lang::Java => first() && text.contains(['\\', '[', '(', '^', '+', '*']) && tree.child(call, Role::Callee).is_some_and(|c| matches!(tree.name(c), "matches" | "replaceAll" | "replaceFirst" | "split")),
                Lang::Swift => tree.child(call, Role::Arg).is_some_and(|a| tree.name(a) == "of" && tree.child(a, Role::Value) == Some(id)) && self.arguments(call).any(named),
                _ => false,
            }
    }
}

#[cfg(test)]
mod tests {
    use crate::facts::{Facts, Shape, Text};

    fn facts(path: &str, source: &str) -> Facts {
        crate::facts(path, source).expect("read")
    }

    fn tables(path: &str, source: &str) -> Vec<(String, Shape, Vec<(String, Option<String>)>)> {
        facts(path, source).tables.into_iter().map(|t| (t.name, t.shape, t.items.into_iter().map(|i| (i.key, i.value)).collect())).collect()
    }

    fn pairs(list: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        list.iter().map(|(k, v)| (k.to_string(), v.map(str::to_owned))).collect()
    }

    #[test]
    fn a_call_that_lists_is_a_table() {
        let set = pairs(&[("red", None), ("blue", None)]);
        let map = pairs(&[("red", Some("1")), ("blue", Some("2"))]);
        for (path, source, shape, items) in [
            ("A.kt", "val HUES = listOf(\"red\", \"blue\")\n", Shape::Set, &set),
            ("A.kt", "val HUES = mutableSetOf(\"red\", \"blue\")\n", Shape::Set, &set),
            ("A.kt", "val HUES = mapOf(\"red\" to 1, \"blue\" to 2)\n", Shape::Map, &map),
            ("A.kt", "val HUES = listOf(Pair(\"red\", 1), \"blue\" to 2)\n", Shape::Map, &map),
            ("A.java", "class A { static final List<String> HUES = List.of(\"red\", \"blue\"); }\n", Shape::Set, &set),
            ("A.java", "class A { static final List<String> HUES = Arrays.asList(\"red\", \"blue\"); }\n", Shape::Set, &set),
            ("A.java", "class A { static final Map<String, Integer> HUES = Map.of(\"red\", 1, \"blue\", 2); }\n", Shape::Map, &map),
            ("A.java", "class A { static final Map<String, Integer> HUES = Map.ofEntries(Map.entry(\"red\", 1), entry(\"blue\", 2)); }\n", Shape::Map, &map),
        ] {
            assert_eq!(tables(path, source), [("HUES".to_owned(), shape, items.clone())], "{source}");
        }
        // Another function, and another language.
        assert!(tables("A.kt", "val A = pick(\"red\", \"blue\")\n").is_empty());
        assert!(tables("a.ts", "const A = listOf(\"red\", \"blue\");\n").is_empty());
    }

    #[test]
    fn a_pattern_is_known_by_what_reads_it() {
        for (path, source) in [
            ("A.kt", "fun a(s: String) = \"^[a-z]+@shop$\".toRegex().matches(s)\n"),
            ("A.java", "class A { boolean a(String s) { return s.matches(\"^[a-z]+@shop$\"); } }\n"),
            ("A.swift", "func a() { let r = try! NSRegularExpression(pattern: \"^[a-z]+@shop$\"); use(r) }\n"),
            ("A.swift", "func a(s: String) -> Bool { s.range(of: \"^[a-z]+@shop$\", options: .regularExpression) != nil }\n"),
        ] {
            assert!(facts(path, source).said.iter().any(|s| s.kind == Text::Pattern && s.text == "^[a-z]+@shop$"), "{source}");
        }
        let named = facts("A.swift", "let MAIL = try! NSRegularExpression(pattern: \"^[a-z]+@shop$\")\n").named;
        assert!(named.iter().any(|n| n.kind == Text::Pattern), "{named:?}");
    }
}
