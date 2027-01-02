//! The interpreter against the languages themselves: the same functions, on
//! the same inputs, give the same answers. Languages whose toolchain is not
//! installed are checked against one whose functions mean the same.
use sci_run::{run, Budget, Outcome, Value};
use std::collections::BTreeMap;
use std::process::Command;

/// Name, kinds of its parameters. `I` integer, `L` integers, `S` text, `T` texts.
const FUNCTIONS: &[(&str, &str)] = &[
    ("sum_positive", "L"),
    ("find_index", "LI"),
    ("classify", "I"),
    ("has_duplicate_of", "L"),
    ("join_names_of", "TS"),
    ("read_or_default", "SS"),
    ("clamp", "III"),
    ("twice_of", "I"),
    ("div_mod", "II"),
    ("bits", "II"),
    ("reverse_text", "S"),
    ("unique_sorted", "L"),
    ("tally", "T"),
    ("collatz", "I"),
    ("initials", "T"),
    ("around", "SS"),
    ("pair_sum", "LI"),
    ("counter", "I"),
    ("last_three", "L"),
    ("grade", "I"),
    ("count_letter", "SS"),
    ("text_length", "S"),
    ("digits", "I"),
];
const INPUTS: usize = 200;

struct Random(u64);

impl Random {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
    fn value(&mut self, kind: char) -> Value {
        match kind {
            // Small numbers meet more often; `classify` needs the others.
            'I' if self.below(2) == 0 => Value::Int(self.below(7) as i128 - 2),
            'I' => Value::Int(self.below(200) as i128 - 60),
            'S' => {
                let n = self.below(6);
                Value::Str((0..n).map(|_| ["a", "b", "x", "A", " ", "ab", ",", "7"][self.below(8) as usize]).collect())
            }
            'L' => Value::List((0..self.below(6)).map(|_| Value::Int(self.below(9) as i128 - 2)).collect()),
            _ => Value::List((0..self.below(5)).map(|_| self.value('S')).collect()),
        }
    }
}

/// The value as source code of `lang`.
fn literal(v: &Value, kind: char, lang: &str) -> String {
    let all = |v: &Value, kind: char| match v {
        Value::List(items) => items.iter().map(|i| literal(i, kind, lang)).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    };
    match (kind, lang) {
        ('I', _) => match v {
            Value::Int(i) => i.to_string(),
            _ => String::new(),
        },
        ('S', _) => match v {
            Value::Str(s) => format!("\"{s}\""),
            _ => String::new(),
        },
        ('L', "c") => {
            let Value::List(items) = v else { return String::new() };
            format!("(int[]){{{}}}, {}", if items.is_empty() { "0".into() } else { all(v, 'I') }, items.len())
        }
        ('L', "cpp") => format!("std::vector<int>{{{}}}", all(v, 'I')),
        ('T', "cpp") => format!("std::vector<std::string>{{{}}}", all(v, 'S')),
        ('L', "rs") => format!("&[{}]", all(v, 'I')),
        ('T', "rs") => format!("&[{}]", all(v, 'S')),
        ('L', _) => format!("[{}]", all(v, 'I')),
        _ => format!("[{}]", all(v, 'S')),
    }
}

/// Print every call, one line each, with the real language.
fn native(lang: &str, source: &str, calls: &[String], dir: &std::path::Path) -> Option<Vec<String>> {
    let wrap = |open: &str, close: &str| calls.iter().map(|c| format!("{open}{c}{close}\n")).collect::<String>();
    let program = match lang {
        "py" => format!("{source}\nimport json\n{}", wrap("print(json.dumps(", "))")),
        "js" => format!("{source}\n{}", wrap("console.log(JSON.stringify(", "));")),
        "c" => format!(
            "#include <stdio.h>\n{source}\nstatic void put_i(int i) {{ printf(\"%d\\n\", i); }}\n\
             static void put_s(const char *s) {{ printf(\"\\\"%s\\\"\\n\", s); }}\n\
             #define put(x) _Generic((x), int: put_i, const char *: put_s)(x)\nint main(void) {{\n{}return 0; }}",
            wrap("put(", ");")
        ),
        "cpp" => format!(
            "#include <iostream>\n{source}\nstatic void put(int i) {{ std::cout << i << \"\\n\"; }}\n\
             static void put(const std::string &s) {{ std::cout << '\"' << s << \"\\\"\\n\"; }}\nint main() {{\n{}}}",
            wrap("put(", ");")
        ),
        "rs" => format!("{source}\nfn main() {{\n{}}}", wrap("println!(\"{:?}\", ", ");")),
        _ => return None,
    };
    let file = dir.join(format!("run.{lang}"));
    let binary = dir.join(format!("run_{lang}"));
    std::fs::write(&file, program).ok()?;
    let compiler = match lang {
        "c" => Some(("gcc", vec!["-w", "-std=c11"])),
        "cpp" => Some(("g++", vec!["-w", "-std=c++17"])),
        "rs" => Some(("rustc", vec!["--edition=2021", "-Awarnings"])),
        _ => None,
    };
    let out = match compiler {
        Some((tool, flags)) => {
            let built = Command::new(tool).args(flags).arg("-o").arg(&binary).arg(&file).output().ok()?;
            assert!(built.status.success(), "{lang}: {}", String::from_utf8_lossy(&built.stderr));
            Command::new(&binary).output().ok()?
        }
        None => Command::new(if lang == "py" { "python3" } else { "node" }).arg(&file).output().ok()?,
    };
    assert!(out.status.success(), "{lang}: {}", String::from_utf8_lossy(&out.stderr));
    Some(String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).collect())
}

fn written(out: &Outcome) -> String {
    match out {
        Outcome::Returned(Value::Int(i)) => i.to_string(),
        Outcome::Returned(Value::Float(f)) => f.to_string(),
        Outcome::Returned(Value::Str(s)) => format!("\"{s}\""),
        Outcome::Returned(Value::Bool(b)) => b.to_string(),
        other => format!("{other:?}"),
    }
}

#[test]
fn the_interpreter_answers_like_the_languages() {
    let dir = std::env::temp_dir().join(format!("sci-run-oracle-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut answers: BTreeMap<(&str, &str), Vec<String>> = BTreeMap::new();
    let mut wrong = Vec::new();
    // Those with a toolchain first: the others are compared with them.
    for (lang, like) in [
        ("py", ""), ("js", ""), ("rs", ""), ("c", ""), ("cpp", ""), ("ts", "js"), ("go", "rs"), ("cs", "rs"), ("java", "rs"), ("kt", "rs"), ("swift", "rs"), ("php", "rs"), ("rb", "py"),
    ] {
        let source = std::fs::read_to_string(format!("{}/tests/oracle/oracle.{lang}", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let tree = sci_langs::read(&format!("oracle.{lang}"), &source).unwrap();
        let mut calls = Vec::new();
        let mut here = Vec::new();
        for (name, kinds) in FUNCTIONS {
            let Some(f) = tree.functions().find(|f| tree.name(*f) == *name) else { continue };
            let mut random = Random(11);
            let inputs: Vec<Vec<Value>> = (0..INPUTS).map(|_| kinds.chars().map(|k| random.value(k)).collect()).collect();
            for input in &inputs {
                let args: Vec<String> = input.iter().zip(kinds.chars()).map(|(v, k)| literal(v, k, lang)).collect();
                calls.push(format!("{name}({})", args.join(", ")));
            }
            here.push((*name, f, inputs));
        }
        let real = if like.is_empty() { native(lang, &source, &calls, &dir) } else { None };
        let (mut agreed, mut asked, mut functions) = (0, 0, 0);
        for (i, (name, f, inputs)) in here.iter().enumerate() {
            let expected = match &real {
                Some(lines) => lines[i * INPUTS..(i + 1) * INPUTS].to_vec(),
                None => match answers.get(&(like, *name)).or_else(|| answers.get(&("js", *name))) {
                    Some(lines) => lines.clone(),
                    None => continue,
                },
            };
            functions += 1;
            for (input, want) in inputs.iter().zip(&expected) {
                // C arrays come with their length.
                let args: Vec<Value> = input
                    .iter()
                    .flat_map(|v| match v {
                        Value::List(items) if lang == "c" => vec![v.clone(), Value::Int(items.len() as i128)],
                        v => vec![v.clone()],
                    })
                    .collect();
                let got = written(&run((&tree, *f), &args, &Budget::default()));
                asked += 1;
                if got == *want {
                    agreed += 1;
                } else if wrong.iter().filter(|w: &&String| w.starts_with(&format!("{lang} {name}("))).count() < 2 {
                    wrong.push(format!("{lang} {name}({input:?}) = {got}, not {want}"));
                }
            }
            if real.is_some() {
                answers.insert((lang, name), expected);
            }
        }
        println!("{lang}: {functions} functions, {agreed} of {asked} answers agree{}", if real.is_some() { "" } else { " (no toolchain: compared with another language)" });
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}
