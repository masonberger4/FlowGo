//! Binned counts on a linear axis.

/// Counts of events in equal bins over `[lo, hi)` of a linear axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Histogram {
    lo: f64,
    hi: f64,
    counts: Vec<f64>,
}

impl Histogram {
    /// A histogram from counts already binned over `[lo, hi)`. `None` when
    /// there are no bins, the range is empty or not finite, or a count is
    /// negative or not finite.
    pub fn new(lo: f64, hi: f64, counts: Vec<f64>) -> Option<Self> {
        let valid = lo.is_finite()
            && hi.is_finite()
            && hi > lo
            && !counts.is_empty()
            && counts.iter().all(|c| c.is_finite() && *c >= 0.0);
        valid.then_some(Self { lo, hi, counts })
    }

    /// Bins `values` into `bins` equal bins over `[lo, hi)`. Values outside
    /// the range and values that are not finite are left out, as FlowJo
    /// leaves out events off the scale of a cell cycle histogram.
    pub fn from_values(values: impl IntoIterator<Item = f64>, lo: f64, hi: f64, bins: usize) -> Option<Self> {
        let mut h = Self::new(lo, hi, vec![0.0; bins])?;
        let scale = bins as f64 / (hi - lo);
        for v in values {
            if v.is_finite() && v >= lo && v < hi {
                let i = ((v - lo) * scale) as usize;
                if let Some(c) = h.counts.get_mut(i.min(bins - 1)) {
                    *c += 1.0;
                }
            }
        }
        Some(h)
    }

    /// The counts, one per bin.
    pub fn counts(&self) -> &[f64] {
        &self.counts
    }

    /// The low edge of the first bin.
    pub fn lo(&self) -> f64 {
        self.lo
    }

    /// The high edge of the last bin.
    pub fn hi(&self) -> f64 {
        self.hi
    }

    /// The width of one bin.
    pub fn bin_width(&self) -> f64 {
        (self.hi - self.lo) / self.counts.len() as f64
    }

    /// The low edge of bin `i`.
    pub fn edge(&self, i: usize) -> f64 {
        self.lo + i as f64 * self.bin_width()
    }

    /// The center of bin `i`.
    pub fn center(&self, i: usize) -> f64 {
        self.lo + (i as f64 + 0.5) * self.bin_width()
    }

    /// The bin that holds `x`, clamped to the histogram.
    pub fn bin_of(&self, x: f64) -> usize {
        let i = ((x - self.lo) / self.bin_width()).floor();
        if i <= 0.0 || !i.is_finite() {
            0
        } else {
            (i as usize).min(self.counts.len() - 1)
        }
    }

    /// The sum of all counts.
    pub fn total(&self) -> f64 {
        self.counts.iter().sum()
    }
}
