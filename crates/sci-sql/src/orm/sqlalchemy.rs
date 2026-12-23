use super::*;

pub fn extract(schema: &mut Schema, text: &str, span: Span) -> Result<(), SqlError> {
    let tree = parse(text, tree_sitter_python::LANGUAGE.into())?;
    for class in find(tree.root_node(), "class_definition") {
        let mut model = Model::default();
        let mut name = None;
        let mut namespace = String::new();
        let Some(body) = class.child_by_field_name("body") else {
            continue;
        };
        for stmt in children(body) {
            if stmt.kind() != "expression_statement" {
                continue;
            }
            let Some(a) = stmt.named_child(0) else {
                continue;
            };
            let (Some(left), Some(rhs)) = (
                a.child_by_field_name("left"),
                a.child_by_field_name("right"),
            ) else {
                continue;
            };
            let field = raw(text, left);
            match field {
                "__tablename__" => name = Some(literal(text, rhs).ok_or(SqlError::Unsupported)?),
                "__table_args__" => {
                    for d in find(rhs, "dictionary") {
                        if let Some(v) = option(text, d, "schema") {
                            namespace = literal(text, v).ok_or(SqlError::Unsupported)?
                        }
                    }
                    for c in find(rhs, "call") {
                        let index = call(text, c) == "Index";
                        if !index && call(text, c) != "UniqueConstraint" {
                            model.incomplete = true;
                            continue;
                        }
                        let mut unique = !index;
                        let mut keys = vec![];
                        let mut valid = true;
                        for arg in args(c).into_iter().skip(usize::from(index)) {
                            if arg.kind() == "keyword_argument" {
                                let kw = arg.child_by_field_name("name").map(|k| raw(text, k));
                                match kw {
                                    Some("unique") => {
                                        unique = arg
                                            .child_by_field_name("value")
                                            .is_some_and(|v| raw(text, v) == "True")
                                    }
                                    Some("name") => {}
                                    _ => valid = false,
                                }
                            } else if let Some(s) = literal(text, arg) {
                                keys.push(s)
                            } else if arg.kind() == "identifier" {
                                keys.push(raw(text, arg).into())
                            } else {
                                valid = false
                            }
                        }
                        if valid {
                            model.keys.push((keys, unique, false))
                        } else {
                            model.incomplete = true
                        }
                    }
                }
                _ if matches!(call(text, rhs), "Column" | "mapped_column") => {
                    let Some(params) = rhs.child_by_field_name("arguments") else {
                        continue;
                    };
                    let flag = |k| option(text, params, k).is_some_and(|v| raw(text, v) == "True");
                    let physical = option(text, params, "name")
                        .or_else(|| params.named_child(0).filter(|n| n.kind() == "string"))
                        .map(|n| literal(text, n).ok_or(SqlError::Unsupported))
                        .transpose()?;
                    model.column(
                        field,
                        physical,
                        flag("primary_key"),
                        flag("index"),
                        flag("unique"),
                    )
                }
                _ => {}
            }
        }
        if let Some(name) = name {
            model.finish(schema, TableId { namespace, name }, &span)
        }
    }
    Ok(())
}
