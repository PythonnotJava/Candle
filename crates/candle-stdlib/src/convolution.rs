//! Direct row-major convolution shared by the interpreter and native Panum.
//! Parallelism is over disjoint output ranges. Within each output the order
//! of products is always the kernel's original row-major order.

pub struct Convolution<'a> {
    input: &'a [f64],
    kernel: &'a [f64],
    rows: usize,
    cols: usize,
    kernel_rows: usize,
    kernel_cols: usize,
    offset_y: usize,
    offset_x: usize,
    width: usize,
    vector: bool,
}

impl<'a> Convolution<'a> {
    /// Modes 0, 1 and 2 denote full, same and valid. Matrices use same.
    pub fn new(
        input: &'a [f64],
        shape: &[i64],
        kernel: &'a [f64],
        kernel_shape: &[i64],
        mode: i64,
    ) -> Result<Self, &'static str> {
        fn dims(shape: &[i64], len: usize) -> Result<(usize, usize), &'static str> {
            let (rows, cols) = match *shape {
                [n] => (1, n),
                [m, n] => (m, n),
                _ => return Err("convolution requires a vector or matrix"),
            };
            let rows = usize::try_from(rows).map_err(|_| "invalid convolution shape")?;
            let cols = usize::try_from(cols).map_err(|_| "invalid convolution shape")?;
            if rows.checked_mul(cols) != Some(len) {
                return Err("convolution buffer size mismatch");
            }
            Ok((rows, cols))
        }
        let (rows, cols) = dims(shape, input.len())?;
        let (kernel_rows, kernel_cols) = dims(kernel_shape, kernel.len())?;
        let vector = shape.len() == 1;
        if kernel.is_empty() || (vector && input.is_empty()) || shape.len() != kernel_shape.len() {
            return Err("invalid convolution inputs");
        }
        let (width, offset_x) = match mode {
            0 if vector => (cols + kernel_cols - 1, 0),
            1 => (cols, (kernel_cols - 1) / 2),
            2 if vector => (cols.abs_diff(kernel_cols) + 1, cols.min(kernel_cols) - 1),
            _ => return Err("invalid convolution mode"),
        };
        Ok(Self {
            input,
            kernel,
            rows,
            cols,
            kernel_rows,
            kernel_cols,
            offset_y: (kernel_rows - 1) / 2,
            offset_x,
            width,
            vector,
        })
    }

    pub fn shape(&self) -> Vec<i64> {
        if self.vector {
            vec![self.width as i64]
        } else {
            vec![self.rows as i64, self.width as i64]
        }
    }

    pub fn work(&self) -> usize {
        (self.rows * self.width)
            .saturating_mul(self.rows.min(self.kernel_rows))
            .saturating_mul(self.cols.min(self.kernel_cols))
    }

    /// Accumulate into a zeroed slice starting at flat output index `start`.
    pub fn accumulate(&self, mut start: usize, mut output: &mut [f64]) {
        while !output.is_empty() {
            let col = start % self.width;
            let y = start / self.width + self.offset_y;
            let x = col + self.offset_x;
            let len = (self.width - col).min(output.len());
            let (row, rest) = output.split_at_mut(len);
            // Clip the kernel to the overlapping input. Skipping absent
            // samples preserves the scalar implementation's NaN/Inf behavior.
            for ky in (y + 1).saturating_sub(self.rows)..self.kernel_rows.min(y + 1) {
                let base = (y - ky) * self.cols;
                for kx in (x + 1).saturating_sub(self.cols)..self.kernel_cols.min(x + len) {
                    let weight = self.kernel[ky * self.kernel_cols + kx];
                    let src = x.saturating_sub(kx);
                    let dst = kx.saturating_sub(x);
                    let count = (len - dst).min(self.cols - src);
                    let samples = &self.input[base + src..base + src + count];
                    for (slot, &sample) in row[dst..dst + count].iter_mut().zip(samples) {
                        *slot += sample * weight;
                    }
                }
            }
            start += len;
            output = rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arbitrary_output_splits_match_scalar_convolution() {
        for (m, n, h, w) in [(1, 3, 1, 6), (1, 9, 1, 4), (3, 5, 2, 4), (2, 2, 5, 3)] {
            let a: Vec<_> = (0..m * n).map(|i| i as f64 * 0.3 - 2.0).collect();
            let b: Vec<_> = (0..h * w).map(|i| i as f64 * 0.7 - 3.0).collect();
            let shape = if m == 1 { vec![n] } else { vec![m, n] };
            let kernel = if m == 1 { vec![w] } else { vec![h, w] };
            for mode in if m == 1 { 0..3 } else { 1..2 } {
                let plan = Convolution::new(&a, &shape, &b, &kernel, mode).unwrap();
                let mut out = vec![0.0; plan.rows * plan.width];
                for (i, slice) in out.chunks_mut(3).enumerate() {
                    plan.accumulate(i * 3, slice);
                }
                for (i, &actual) in out.iter().enumerate() {
                    let y = (i / plan.width + plan.offset_y) as i64;
                    let x = (i % plan.width + plan.offset_x) as i64;
                    let mut expected = 0.0;
                    for r in 0..h {
                        for c in 0..w {
                            if (0..m).contains(&(y - r)) && (0..n).contains(&(x - c)) {
                                expected +=
                                    a[((y - r) * n + x - c) as usize] * b[(r * w + c) as usize];
                            }
                        }
                    }
                    assert_eq!(actual, expected);
                }
            }
        }
    }

    #[test]
    fn empty_matrices_and_invalid_modes() {
        let plan = Convolution::new(&[], &[2, 0], &[1.0], &[1, 1], 1).unwrap();
        assert_eq!(plan.shape(), vec![2, 0]);
        plan.accumulate(0, &mut []);
        assert!(Convolution::new(&[], &[0], &[1.0], &[1], 1).is_err());
        assert!(Convolution::new(&[1.0], &[1, 1], &[1.0], &[1, 1], 0).is_err());
    }
}
