//! Link only against the existing sci-ml build. Read rows from stdin.
use sci_ml::ModelBundle;
use std::{
    io::{self, BufRead},
    path::Path,
};

fn compare(a: f32, b: f32, peak: &mut f32) {
    let delta = (a - b).abs();
    assert!(
        a.is_finite() && b.is_finite() && delta <= 1e-5 + 1e-4 * b.abs(),
        "{a} vs {b}"
    );
    *peak = peak.max(delta);
}

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let model = ModelBundle::load(Path::new(&root)).unwrap();
    assert_eq!(model.abi(), 2);
    let mut lines = io::stdin().lock().lines();
    let mut read = || {
        lines
            .next()
            .unwrap()
            .unwrap()
            .split_whitespace()
            .map(|x| x.parse::<f32>().unwrap())
            .collect::<Vec<_>>()
    };
    for (name, n) in [
        ("project", 1),
        ("pair", 3),
        ("span", 5),
        ("site", 2),
        ("cost", 3),
    ] {
        let mut peak = 0.;
        for _ in 0..200 {
            let inputs = (0..n).map(|_| read()).collect::<Vec<_>>();
            let actual = model.run_v2(name, &inputs).unwrap();
            let refs = read();
            assert_eq!(actual.iter().flatten().count(), refs.len());
            for (&a, b) in actual.iter().flatten().zip(refs) {
                compare(a, b, &mut peak);
            }
        }
        println!("{name} {peak:e}");
    }
    let weights = read();
    assert_eq!(weights.len(), 528);
    let flags = |p: Vec<f32>| {
        model
            .run_v2("cost", &[p, vec![0.; 8], vec![0.; 8]])
            .unwrap()[2]
            .clone()
    };
    let base = flags(vec![0.; 256]);
    let mut peak = 0.;
    for i in 0..256 {
        let mut p = vec![0.; 256];
        p[i] = 1.;
        let moved = flags(p);
        for j in 0..2 {
            assert_ne!(base[j], moved[j]);
            compare(moved[j] - base[j], weights[264 * j + i], &mut peak);
        }
    }
    println!("sensitivity {peak:e}");
}
