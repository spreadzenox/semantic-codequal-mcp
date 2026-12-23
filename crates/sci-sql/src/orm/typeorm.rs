use super::*;

fn decorators(node: Node) -> Vec<Node> {
    children(node)
        .into_iter()
        .filter(|n| n.kind() == "decorator")
        .filter_map(|n| n.named_child(0))
        .collect()
}
fn strings(text: &str, n: Node) -> Result<Vec<String>, SqlError> {
    if n.kind() != "array" {
        return Err(SqlError::Unsupported);
    }
    children(n)
        .into_iter()
        .map(|n| literal(text, n).ok_or(SqlError::Unsupported))
        .collect()
}
fn flag(text: &str, n: Node, key: &str) -> bool {
    option(text, n, key).is_some_and(|v| raw(text, v) == "true")
}
fn named(text: &str, n: Node, key: &str) -> Result<Option<String>, SqlError> {
    option(text, n, key)
        .map(|v| literal(text, v).ok_or(SqlError::Unsupported))
        .transpose()
}
pub fn extract(schema: &mut Schema, text: &str, span: Span) -> Result<(), SqlError> {
    let tree = parse(text, tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into())?;
    for class in find(tree.root_node(), "class_declaration") {
        let mut model = Model::default();
        let mut id = None;
        let mut attrs = decorators(class);
        if let Some(export) = class.parent().filter(|p| p.kind() == "export_statement") {
            attrs.extend(decorators(export))
        }
        for d in attrs {
            let a = args(d);
            let opts = a.iter().find(|n| n.kind() == "object");
            match call(text, d) {
                "Entity" => {
                    let mut name = None;
                    let mut namespace = String::new();
                    if let Some(o) = opts {
                        name = named(text, *o, "name")?;
                        namespace = named(text, *o, "schema")?.unwrap_or_default();
                    }
                    if let Some(first) = a.first().filter(|n| n.kind() != "object") {
                        name = Some(literal(text, *first).ok_or(SqlError::Unsupported)?)
                    }
                    let name = name.unwrap_or_else(|| {
                        let mut s = String::new();
                        for c in raw(text, class.child_by_field_name("name").unwrap()).chars() {
                            if !s.is_empty() && c.is_uppercase() {
                                s.push('_')
                            }
                            s.extend(c.to_lowercase());
                        }
                        s
                    });
                    id = Some(TableId { namespace, name })
                }
                "Index" | "Unique" => {
                    if let Some(array) = a
                        .iter()
                        .find(|n| n.kind() == "array")
                        .filter(|_| !opts.is_some_and(|o| option(text, *o, "where").is_some()))
                    {
                        model.keys.push((
                            strings(text, *array)?,
                            call(text, d) == "Unique"
                                || opts.is_some_and(|o| flag(text, *o, "unique")),
                            false,
                        ))
                    } else {
                        model.incomplete = true
                    }
                }
                _ => {}
            }
        }
        let Some(id) = id else { continue };
        for field in children(class.child_by_field_name("body").unwrap())
            .into_iter()
            .filter(|n| n.kind() == "public_field_definition")
        {
            let mut col = false;
            let mut primary = false;
            let mut idx = false;
            let mut unique = false;
            let mut name = None;
            for d in decorators(field) {
                let opts = args(d).into_iter().find(|n| n.kind() == "object");
                match call(text, d) {
                    "PrimaryColumn" | "PrimaryGeneratedColumn" | "Column" => {
                        col = true;
                        primary = call(text, d) != "Column";
                        if let Some(o) = opts {
                            name = named(text, o, "name")?;
                            unique |= flag(text, o, "unique")
                        }
                    }
                    "Index" | "Unique" => {
                        if opts.is_some_and(|o| option(text, o, "where").is_some()) {
                            model.incomplete = true;
                            continue;
                        }
                        idx = true;
                        unique |= call(text, d) == "Unique"
                            || opts.is_some_and(|o| flag(text, o, "unique"))
                    }
                    _ => {}
                }
            }
            if col {
                let logical = raw(
                    text,
                    field
                        .child_by_field_name("name")
                        .ok_or(SqlError::Unsupported)?,
                );
                model.column(logical, name, primary, idx, unique)
            }
        }
        model.finish(schema, id, &span);
    }
    for c in find(tree.root_node(), "call_expression") {
        if !c
            .child_by_field_name("function")
            .is_some_and(|f| raw(text, f) == "queryRunner.createIndex")
        {
            continue;
        }
        let a = args(c);
        let [table, index] = a.as_slice() else {
            return Err(SqlError::Unsupported);
        };
        let name = literal(text, *table).ok_or(SqlError::Unsupported)?;
        let (ns, n) = name.split_once('.').unwrap_or(("", &name));
        let id = TableId {
            namespace: ns.into(),
            name: n.into(),
        };
        let t = schema
            .0
            .entry(id.clone())
            .or_insert_with(|| Table::new(&id, false));
        let obj = if index.kind() == "new_expression" {
            args(*index).first().copied().ok_or(SqlError::Unsupported)?
        } else {
            *index
        };
        let cols = strings(
            text,
            option(text, obj, "columnNames").ok_or(SqlError::Unsupported)?,
        )?;
        if !t.complete {
            t.columns.extend(cols.iter().cloned())
        }
        if option(text, obj, "where").is_some() {
            t.complete = false;
            continue;
        }
        t.add(cols, flag(text, obj, "isUnique"), false, span.clone())
    }
    Ok(())
}
