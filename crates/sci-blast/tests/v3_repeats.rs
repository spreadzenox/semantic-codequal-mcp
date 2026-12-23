use sci_blast::*;
use std::collections::BTreeSet;
fn check(s: &[u32]) {
    let mut sa: Vec<_> = (0..s.len()).collect();
    sa.sort_by_key(|&i| &s[i..]);
    assert_eq!(suffix_array(s), sa, "{s:?}");
    let mut words = BTreeSet::new();
    let mut pairs = BTreeSet::new();
    for i in 0..s.len() {
        for j in i + 1..s.len() {
            if i > 0 && s[i - 1] == s[j - 1] {
                continue;
            }
            let n = s[i..]
                .iter()
                .zip(&s[j..])
                .take_while(|(a, b)| a == b)
                .count();
            if n > 0 {
                words.insert(&s[i..i + n]);
                pairs.insert((i, j, n));
            }
        }
    }
    let rs = maximal_repeats(s, 1);
    assert_eq!(rs.len(), words.len(), "{s:?}");
    for r in rs {
        let start = sa[r.sa_lo];
        let w = &s[start..start + r.len];
        assert!(words.remove(w));
        let positions: Vec<_> = sa
            .iter()
            .copied()
            .filter(|&i| s[i..].starts_with(w))
            .collect();
        assert_eq!(positions, sa[r.sa_lo..r.sa_hi]);
    }
    let p = expand_repeat_pairs(s, 1, usize::MAX);
    assert!(!p.truncated);
    assert_eq!(p.pairs.len(), pairs.len());
    assert_eq!(p.pairs.into_iter().collect::<BTreeSet<_>>(), pairs);
    assert_eq!(expand_repeat_pairs(s, 1, 2).truncated, pairs.len() > 2);
}
#[test]
fn exhaustive() {
    for n in 0..=8 {
        for mut x in 0..3usize.pow(n) {
            check(
                &(0..n)
                    .map(|_| {
                        let c = x % 3;
                        x /= 3;
                        c as u32
                    })
                    .collect::<Vec<_>>(),
            );
        }
    }
}
#[test]
fn structured() {
    let (mut a, mut b) = (vec![0], vec![1]);
    for _ in 0..9 {
        check(&b);
        (a, b) = (b.clone(), [b, a].concat());
    }
    check(&concat_streams_with_sentinels(&[
        &a,
        &[],
        &a,
        &b,
        &[0, u32::MAX, 0],
    ]));
    check(&[1; 100]);
    assert_eq!(maximal_repeats(&[1; 100000], 8).len(), 99992);
}
