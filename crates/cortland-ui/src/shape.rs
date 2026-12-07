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
        let half_short_edge = half_width.min(half_height);
        let radius = radius.clamp(0.0, half_short_edge);
        // Ease to a circular arc as opposing corners meet, matching the shaders.
        let t = ((radius / half_short_edge.max(f32::EPSILON) - 0.85) / 0.15).clamp(0.0, 1.0);
        let exponent = SQUIRCLE_EXPONENT + (2.0 - SQUIRCLE_EXPONENT) * t * t * (3.0 - 2.0 * t);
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

    #[test]
    fn near_pill_corners_follow_a_nearly_circular_arc() {
        let shape = ContinuousRect::new(210.0, 34.0, 33.5);
        let circular_diagonal = 33.5 / 2.0_f32.sqrt();
        let x = 210.0 - 33.5 + circular_diagonal;
        let y = 0.5 + circular_diagonal;
        let (distance, _, _) = shape.distance_and_normal(x, y);
        assert!((-0.5..0.0).contains(&distance));
        assert_eq!(shape.distance_and_normal(210.0, 0.5).0, 0.0);
    }
}
