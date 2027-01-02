//! Text cut anywhere: no reader stops, and every node covers whole characters.

const PIECES: [&str; 12] = ["\"", "'", "`", "\n", "é", "日", "\\", "/*", "${", "#", "a", "R\"("];
const FILES: [&str; 15] = ["a.py", "a.ts", "a.tsx", "a.js", "a.go", "a.rs", "a.c", "a.h", "a.cpp", "a.cs", "a.java", "a.kt", "a.swift", "a.rb", "a.php"];

#[test]
fn every_short_text_of_awkward_pieces() {
    for file in FILES {
        let head = if file == "a.php" { "<?php " } else { "" };
        for n in 0..PIECES.len().pow(4) {
            let text: String = (0..4).map(|i| PIECES[n / PIECES.len().pow(i) % PIECES.len()]).collect();
            for source in [format!("{head}{text}"), format!("{head}x = {text}")] {
                let tree = sci_langs::read(file, &source).expect("an adapter");
                assert_eq!(tree.check().map_err(|f| f[0].reason.clone()), Ok(()), "{file}: {source:?}");
                for node in &tree.nodes {
                    assert!(source.get(node.start as usize..node.end as usize).is_some(), "{file}: {source:?}");
                }
            }
        }
    }
}
