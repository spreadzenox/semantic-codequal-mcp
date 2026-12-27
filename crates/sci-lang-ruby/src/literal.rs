//! Literals, strings with holes and containers.
use crate::{named, Reader};
use sci_uast::{ts, Cx, Kind, Op, Role};

impl Reader<'_> {
    /// Emit `node` if it is a literal or a container.
    pub(crate) fn literal(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, role: Role) -> bool {
        let op = match node.kind() {
            "integer" => Op::Int,
            "float" | "rational" | "complex" => Op::Float,
            "true" | "false" => Op::Bool,
            "nil" => Op::Null,
            "simple_symbol" | "hash_key_symbol" => Op::Symbol,
            // `?a` is a string of one character.
            "character" => Op::Str,
            "string" | "chained_string" | "bare_string" => {
                self.text(cx, node, node, role, Op::Str);
                return true;
            }
            "delimited_symbol" | "bare_symbol" => {
                self.text(cx, node, node, role, Op::Symbol);
                return true;
            }
            "regex" => {
                self.text(cx, node, node, role, Op::Regex);
                return true;
            }
            "subshell" => {
                self.shell(cx, node, node, role);
                return true;
            }
            "heredoc_beginning" => {
                let body = self.heredocs.get(&node.start_byte()).copied();
                let content = body.unwrap_or(node);
                if cx.text(node).contains('`') {
                    self.shell(cx, node, content, role);
                } else {
                    self.text(cx, node, content, role, Op::Str);
                }
                return true;
            }
            "array" => {
                cx.open(Kind::List, role, node);
                self.arguments(cx, &named(node), Role::Child, false);
                cx.close();
                return true;
            }
            "string_array" | "symbol_array" => {
                self.node(cx, Kind::List, node, role, Role::Child);
                return true;
            }
            "hash" => {
                self.node(cx, Kind::Map, node, role, Role::Child);
                return true;
            }
            "pair" => {
                self.pair(cx, node, role, Kind::Entry);
                return true;
            }
            _ => return false,
        };
        cx.literal(role, node, op);
        true
    }

    /// `` `ls` `` calls the method named "`".
    fn shell(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, content: ts::Node<'_>, role: Role) {
        cx.open(Kind::Call, role, node);
        let start = node.start_byte();
        cx.b.leaf(Kind::Name, Role::Callee, start, start + 1, "`");
        self.text(cx, node, content, Role::Arg, Op::Str);
        cx.close();
    }

    /// `content` is `node`, except for a heredoc, whose text is elsewhere.
    fn text(&self, cx: &mut Cx<'_>, node: ts::Node<'_>, content: ts::Node<'_>, role: Role, op: Op) {
        let strings = if content.kind() == "chained_string" {
            named(content)
        } else {
            vec![content]
        };
        let holes: Vec<_> = strings
            .into_iter()
            .flat_map(named)
            .filter(|n| n.kind() == "interpolation")
            .collect();
        let kind = if holes.is_empty() {
            Kind::Literal
        } else {
            Kind::Template
        };
        let id = cx.open(kind, role, node);
        if content == node {
            let text = cx.text(node);
            cx.name(id, text);
        } else {
            let text = format!("{}{}", cx.text(node), cx.text(content));
            cx.name(id, &text);
        }
        if op != Op::Str || kind == Kind::Literal {
            cx.op(id, op);
        }
        for hole in holes {
            if !named(hole).is_empty() {
                self.branch(cx, Some(hole), hole, Role::Part, crate::Use::Value);
            }
        }
        cx.close();
    }
}
