use crate::theme::SQUIRCLE_EXPONENT;

/// CPU counterpart to the renderer's continuous corner profile.
pub(crate) struct ContinuousRect {
    half_width: f32,
    half_height: f32,
    radius: f32,
    exponent: f32,
}

impl ContinuousRect {
    pub(crate) fn new(half_width: f32, half_height: f32, radius: f32) -> Self {
        let radius = radius.clamp(0.0, half_width.min(half_height));
        let exponent = if radius >= half_width.min(half_height) - 0.01 {
            2.0
        } else {
            SQUIRCLE_EXPONENT
        };
        Self {
            half_width,
            half_height,
            radius,
            exponent,
        }
    }

    /// Returns the gradient-normalized edge distance and outward unit normal.
    pub(crate) fn distance_and_normal(&self, x: f32, y: f32) -> (f32, f32, f32) {
        let qx = x.abs() - (self.half_width - self.radius);
        let qy = y.abs() - (self.half_height - self.radius);
        if self.radius > 0.0 && qx > 0.0 && qy > 0.0 {
            let ux = qx / self.radius;
            let uy = qy / self.radius;
            let p = self.exponent;
            let norm = (ux.powf(p) + uy.powf(p)).powf(1.0 / p);
            let gx = (ux / norm.max(1e-6)).powf(p - 1.0);
            let gy = (uy / norm.max(1e-6)).powf(p - 1.0);
            let magnitude = gx.hypot(gy).max(1e-6);
            (
                (norm - 1.0) * self.radius / magnitude,
                x.signum() * gx / magnitude,
                y.signum() * gy / magnitude,
            )
        } else if qx > qy {
            (qx - self.radius, x.signum(), 0.0)
        } else {
            (qy - self.radius, 0.0, y.signum())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn softened_rectangle_uses_the_superellipse_and_preserves_pill_endcaps() {
        let rect = ContinuousRect::new(30.0, 12.0, 10.0);
        let (d, nx, ny) = rect.distance_and_normal(28.0, 10.0);
        assert!(d < 0.0);
        assert!((nx.hypot(ny) - 1.0).abs() < 1e-6);

        let diagonal = 10.0 * 0.5_f32.powf(1.0 / SQUIRCLE_EXPONENT);
        assert!(
            rect.distance_and_normal(20.0 + diagonal, 2.0 + diagonal)
                .0
                .abs()
                < 1e-5
        );

        let pill = ContinuousRect::new(30.0, 10.0, 10.0);
        assert!(pill.distance_and_normal(28.0, 8.0).0 > 0.0);

        let circle = ContinuousRect::new(10.0, 10.0, 10.0);
        assert!(circle.distance_and_normal(8.0, 8.0).0 > 0.0);
    }
}
