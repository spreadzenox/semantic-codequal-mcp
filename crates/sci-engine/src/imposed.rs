//! Short methods that a class or an interface asks of each of its kinds: `getName()`,
//! `body`, `onCreate()`. That they look alike says what was asked, not that one was
//! copied from the other. Only Java, Kotlin and Swift write that a method overrides.
use crate::copies::Place;
use sci_dup::Level;

/// Steps after which two methods have something to share: of the same shape, or of the same job in other words.
const SHORT: (u32, u32) = (3, 6);

/// Whether a line above, or its own, says that the function `name` which starts about `line` overrides another.
fn overrides(source: &str, line: u32, name: &str) -> bool {
    let from = (line as usize).saturating_sub(1);
    let lines: Vec<&str> = source.lines().map(str::trim).collect();
    let marks = |l: &&&str| l.starts_with('@') || l.is_empty();
    let Some(own) = lines.iter().enumerate().skip(from).take(8).find(|(_, l)| !l.starts_with('@') && l.contains(name)).map(|(n, _)| n) else { return false };
    lines[own].split(|c: char| !c.is_alphanumeric() && c != '@').any(|w| w == "override" || w == "@Override") || lines[..own].iter().rev().take_while(marks).any(|l| l.starts_with("@Override"))
}

/// Whether these places are one method, asked of several classes, that each writes in a few steps of its own.
pub(crate) fn imposed(level: Level, steps: u32, places: &[Place], source: impl Fn(&str) -> Option<String>) -> bool {
    let last = |p: &Place| p.name.rsplit('.').next().unwrap_or("").to_owned();
    let (first, name) = (&places[0], last(&places[0]));
    let ours = |p: &Place| [".java", ".kt", ".swift"].iter().any(|e| p.path.ends_with(e));
    let short = match level {
        Level::Shape => SHORT.0,
        Level::Job | Level::Block => SHORT.1,
        _ => return false,
    };
    steps <= short
        && !name.is_empty()
        && places.iter().all(|p| ours(p) && last(p) == name)
        && places.iter().skip(1).any(|p| p.path != first.path)
        && places.iter().all(|p| source(&p.path).is_some_and(|s| overrides(&s, p.lines.0, &name)))
}

#[cfg(test)]
mod tests {
    use super::{imposed, overrides};
    use crate::copies::Place;
    use sci_dup::Level;

    #[test]
    fn what_an_interface_asks_of_each_is_no_copy() {
        let source = |path: &str| Some(format!("class {} : Shape {{\n    override fun area() = side * side\n    fun other() = area()\n}}\n", path.trim_end_matches(".kt")));
        let at = |path: &str, name: &str, line| Place { path: path.into(), name: name.into(), lines: (line, line), unit: 0, steps: (0, 1) };
        let two = [at("A.kt", "area", 2), at("B.kt", "area", 2)];
        assert!(imposed(Level::Shape, 1, &two, source) && imposed(Level::Job, 5, &two, source));
        // The same text is a copy whoever asked for it, and so is what takes many steps.
        assert!(!imposed(Level::Exact, 1, &two, source) && !imposed(Level::Shape, 4, &two, source));
        assert!(!imposed(Level::Shape, 1, &[at("A.kt", "other", 3), at("B.kt", "other", 3)], source));
        assert!(!imposed(Level::Shape, 1, &[at("A.kt", "area", 2), at("A.kt", "area", 2)], source));
    }

    #[test]
    fn a_method_says_that_it_overrides() {
        let java = "class A {\n    @Override\n    @Nullable\n    public String name() {\n        return \"a\";\n    }\n\n    public String other() {\n        return name();\n    }\n}\n";
        assert!(overrides(java, 2, "name") && overrides(java, 4, "name") && !overrides(java, 8, "other"));
        let kotlin = "class A : B {\n    override suspend fun name() = \"a\"\n    fun other() = name()\n}\n";
        assert!(overrides(kotlin, 2, "name") && !overrides(kotlin, 3, "other"));
    }
}
