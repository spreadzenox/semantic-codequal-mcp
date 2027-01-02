//! What one file holds that another may hold too.
use serde::{Deserialize, Serialize};

/// Lines of the file, the first is 1.
pub type Lines = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Keys and what each gives.
    Map,
    /// Values, whose order says nothing.
    Set,
    /// The columns of a table, or of a query.
    Columns,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub key: String,
    /// `None` when it is not a constant.
    pub value: Option<String>,
}

/// Constants written together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Table {
    pub name: String,
    pub lines: Lines,
    pub shape: Shape,
    pub items: Vec<Item>,
    /// It has a name of its own that other files can import.
    pub shared: bool,
    pub made: Made,
    /// A list whose order may be read, not a set nor what a value is looked for in.
    pub ordered: bool,
    /// What stands around it in the statement holding it, the table left out; empty outside a function.
    #[serde(default)]
    pub around: String,
    /// Held inside a function: its name cannot be imported.
    #[serde(default)]
    pub local: bool,
}

/// How a table is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Made {
    /// As a table.
    Table,
    /// The fields of a value whose type is declared: its keys say nothing.
    Record,
    /// The branches of a choice.
    Branches,
    /// The options of one call.
    Given,
    /// A union of texts: its items are a type, not values to import.
    Type,
}

/// One constant with a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Named {
    pub name: String,
    pub value: String,
    pub line: u32,
    pub kind: Text,
    /// Other files can import it.
    pub shared: bool,
    /// Its value is a list, not one text or number.
    pub list: bool,
    /// It is a case of an enumeration, not a plain constant.
    #[serde(default)]
    pub enum_case: bool,
    /// Written inside a function.
    #[serde(default)]
    pub local: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Text {
    Pattern,
    Url,
    Path,
    Number,
    Word,
}

/// A regular expression, an address or a path, with or without a name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Said {
    pub text: String,
    pub kind: Text,
    /// Of what holds it.
    pub name: String,
    pub lines: Lines,
    /// It is a key of a table, not a value held by it.
    pub key: bool,
    /// Written inside a function.
    #[serde(default)]
    pub local: bool,
    /// Compared with that name: `name == "x"`.
    #[serde(default)]
    pub compared: bool,
    /// One word of a list, not held by the list's name.
    #[serde(default)]
    pub listed: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Query {
    pub sql: crate::sql::Sql,
    pub name: String,
    pub lines: Lines,
}

/// Where the process reads what it was started with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Read {
    /// The variable, or the name of the constant that holds it.
    pub variable: String,
    pub by_name: bool,
    pub default: Option<String>,
    pub name: String,
    pub lines: Lines,
    /// What the function calls to understand a text: `loads`, `parse`.
    pub parsers: Vec<String>,
    /// Nodes of the function; 0 outside of any.
    pub size: u32,
    /// Variables the function reads.
    pub others: u32,
}

/// One function that decides: what it compares, and with what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    pub name: String,
    pub lines: Lines,
    /// Constants compared, sorted.
    pub constants: Vec<String>,
    /// Fields and named constants of the same conditions, sorted.
    pub names: Vec<String>,
    /// Functions it calls, sorted.
    pub calls: Vec<String>,
    pub size: u32,
}

/// A comment that tells of something said elsewhere too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub line: u32,
    /// It says so: "keep in sync", "same as".
    pub same: bool,
    /// Constants, functions and files it names, each as a number.
    pub names: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    pub tables: Vec<Table>,
    pub named: Vec<Named>,
    pub said: Vec<Said>,
    pub queries: Vec<Query>,
    pub reads: Vec<Read>,
    pub rules: Vec<Rule>,
    /// Every short text of the file, each as a number, sorted: what is rare is
    /// told from them.
    pub words: Vec<u32>,
    /// Those that end with the name of a file of data.
    pub files: Vec<String>,
    /// What it calls or takes from other files, each name as a number, sorted.
    pub uses: Vec<u32>,
    /// Files it imports, by the last part of their name.
    pub imports: Vec<String>,
    pub notes: Vec<Note>,
    /// How many lines it has.
    pub lines: u32,
    /// Of a script whose name does not say it.
    pub lang: Option<sci_uast::Lang>,
    /// Names of the program this file belongs to, from its manifest.
    #[serde(default)]
    pub project: Vec<String>,
    /// What that program depends on, as its manifest writes it.
    #[serde(default)]
    pub deps: Vec<String>,
}

impl Facts {
    /// Keep of each text what tells it from the others.
    pub fn hold<'a>(&mut self, texts: impl Iterator<Item = &'a str>) {
        for text in texts {
            // What everybody writes is never rare.
            if crate::weight::text(text) > 0.1 {
                self.words.push(crate::plain::number_of(text));
            }
            if crate::data::format(text).is_some() {
                self.files.push(text.to_owned());
            }
        }
    }

    pub fn sorted(mut self) -> Self {
        self.words.sort_unstable();
        self.words.dedup();
        self.files.sort_unstable();
        self.files.dedup();
        self
    }

    /// Of a file that nobody has to merge: what it says is still less rare.
    pub fn heard(self) -> Self {
        Self { words: self.words, files: self.files, imports: self.imports, ..Self::default() }
    }
}
