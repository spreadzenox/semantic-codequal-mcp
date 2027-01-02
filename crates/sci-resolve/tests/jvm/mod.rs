//! Small projects of Java and Kotlin, and who the marked call reaches.
use sci_resolve::{read, Project, Target};

/// The target of the call that ends before `/*?*/`, with its parameters as written.
pub fn said(files: &[(&str, &str)]) -> String {
    let read = |(path, source): &(&str, &str)| read(&sci_langs::read(path, source).expect("an adapter"), source, path, "", path.starts_with("lib/"));
    let mut p = Project::new(files.iter().map(read).collect());
    let answers = p.resolve();
    let (unit, end) = files.iter().enumerate().find_map(|(i, f)| Some((i, f.1.find("/*?*/")?))).expect("a mark");
    let before = |span: (u32, u32)| files[unit].1.get(span.1 as usize..end).is_some_and(|s| s.trim().is_empty());
    let site = p.units[unit].calls.iter().position(|c| before(c.span)).expect("a call before the mark");
    let target = &answers[unit][site].target;
    let Target::Function(id) = target else { return p.name(target) };
    // The parameters, as written.
    let decl = &p.units[id.unit as usize].functions[id.item as usize];
    let span = decl.span;
    let text = &files[id.unit as usize].1[span.0 as usize..span.1 as usize];
    // A member the language writes itself has no written parameter list:
    // its span is a point where it is written, and its declared parameters are told.
    let Some(open) = text.find('(') else {
        let params: Vec<&str> = decl.params.iter().map(|q| &*q.name).collect();
        return format!("{}({})", p.name(target), params.join(", "));
    };
    let text = &text[open..];
    format!("{}{}", p.name(target), &text[..=text.find(')').expect("a closing parenthesis")])
}
