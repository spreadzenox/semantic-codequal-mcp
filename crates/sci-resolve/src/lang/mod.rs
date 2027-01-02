//! One file per language: its rules, how its files name modules, and what else
//! only this language needs.
pub mod c;
pub mod csharp;
pub mod swift;
pub mod go;
pub mod jvm;
pub mod php;
pub mod python;
pub mod ruby;
pub mod rust;
pub mod script;

fn dir(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(d, _)| d)
}

fn stem(path: &str) -> String {
    path.rsplit_once('.').map_or(path, |(s, _)| s).to_owned()
}
