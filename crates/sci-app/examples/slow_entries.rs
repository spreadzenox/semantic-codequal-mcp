//! `slow_entries <repository>`: one JSON line for each entry of `sci slow
//! --list`, with what orders it: to measure the order against readers.
fn main() {
    let root = std::env::args().nth(1).expect("a repository");
    let app = sci_app::App::open(std::path::Path::new(&root), None).expect("a repository that can be read");
    for entry in sci_app::slow_list::entries(&app).expect("the files of the repository") {
        println!("{}", serde_json::to_string(&entry).expect("an entry"));
    }
}
