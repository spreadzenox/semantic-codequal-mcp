//! The parts small networks are made of, without any library of tensors.

/// Words before and after that change what a word means.
pub const SPAN: usize = 7;

/// Fully connected: `rows` outputs of `cols` inputs.
pub struct Linear {
    pub rows: usize,
    pub cols: usize,
    pub weights: Vec<f32>,
    pub bias: Vec<f32>,
}

pub struct Norm {
    pub scale: Vec<f32>,
    pub shift: Vec<f32>,
}

/// A piece and its neighbours, gated.
pub struct Layer {
    pub mix: Linear,
    pub wide: Linear,
    pub back: Linear,
    pub norm: Norm,
}

/// The weights in the order they are used; matrices hold a scale a row and
/// 8 bits a number.
pub struct File(pub &'static [u8]);

impl File {
    pub fn floats(&mut self, n: usize) -> Vec<f32> {
        let (now, rest) = self.0.split_at(4 * n);
        self.0 = rest;
        let float = |b: &[u8]| f32::from_le_bytes(b.try_into().expect("4 bytes"));
        now.chunks_exact(4).map(float).collect()
    }

    pub fn linear(&mut self, rows: usize, cols: usize) -> Linear {
        let scales = self.floats(rows);
        let (now, rest) = self.0.split_at(rows * cols);
        self.0 = rest;
        let row = |(row, scale): (&[u8], f32)| {
            row.iter()
                .map(move |b| f32::from(*b as i8) * scale)
                .collect::<Vec<_>>()
        };
        Linear {
            rows,
            cols,
            weights: now.chunks_exact(cols).zip(scales).flat_map(row).collect(),
            bias: self.floats(rows),
        }
    }

    pub fn norm(&mut self, wide: usize) -> Norm {
        Norm {
            scale: self.floats(wide),
            shift: self.floats(wide),
        }
    }

    /// The weights of a [`Layer`] that reads `wide` numbers a piece.
    pub fn layer(&mut self, wide: usize) -> Layer {
        Layer {
            mix: self.linear(wide, SPAN),
            wide: self.linear(2 * wide, wide),
            back: self.linear(wide, wide),
            norm: self.norm(wide),
        }
    }
}

/// `out` = `a` (n rows of `inner`) by `b`, given as `m` rows of `inner`.
pub fn product(a: &[f32], b: &[f32], inner: usize, out: &mut [f32]) {
    let (n, m) = (a.len() / inner, b.len() / inner);
    assert!(a.len() == n * inner && b.len() == m * inner && out.len() == n * m);
    // SAFETY: the lengths just checked are those the strides walk.
    unsafe {
        matrixmultiply::sgemm(
            n,
            inner,
            m,
            1.0,
            a.as_ptr(),
            inner as isize,
            1,
            b.as_ptr(),
            1,
            inner as isize,
            0.0,
            out.as_mut_ptr(),
            m as isize,
            1,
        );
    }
}

impl Linear {
    pub fn of(&self, x: &[f32]) -> Vec<f32> {
        let mut out = vec![0.0; x.len() / self.cols * self.rows];
        product(x, &self.weights, self.cols, &mut out);
        for row in out.chunks_exact_mut(self.rows) {
            row.iter_mut().zip(&self.bias).for_each(|(o, b)| *o += b);
        }
        out
    }
}

impl Norm {
    pub fn apply(&self, x: &mut [f32]) {
        let wide = self.scale.len();
        for row in x.chunks_exact_mut(wide) {
            let mean = row.iter().sum::<f32>() / wide as f32;
            let spread = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / wide as f32;
            let by = 1.0 / (spread + 1e-5).sqrt();
            for ((v, scale), shift) in row.iter_mut().zip(&self.scale).zip(&self.shift) {
                *v = (*v - mean) * by * scale + shift;
            }
        }
    }
}

impl Layer {
    pub fn apply(&self, x: &mut [f32]) {
        let wide = self.mix.rows;
        let n = x.len() / wide;
        let mut mixed = Vec::with_capacity(x.len());
        for at in 0..n {
            let mut row = self.mix.bias.clone();
            for k in 0..SPAN {
                // Nothing stands before the first piece and after the last.
                let Some(from) = (at + k).checked_sub(SPAN / 2).filter(|f| *f < n) else {
                    continue;
                };
                let near = &x[from * wide..(from + 1) * wide];
                for (i, (o, v)) in row.iter_mut().zip(near).enumerate() {
                    *o += v * self.mix.weights[i * SPAN + k];
                }
            }
            mixed.extend(row);
        }
        let twice = self.wide.of(&mixed);
        let mut gated = mixed;
        for (out, row) in gated
            .chunks_exact_mut(wide)
            .zip(twice.chunks_exact(2 * wide))
        {
            let (value, gate) = row.split_at(wide);
            for ((o, v), g) in out.iter_mut().zip(value).zip(gate) {
                *o = v / (1.0 + exp(-g));
            }
        }
        x.iter_mut()
            .zip(self.back.of(&gated))
            .for_each(|(x, d)| *x += d);
        self.norm.apply(x);
    }
}

/// To 2e-7 of its value, and simple enough to be done on several at once.
pub fn exp(x: f32) -> f32 {
    /// Adding it leaves the nearest whole number in the last bits.
    const ROUND: f32 = 12_582_912.0;
    let x = x.clamp(-87.0, 87.0);
    let shifted = x * std::f32::consts::LOG2_E + ROUND;
    let whole = shifted - ROUND;
    let rest = x - whole * 0.693_359_4 + whole * 2.121_944_4e-4;
    let poly = [
        1.0 / 720.0,
        1.0 / 120.0,
        1.0 / 24.0,
        1.0 / 6.0,
        0.5,
        1.0,
        1.0,
    ];
    let value = poly.iter().fold(0.0, |sum, c| sum * rest + c);
    let power = shifted
        .to_bits()
        .wrapping_sub(ROUND.to_bits())
        .wrapping_add(127)
        << 23;
    value * f32::from_bits(power)
}

/// x · P(a normal draw is under x).
pub fn gelu(x: f32) -> f32 {
    // Abramowitz and Stegun 7.1.26, to 1.5e-7.
    let z = x.abs() * std::f32::consts::FRAC_1_SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let poly = [
        1.061_405_4,
        -1.453_152,
        1.421_413_7,
        -0.284_496_74,
        0.254_829_6,
    ];
    let tail = poly.iter().fold(0.0, |sum, c| (sum + c) * t) * exp(-z * z) / 2.0;
    x * if x > 0.0 { 1.0 - tail } else { tail }
}

/// Eight at once.
pub fn sum(x: &[f32]) -> f32 {
    let mut lanes = [0.0; 8];
    let eights = x.chunks_exact(8);
    let rest: f32 = eights.remainder().iter().sum();
    for eight in eights {
        lanes.iter_mut().zip(eight).for_each(|(l, x)| *l += x);
    }
    lanes.iter().sum::<f32>() + rest
}

pub fn unit(row: &mut [f32]) {
    let length = row.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
    row.iter_mut().for_each(|x| *x /= length);
}

pub fn shares(mut x: Vec<f32>) -> Vec<f32> {
    let most = x.iter().fold(f32::MIN, |m, v| m.max(*v));
    x.iter_mut().for_each(|v| *v = exp(*v - most));
    let sum: f32 = x.iter().sum();
    x.iter_mut().for_each(|v| *v /= sum);
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approximations_are_close() {
        for i in -800..800 {
            let x = i as f32 / 10.0;
            assert!((exp(x) / x.exp() - 1.0).abs() < 1e-5, "{x}");
        }
        for (x, y) in [
            (-2.0, -0.0455),
            (-0.5, -0.154_27),
            (0.0, 0.0),
            (1.0, 0.841_34),
            (4.0, 3.999_87),
        ] {
            assert!((gelu(x) - y).abs() < 1e-4, "{x}");
        }
    }
}
