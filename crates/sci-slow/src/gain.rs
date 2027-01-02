//! From counted work to time, and from three sizes to any size.
use sci_run::{Growth, Work};
use sci_uast::Lang;
use serde::Serialize;

/// Nanoseconds of one unit of each kind of work.
struct Speed {
    step: f64,
    scan: f64,
    copy: f64,
    hash: f64,
    byte: f64,
}

/// Measured by `crates/sci-slow/calibrate`, rounded to one digit.
fn speed(lang: Lang) -> Speed {
    let s = |step, scan, copy, hash, byte| Speed { step, scan, copy, hash, byte };
    match lang {
        Lang::Python => s(20.0, 15.0, 4.0, 30.0, 0.05),
        Lang::Ruby => s(25.0, 12.0, 1.0, 60.0, 0.05),
        Lang::Php => s(8.0, 4.0, 3.0, 15.0, 0.05),
        Lang::JavaScript | Lang::TypeScript => s(2.0, 1.0, 1.0, 40.0, 0.05),
        Lang::CSharp | Lang::Java | Lang::Kotlin => s(1.0, 1.0, 0.3, 15.0, 0.05),
        Lang::Go => s(0.5, 1.0, 0.3, 30.0, 0.05),
        // Swift uses the native estimate until separately calibrated.
        Lang::Swift | Lang::Rust | Lang::C | Lang::Cpp => s(0.5, 0.7, 0.2, 25.0, 0.05),
    }
}

/// Nanoseconds of one compilation of a pattern.
pub fn compile(lang: Lang) -> f64 {
    match lang {
        Lang::Rust => 50_000.0,
        Lang::JavaScript | Lang::TypeScript => 20_000.0,
        _ => 5_000.0,
    }
}

pub fn nanos(w: &Work, lang: Lang) -> f64 {
    let s = speed(lang);
    w.steps as f64 * s.step + w.scanned as f64 * s.scan + w.copied as f64 * s.copy + w.hashed as f64 * s.hash + w.bytes as f64 * s.byte
}

/// `a + b n + c n²` through three measures.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Curve {
    pub a: f64,
    pub b: f64,
    pub c: f64,
}

impl Curve {
    pub fn through(n: &[usize], y: &[f64]) -> Option<Curve> {
        let ([n0, n1, n2], [y0, y1, y2]) = (n, y) else { return None };
        let (x0, x1, x2) = (*n0 as f64, *n1 as f64, *n2 as f64);
        let d1 = (y1 - y0) / (x1 - x0);
        let d2 = (y2 - y1) / (x2 - x1);
        let c = (d2 - d1) / (x2 - x0);
        let b = d1 - c * (x0 + x1);
        Some(Curve { a: y0 - b * x0 - c * x0 * x0, b, c })
    }

    pub fn at(&self, n: f64) -> f64 {
        (self.a + self.b * n + self.c * n * n).max(0.0)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Gain {
    pub sizes: Vec<usize>,
    pub before: Vec<Work>,
    pub after: Vec<Work>,
    /// Exponent of the growth between the two largest sizes.
    pub order_before: f64,
    pub order_after: f64,
    #[serde(skip)]
    curves: (Curve, Curve),
}

fn order(y: &[f64]) -> f64 {
    let n = y.len();
    if n < 2 || y[n - 2] <= 0.0 { 0.0 } else { (y[n - 1] / y[n - 2]).log2() }
}

/// The sizes at which a gain is told and tested.
pub const STEPS: [f64; 13] = [10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1e3, 2e3, 5e3, 1e4, 2e4, 5e4, 1e5];

impl Gain {
    /// `extra` is the time of one visit of the watched expression, when the
    /// interpreter cannot see it: a compilation.
    pub fn of(g: &Growth, lang: Lang, extra: f64) -> Option<Gain> {
        let before: Vec<f64> = g.first.iter().map(|w| nanos(w, lang) + w.visits as f64 * extra).collect();
        let after: Vec<f64> = g.second.iter().map(|w| nanos(w, lang) + extra).collect();
        Some(Gain {
            sizes: g.sizes.clone(),
            order_before: order(&before),
            order_after: order(&after),
            curves: (Curve::through(&g.sizes, &before)?, Curve::through(&g.sizes, &after)?),
            before: g.first.clone(),
            after: g.second.clone(),
        })
    }

    /// Milliseconds before and after, for inputs of `n` elements.
    pub fn at(&self, n: f64) -> (f64, f64) {
        (self.curves.0.at(n) / 1e6, self.curves.1.at(n) / 1e6)
    }

    /// The smallest size that saves `ms` and at least half of the time.
    pub fn pays(&self, ms: f64) -> Option<f64> {
        STEPS.into_iter().find(|n| {
            let (a, b) = self.at(*n);
            a - b >= ms && a >= 2.0 * b
        })
    }
}

pub fn told(ms: f64) -> String {
    match ms {
        x if x >= 1000.0 => format!("{} s", digits(x / 1000.0)),
        x if x >= 0.1 => format!("{} ms", digits(x)),
        x => format!("{} µs", digits((x * 1000.0).max(1.0))),
    }
}

/// Two significant digits.
fn digits(x: f64) -> String {
    if x >= 10.0 {
        let p = 10f64.powi(x.log10().floor() as i32 - 1);
        return format!("{}", ((x / p).round() * p) as u64);
    }
    format!("{x:.1}").trim_end_matches(".0").to_owned()
}
