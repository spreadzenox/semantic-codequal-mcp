//! `shop.jar` is `tests/source/shop`, compiled by kotlinc 2.2.21 and javac 17.
use sci_jar::Jars;
use std::path::{Path, PathBuf};

fn shop() -> Jars {
    Jars::open(&[PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/shop.jar")])
}

fn names(jars: &mut Jars, asked: &[&str], known: &dyn Fn(&str) -> bool) -> Vec<String> {
    let asked: Vec<String> = asked.iter().map(|a| (*a).to_owned()).collect();
    jars.describe(&asked, known).into_iter().map(|t| t.path).collect()
}

#[test]
fn everything_public_is_written_back() {
    let text: String = shop().everything().iter().map(|t| format!("// {}\n{}\n", t.path, t.text)).collect();
    let expected = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shop.txt");
    if std::env::var_os("WRITE").is_some() {
        std::fs::write(&expected, &text).unwrap();
    }
    assert_eq!(text, std::fs::read_to_string(expected).unwrap());
    for t in shop().everything() {
        assert_eq!(sci_langs::read(&t.path, &t.text).unwrap().unread, [], "{}", t.path);
    }
}

#[test]
fn a_class_comes_with_those_it_extends_and_once() {
    let mut jars = shop();
    assert_eq!(names(&mut jars, &["shop.Basket.Entry"], &|n| n == "shop.Item"), ["shop.jar/shop/Basket.java", "shop.jar/shop/Holder.java"]);
    assert!(names(&mut jars, &["shop.Basket"], &|_| false).is_empty());
}

#[test]
fn a_function_is_found_by_its_package() {
    let found = names(&mut shop(), &["shop.cheapest"], &|_| false);
    assert!(found.contains(&"shop.jar/shop/Stock.kt".to_owned()), "{found:?}");
    assert!(names(&mut shop(), &["other.cheapest", "nothing"], &|_| false).is_empty());
}

#[test]
fn a_file_that_is_no_jar_is_left() {
    let jars = Jars::open(&[PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"), PathBuf::from("/nowhere.jar")]);
    assert!(jars.is_empty() && jars.everything().is_empty());
}

/// What a disk or a download breaks gives fewer declarations, never a panic.
#[test]
fn a_broken_jar_is_read_as_far_as_it_goes() {
    let whole = std::fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/shop.jar")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.jar");
    for i in (0..whole.len()).step_by(7) {
        for change in [0x00, 0xff, whole[i] ^ 0x10] {
            let mut bytes = whole.clone();
            bytes[i] = change;
            std::fs::write(&path, &bytes).unwrap();
            Jars::open(std::slice::from_ref(&path)).everything();
        }
    }
    for n in (0..whole.len()).step_by(101) {
        std::fs::write(&path, &whole[..n]).unwrap();
        Jars::open(std::slice::from_ref(&path)).everything();
    }
}
