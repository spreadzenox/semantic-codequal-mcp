//! Tiled MaxSim statistics over L2-normalized 128D token vectors.

pub const EMBEDDING_DIM: usize = 128;
const TILE: usize = 32;
pub const MAXSIM_STATS: usize = 8;

/// Compute the eight contract statistics over `M_ij = max(0, a_i · b_j)`
/// without materializing the full matrix.
///
/// The vector is `[rA, rB, min, max, harmonic, p10, p90, reciprocal]` where
/// row/column maxima are pooled for the distribution statistics.
pub fn tiled_maxsim(left: &[[f32; EMBEDDING_DIM]], right: &[[f32; EMBEDDING_DIM]]) -> [f32; 8] {
    if left.is_empty() || right.is_empty() {
        return [0.0; MAXSIM_STATS];
    }
    let mut row_max = vec![0.0f32; left.len()];
    let mut col_max = vec![0.0f32; right.len()];
    let mut start_i = 0usize;
    while start_i < left.len() {
        let end_i = (start_i + TILE).min(left.len());
        let mut start_j = 0usize;
        while start_j < right.len() {
            let end_j = (start_j + TILE).min(right.len());
            for i in start_i..end_i {
                for j in start_j..end_j {
                    let score = max_dot(dot(&left[i], &right[j]));
                    if score > row_max[i] {
                        row_max[i] = score;
                    }
                    if score > col_max[j] {
                        col_max[j] = score;
                    }
                }
            }
            start_j = end_j;
        }
        start_i = end_i;
    }
    maxsim_from_maxima(&row_max, &col_max)
}

fn max_dot(dot: f32) -> f32 {
    if dot > 0.0 {
        dot
    } else {
        0.0
    }
}

fn dot(left: &[f32; EMBEDDING_DIM], right: &[f32; EMBEDDING_DIM]) -> f32 {
    let mut sum = 0.0f32;
    for index in 0..EMBEDDING_DIM {
        sum += left[index] * right[index];
    }
    sum
}

fn maxsim_from_maxima(row_max: &[f32], col_max: &[f32]) -> [f32; 8] {
    let m = row_max.len();
    let n = col_max.len();
    let r_a = row_max.iter().sum::<f32>() / m as f32;
    let r_b = col_max.iter().sum::<f32>() / n as f32;
    let mut combined = Vec::with_capacity(m + n);
    combined.extend_from_slice(row_max);
    combined.extend_from_slice(col_max);
    combined.sort_by(f32::total_cmp);
    let min = combined[0];
    let max = combined[combined.len() - 1];
    let harmonic = if combined.iter().any(|value| *value <= 0.0) {
        0.0
    } else {
        let reciprocal_sum: f32 = combined.iter().map(|value| 1.0 / *value).sum();
        if reciprocal_sum > 0.0 {
            combined.len() as f32 / reciprocal_sum
        } else {
            0.0
        }
    };
    let p10 = percentile(&combined, 0.10);
    let p90 = percentile(&combined, 0.90);
    let reciprocal = if r_a.max(r_b) > 0.0 {
        r_a.min(r_b) / r_a.max(r_b)
    } else {
        0.0
    };
    [r_a, r_b, min, max, harmonic, p10, p90, reciprocal]
}

fn percentile(sorted: &[f32], fraction: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let position = fraction.clamp(0.0, 1.0) * (sorted.len() - 1) as f32;
    let lower = position.floor() as usize;
    let upper = position.ceil() as usize;
    if lower == upper {
        return sorted[lower];
    }
    let weight = position - lower as f32;
    sorted[lower] * (1.0 - weight) + sorted[upper] * weight
}

/// Full-matrix reference implementation for parity audits.
pub fn reference_maxsim(left: &[[f32; EMBEDDING_DIM]], right: &[[f32; EMBEDDING_DIM]]) -> [f32; 8] {
    if left.is_empty() || right.is_empty() {
        return [0.0; MAXSIM_STATS];
    }
    let mut row_max = vec![0.0f32; left.len()];
    let mut col_max = vec![0.0f32; right.len()];
    for i in 0..left.len() {
        for j in 0..right.len() {
            let score = max_dot(dot(&left[i], &right[j]));
            if score > row_max[i] {
                row_max[i] = score;
            }
            if score > col_max[j] {
                col_max[j] = score;
            }
        }
    }
    maxsim_from_maxima(&row_max, &col_max)
}

/// ABI F2/2. Keep the first argmax on ties and exclude zero-score pairs.
/// A missing side or degenerate projection invalidates the entire block.
pub fn maxsim_v2(
    a: &[[f32; 128]],
    b: &[[f32; 128]],
    wa: Option<&[f32]>,
    wb: Option<&[f32]>,
) -> Option<[f32; 8]> {
    fn normalize(rows: &[[f32; 128]]) -> Option<Vec<[f64; 128]>> {
        if rows.is_empty() {
            return None;
        }
        rows.iter()
            .map(|row| {
                let row = row.map(f64::from);
                let norm = row.iter().map(|x| x * x).sum::<f64>().sqrt();
                (norm.is_finite() && norm > 1e-12).then(|| row.map(|x| x / norm))
            })
            .collect()
    }
    fn mean(rows: &[(f64, usize)], weights: Option<&[f32]>) -> Option<f64> {
        if weights.is_some_and(|w| w.len() != rows.len()) {
            return None;
        }
        let (mut sum, mut mass) = (0., 0.);
        for (i, (s, _)) in rows.iter().enumerate() {
            let w = weights.map_or(1., |w| f64::from(w[i]));
            if !w.is_finite() || w <= 0. {
                return None;
            }
            sum += s * w;
            mass += w;
        }
        Some(sum / mass)
    }
    let (a, b) = (normalize(a)?, normalize(b)?);
    let mut left = vec![(0., 0); a.len()];
    let mut right = vec![(0., 0); b.len()];
    for (i, x) in a.iter().enumerate() {
        for (j, y) in b.iter().enumerate() {
            let score = x.iter().zip(y).map(|(x, y)| x * y).sum::<f64>().min(1.);
            if score > left[i].0 {
                left[i] = (score, j)
            }
            if score > right[j].0 {
                right[j] = (score, i)
            }
        }
    }
    let (x, y) = (mean(&left, wa)?, mean(&right, wb)?);
    let mut scores = left.iter().chain(&right).map(|x| x.0).collect::<Vec<_>>();
    scores.sort_by(f64::total_cmp);
    let n = scores.len();
    let mutual = left
        .iter()
        .enumerate()
        .filter(|(i, (s, j))| *s > 0. && right[*j].1 == *i)
        .count();
    Some(
        [
            x,
            y,
            x.min(y),
            x.max(y),
            if x + y == 0. {
                0.
            } else {
                2. * x * y / (x + y)
            },
            scores[n.div_ceil(10) - 1],
            scores[(9 * n).div_ceil(10) - 1],
            (2 * mutual) as f64 / n as f64,
        ]
        .map(|v| v as f32),
    )
}

#[test]
fn reciprocal_first_positive_only() {
    let mut a = [0.; 128];
    a[0] = 1.;
    let b = a.map(|x| -x);
    assert_eq!(
        maxsim_v2(&[a, a, b], &[a], Some(&[1., 2., 1.]), None),
        Some([0.75, 1., 0.75, 1., 6. / 7., 0., 1., 0.5])
    );
    assert_eq!(maxsim_v2(&[a], &[b], None, None), Some([0.; 8]));
    assert_eq!(maxsim_v2(&[], &[b], None, None), None);
}
