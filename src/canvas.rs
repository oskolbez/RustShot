/// Lightweight pure-Rust anti-aliased 2D SDF canvas over an RGBA8 or BGRA8 pixel buffer.
pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub data: &'a mut [u8],
    pub is_bgra: bool,
    pub clip: Option<(i32, i32, i32, i32)>, // (x0, y0, x1, y1) exclusive
}

impl<'a> Canvas<'a> {
    pub fn from_rgba(data: &'a mut [u8], width: u32, height: u32) -> Option<Self> {
        if data.len() < (width as usize) * (height as usize) * 4 {
            return None;
        }
        Some(Self {
            width,
            height,
            data,
            is_bgra: false,
            clip: None,
        })
    }

    pub fn from_bgra(data: &'a mut [u8], width: u32, height: u32) -> Option<Self> {
        if data.len() < (width as usize) * (height as usize) * 4 {
            return None;
        }
        Some(Self {
            width,
            height,
            data,
            is_bgra: true,
            clip: None,
        })
    }

    pub fn set_clip(&mut self, clip: Option<(i32, i32, i32, i32)>) {
        self.clip = clip;
    }

    #[inline]
    fn clip_bounds(&self) -> (i32, i32, i32, i32) {
        if let Some((cx0, cy0, cx1, cy1)) = self.clip {
            (
                cx0.max(0),
                cy0.max(0),
                cx1.min(self.width as i32),
                cy1.min(self.height as i32),
            )
        } else {
            (0, 0, self.width as i32, self.height as i32)
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: i32, y: i32, color: [u8; 4], coverage: f32) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        if x < cx0 || y < cy0 || x >= cx1 || y >= cy1 {
            return;
        }
        let a = (coverage * (color[3] as f32 / 255.0)).clamp(0.0, 1.0);
        if a <= 0.002 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let inv = 1.0 - a;
        if self.is_bgra {
            self.data[idx] = (color[2] as f32 * a + self.data[idx] as f32 * inv).min(255.0) as u8;
            self.data[idx + 1] =
                (color[1] as f32 * a + self.data[idx + 1] as f32 * inv).min(255.0) as u8;
            self.data[idx + 2] =
                (color[0] as f32 * a + self.data[idx + 2] as f32 * inv).min(255.0) as u8;
            self.data[idx + 3] = 255;
        } else {
            self.data[idx] = (color[0] as f32 * a + self.data[idx] as f32 * inv).min(255.0) as u8;
            self.data[idx + 1] =
                (color[1] as f32 * a + self.data[idx + 1] as f32 * inv).min(255.0) as u8;
            self.data[idx + 2] =
                (color[2] as f32 * a + self.data[idx + 2] as f32 * inv).min(255.0) as u8;
            let dst_a = self.data[idx + 3] as f32 / 255.0;
            let out_a = (a + dst_a * inv).min(1.0);
            self.data[idx + 3] = (out_a * 255.0) as u8;
        }
    }

    pub fn fill_circle(&mut self, cx: f32, cy: f32, r: f32, color: [u8; 4]) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let min_x = ((cx - r - 1.5).floor() as i32).max(cx0);
        let max_x = ((cx + r + 1.5).ceil() as i32).min(cx1 - 1);
        let min_y = ((cy - r - 1.5).floor() as i32).max(cy0);
        let max_y = ((cy + r + 1.5).ceil() as i32).min(cy1 - 1);

        for y in min_y..=max_y {
            let dy = (y as f32 + 0.5) - cy;
            for x in min_x..=max_x {
                let dx = (x as f32 + 0.5) - cx;
                let d = (dx * dx + dy * dy).sqrt() - r;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    pub fn stroke_circle(&mut self, cx: f32, cy: f32, r: f32, width: f32, color: [u8; 4]) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let half = width * 0.5;
        let outer = r + half + 1.5;
        let min_x = ((cx - outer).floor() as i32).max(cx0);
        let max_x = ((cx + outer).ceil() as i32).min(cx1 - 1);
        let min_y = ((cy - outer).floor() as i32).max(cy0);
        let max_y = ((cy + outer).ceil() as i32).min(cy1 - 1);

        for y in min_y..=max_y {
            let dy = (y as f32 + 0.5) - cy;
            for x in min_x..=max_x {
                let dx = (x as f32 + 0.5) - cx;
                let d = ((dx * dx + dy * dy).sqrt() - r).abs() - half;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Anti-aliased line segment with round caps (capsule SDF).
    pub fn stroke_segment(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: [u8; 4],
    ) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let half = width * 0.5;
        let pad = half + 1.5;
        let min_x = ((x0.min(x1) - pad).floor() as i32).max(cx0);
        let max_x = ((x0.max(x1) + pad).ceil() as i32).min(cx1 - 1);
        let min_y = ((y0.min(y1) - pad).floor() as i32).max(cy0);
        let max_y = ((y0.max(y1) + pad).ceil() as i32).min(cy1 - 1);

        let vx = x1 - x0;
        let vy = y1 - y0;
        let len_sq = vx * vx + vy * vy;

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            for x in min_x..=max_x {
                let px = x as f32 + 0.5;
                let dist = if len_sq < 1e-6 {
                    ((px - x0).powi(2) + (py - y0).powi(2)).sqrt()
                } else {
                    let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
                    let cx = x0 + t * vx;
                    let cy = y0 + t * vy;
                    ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
                };
                let cov = (0.5 - (dist - half)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x, y, color, cov);
                }
            }
        }
    }

    /// Anti-aliased polyline rendered with a single uniform alpha pass (so translucent marker
    /// strokes never double-blend at segment joints).
    pub fn stroke_polyline(&mut self, points: &[(f32, f32)], width: f32, color: [u8; 4]) {
        if points.is_empty() {
            return;
        }
        if points.len() == 1 {
            self.fill_circle(points[0].0, points[0].1, width * 0.5, color);
            return;
        }

        if color[3] == 255 {
            for win in points.windows(2) {
                self.stroke_segment(win[0].0, win[0].1, win[1].0, win[1].1, width, color);
            }
            return;
        }

        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let half = width * 0.5;
        let pad = half + 1.5;

        // Sparse coverage accumulation: only pixels actually touched by a
        // segment are stored, so memory is proportional to the painted area
        // instead of the whole bounding box (a screen-wide diagonal used to
        // allocate a full-screen float buffer on every repaint).
        let capacity = points.len().saturating_mul(16).min(1 << 16);
        let mut cov_map: std::collections::HashMap<(i32, i32), f32> =
            std::collections::HashMap::with_capacity(capacity);

        for win in points.windows(2) {
            let (x0, y0) = win[0];
            let (x1, y1) = win[1];
            if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
                continue;
            }
            let sx0 = ((x0.min(x1) - pad).floor() as i32).max(cx0);
            let sx1 = ((x0.max(x1) + pad).ceil() as i32).min(cx1 - 1);
            let sy0 = ((y0.min(y1) - pad).floor() as i32).max(cy0);
            let sy1 = ((y0.max(y1) + pad).ceil() as i32).min(cy1 - 1);
            if sx0 > sx1 || sy0 > sy1 {
                continue;
            }
            let vx = x1 - x0;
            let vy = y1 - y0;
            let len_sq = vx * vx + vy * vy;

            for y in sy0..=sy1 {
                let py = y as f32 + 0.5;
                for x in sx0..=sx1 {
                    let px = x as f32 + 0.5;
                    let dist = if len_sq < 1e-6 {
                        ((px - x0).powi(2) + (py - y0).powi(2)).sqrt()
                    } else {
                        let t = (((px - x0) * vx + (py - y0) * vy) / len_sq).clamp(0.0, 1.0);
                        let cx = x0 + t * vx;
                        let cy = y0 + t * vy;
                        ((px - cx).powi(2) + (py - cy).powi(2)).sqrt()
                    };
                    let cov = (0.5 - (dist - half)).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let slot = cov_map.entry((x, y)).or_insert(0.0);
                        if cov > *slot {
                            *slot = cov;
                        }
                    }
                }
            }
        }

        // Each pixel is blended exactly once with its maximal coverage, so
        // iteration order does not affect the result.
        for ((x, y), cov) in cov_map {
            self.blend_pixel(x, y, color, cov);
        }
    }

    pub fn fill_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: [u8; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let bx = w * 0.5 - rad;
        let by = h * 0.5 - rad;

        let min_x = ((x - 1.5).floor() as i32).max(cx0);
        let max_x = ((x + w + 1.5).ceil() as i32).min(cx1 - 1);
        let min_y = ((y - 1.5).floor() as i32).max(cy0);
        let max_y = ((y + h + 1.5).ceil() as i32).min(cy1 - 1);

        for py in min_y..=max_y {
            let qy = ((py as f32 + 0.5) - cy).abs() - by;
            for px in min_x..=max_x {
                let qx = ((px as f32 + 0.5) - cx).abs() - bx;
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt()
                    + qx.max(qy).min(0.0)
                    - rad;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    pub fn stroke_rounded_rect(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        width: f32,
        color: [u8; 4],
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
        let half = width * 0.5;
        let cx = x + w * 0.5;
        let cy = y + h * 0.5;
        let bx = w * 0.5 - rad;
        let by = h * 0.5 - rad;

        let pad = half + 1.5;
        let min_x = ((x - pad).floor() as i32).max(cx0);
        let max_x = ((x + w + pad).ceil() as i32).min(cx1 - 1);
        let min_y = ((y - pad).floor() as i32).max(cy0);
        let max_y = ((y + h + pad).ceil() as i32).min(cy1 - 1);

        for py in min_y..=max_y {
            let qy = ((py as f32 + 0.5) - cy).abs() - by;
            for px in min_x..=max_x {
                let qx = ((px as f32 + 0.5) - cx).abs() - bx;
                let sdf = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt()
                    + qx.max(qy).min(0.0)
                    - rad;
                let d = sdf.abs() - half;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, color, cov);
                }
            }
        }
    }

    pub fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: [u8; 4]) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let x0 = x.max(cx0);
        let y0 = y.max(cy0);
        let x1 = (x + w).min(cx1);
        let y1 = (y + h).min(cy1);
        for py in y0..y1 {
            for px in x0..x1 {
                self.blend_pixel(px, py, color, 1.0);
            }
        }
    }

    pub fn stroke_rect_sharp(&mut self, x: f32, y: f32, w: f32, h: f32, width: f32, color: [u8; 4]) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        self.stroke_segment(x, y, x + w, y, width, color);
        self.stroke_segment(x + w, y, x + w, y + h, width, color);
        self.stroke_segment(x + w, y + h, x, y + h, width, color);
        self.stroke_segment(x, y + h, x, y, width, color);
    }

    pub fn stroke_dashed_rect(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        dash: i32,
        color_a: [u8; 4],
        color_b: [u8; 4],
    ) {
        if w <= 1 || h <= 1 {
            return;
        }
        let dash = dash.max(1); // avoid division by zero below
        let x1 = x + w - 1;
        let y1 = y + h - 1;
        for px in x..=x1 {
            let c = if ((px - x) / dash) % 2 == 0 {
                color_a
            } else {
                color_b
            };
            self.blend_pixel(px, y, c, 1.0);
            self.blend_pixel(px, y1, c, 1.0);
        }
        for py in y..=y1 {
            let c = if ((py - y) / dash) % 2 == 0 {
                color_a
            } else {
                color_b
            };
            self.blend_pixel(x, py, c, 1.0);
            self.blend_pixel(x1, py, c, 1.0);
        }
    }

    /// Anti-aliased filled triangle (used for crisp arrowheads).
    pub fn fill_triangle(&mut self, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32), color: [u8; 4]) {
        let (cx0, cy0, cx1, cy1) = self.clip_bounds();
        let min_x = ((p0.0.min(p1.0).min(p2.0) - 1.0).floor() as i32).max(cx0);
        let max_x = ((p0.0.max(p1.0).max(p2.0) + 1.0).ceil() as i32).min(cx1 - 1);
        let min_y = ((p0.1.min(p1.1).min(p2.1) - 1.0).floor() as i32).max(cy0);
        let max_y = ((p0.1.max(p1.1).max(p2.1) + 1.0).ceil() as i32).min(cy1 - 1);

        let area = edge_fn(p0, p1, p2);
        if area.abs() < 1e-4 {
            return;
        }
        let sign = if area > 0.0 { 1.0 } else { -1.0 };

        const OFFSETS: [(f32, f32); 4] = [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)];
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let mut inside = 0;
                for &(ox, oy) in &OFFSETS {
                    let pt = (x as f32 + ox, y as f32 + oy);
                    let e0 = edge_fn(p0, p1, pt) * sign;
                    let e1 = edge_fn(p1, p2, pt) * sign;
                    let e2 = edge_fn(p2, p0, pt) * sign;
                    if e0 >= 0.0 && e1 >= 0.0 && e2 >= 0.0 {
                        inside += 1;
                    }
                }
                if inside > 0 {
                    self.blend_pixel(x, y, color, inside as f32 * 0.25);
                }
            }
        }
    }
}

#[inline]
fn edge_fn(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translucent_diagonal_stays_on_the_line() {
        let mut data = vec![255u8; 20 * 20 * 4];
        let bg = data.clone();
        {
            let mut canvas = Canvas::from_rgba(&mut data, 20, 20).unwrap();
            canvas.stroke_polyline(
                &[(0.5, 0.5), (19.5, 19.5)],
                3.0,
                [255, 0, 0, 128],
            );
        }
        let px = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * 20 + x) * 4;
            [data[i], data[i + 1], data[i + 2], data[i + 3]]
        };
        // On the diagonal the translucent red must visibly blend...
        assert_ne!(px(10, 10), [255, 255, 255, 255]);
        assert!(px(10, 10)[0] > px(10, 10)[1]);
        // ...while off-diagonal corners stay untouched (no bbox artifacts).
        assert_eq!(px(0, 19), [255, 255, 255, 255]);
        assert_eq!(px(19, 0), [255, 255, 255, 255]);
        // Most of the 20x20 box is background: coverage is sparse.
        let changed = data
            .chunks_exact(4)
            .zip(bg.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        assert!(changed > 20 && changed < 200, "changed={changed}");
    }
}
