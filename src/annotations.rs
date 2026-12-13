use crate::canvas::Canvas;
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    None,
    Pen,
    Line,
    Arrow,
    Rect,
    Marker,
    Text,
}

#[derive(Debug, Clone)]
pub enum Annotation {
    Pen {
        points: Vec<(f32, f32)>,
        color: [u8; 4],
        width: f32,
    },
    Marker {
        points: Vec<(f32, f32)>,
        color: [u8; 4],
        width: f32,
    },
    Line {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Rect {
        start: (f32, f32),
        end: (f32, f32),
        color: [u8; 4],
        width: f32,
    },
    Text {
        pos: (f32, f32),
        content: String,
        color: [u8; 4],
        font_size: f32,
    },
}

pub fn load_system_font() -> Option<FontArc> {
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = fs::read(path) {
            if let Ok(font) = FontArc::try_from_vec(bytes) {
                return Some(font);
            }
        }
    }
    None
}

pub fn snap_angle_45(start: (f32, f32), end: (f32, f32)) -> (f32, f32) {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 1e-3 {
        return end;
    }
    let angle = dy.atan2(dx);
    let step = std::f32::consts::FRAC_PI_4;
    let snapped = (angle / step).round() * step;
    (start.0 + dist * snapped.cos(), start.1 + dist * snapped.sin())
}

pub fn render_annotations(
    canvas: &mut Canvas<'_>,
    annotations: &[Annotation],
    active: Option<&Annotation>,
    offset: (f32, f32),
    font: Option<&FontArc>,
    show_caret: bool,
) {
    for ann in annotations {
        draw_single_annotation(canvas, ann, offset, font, false);
    }
    if let Some(ann) = active {
        draw_single_annotation(canvas, ann, offset, font, show_caret);
    }
}

fn draw_single_annotation(
    canvas: &mut Canvas<'_>,
    ann: &Annotation,
    offset: (f32, f32),
    font: Option<&FontArc>,
    show_caret: bool,
) {
    let (ox, oy) = offset;
    match ann {
        Annotation::Pen {
            points,
            color,
            width,
        } => {
            let shifted: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x + ox, y + oy)).collect();
            canvas.stroke_polyline(&shifted, *width, *color);
        }
        Annotation::Marker {
            points,
            color,
            width,
        } => {
            let shifted: Vec<(f32, f32)> = points.iter().map(|&(x, y)| (x + ox, y + oy)).collect();
            let marker_color = [color[0], color[1], color[2], 102]; // ~40% translucent highlighter
            let marker_width = (*width * 5.0).clamp(12.0, 56.0);
            canvas.stroke_polyline(&shifted, marker_width, marker_color);
        }
        Annotation::Line {
            start,
            end,
            color,
            width,
        } => {
            canvas.stroke_segment(
                start.0 + ox,
                start.1 + oy,
                end.0 + ox,
                end.1 + oy,
                *width,
                *color,
            );
        }
        Annotation::Arrow {
            start,
            end,
            color,
            width,
        } => {
            let sx = start.0 + ox;
            let sy = start.1 + oy;
            let ex = end.0 + ox;
            let ey = end.1 + oy;
            let dx = ex - sx;
            let dy = ey - sy;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1.0 {
                return;
            }
            let ux = dx / len;
            let uy = dy / len;
            let head_len = (*width * 4.2).clamp(12.0, 36.0).min(len * 0.65);
            let head_half_w = head_len * 0.48;

            let shaft_ex = ex - ux * (head_len * 0.72);
            let shaft_ey = ey - uy * (head_len * 0.72);
            canvas.stroke_segment(sx, sy, shaft_ex, shaft_ey, *width, *color);

            let bx = ex - ux * head_len;
            let by = ey - uy * head_len;
            let px = -uy;
            let py = ux;
            let p_tip = (ex, ey);
            let p_left = (bx + px * head_half_w, by + py * head_half_w);
            let p_right = (bx - px * head_half_w, by - py * head_half_w);
            canvas.fill_triangle(p_tip, p_left, p_right, *color);
        }
        Annotation::Rect {
            start,
            end,
            color,
            width,
        } => {
            let x0 = start.0.min(end.0) + ox;
            let y0 = start.1.min(end.1) + oy;
            let w = (end.0 - start.0).abs();
            let h = (end.1 - start.1).abs();
            canvas.stroke_rect_sharp(x0, y0, w, h, *width, *color);
        }
        Annotation::Text {
            pos,
            content,
            color,
            font_size,
        } => {
            if let Some(f) = font {
                draw_text(
                    canvas,
                    f,
                    content,
                    pos.0 + ox + 1.0,
                    pos.1 + oy + 1.0,
                    *font_size,
                    [0, 0, 0, 165],
                    false,
                );
                draw_text(
                    canvas,
                    f,
                    content,
                    pos.0 + ox,
                    pos.1 + oy,
                    *font_size,
                    *color,
                    show_caret,
                );
            }
        }
    }
}

pub fn measure_text_width(font: &FontArc, text: &str, font_size: f32) -> f32 {
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let mut x = 0.0f32;
    let mut prev = None;
    for ch in text.chars() {
        let gid = font.glyph_id(ch);
        if let Some(p) = prev {
            x += scaled.kern(p, gid);
        }
        x += scaled.h_advance(gid);
        prev = Some(gid);
    }
    x
}

#[allow(clippy::too_many_arguments)]
pub fn draw_text(
    canvas: &mut Canvas<'_>,
    font: &FontArc,
    text: &str,
    x: f32,
    y: f32,
    font_size: f32,
    color: [u8; 4],
    show_caret: bool,
) {
    let scale = PxScale::from(font_size);
    let scaled = font.as_scaled(scale);
    let line_height = scaled.ascent() - scaled.descent() + scaled.line_gap();

    let mut cursor_x = x;
    let mut baseline_y = y + scaled.ascent();

    for (line_idx, line) in text.split('\n').enumerate() {
        if line_idx > 0 {
            cursor_x = x;
            baseline_y += line_height;
        }
        let mut prev_glyph = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(prev) = prev_glyph {
                cursor_x += scaled.kern(prev, gid);
            }
            let glyph = gid.with_scale_and_position(scale, point(cursor_x, baseline_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    canvas.blend_pixel(px, py, color, cov);
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev_glyph = Some(gid);
        }
    }

    if show_caret {
        let cx = cursor_x.round() as i32;
        let top = (baseline_y - scaled.ascent()).round() as i32;
        let bot = (baseline_y - scaled.descent()).round() as i32;
        for py in top..=bot {
            canvas.blend_pixel(cx, py, color, 1.0);
            canvas.blend_pixel(cx + 1, py, color, 1.0);
        }
    }
}

/// Renders `annotations` (in screen coordinates, shifted by `offset`) into an
/// existing RGBA8 buffer in place and forces an opaque alpha channel.
pub fn render_rgba_with_annotations(
    rgba: &mut [u8],
    width: u32,
    height: u32,
    annotations: &[Annotation],
    offset: (f32, f32),
    font: Option<&FontArc>,
) {
    if let Some(mut canvas) = Canvas::from_rgba(rgba, width, height) {
        render_annotations(&mut canvas, annotations, None, offset, font, false);
    }
    for px in rgba.chunks_exact_mut(4) {
        px[3] = 255;
    }
}

/// Renders the cropped screenshot + annotations into an unpremultiplied RGBA buffer.
/// Production code renders onto an already-cropped buffer via
/// [`render_rgba_with_annotations`]; this helper is kept for tests.
#[cfg(test)]
pub fn render_cropped_rgba(
    base_rgba: &[u8],
    base_w: u32,
    base_h: u32,
    crop_x: i32,
    crop_y: i32,
    crop_w: u32,
    crop_h: u32,
    annotations: &[Annotation],
    font: Option<&FontArc>,
) -> Option<Vec<u8>> {
    if crop_w == 0 || crop_h == 0 {
        return None;
    }
    let expected_src = (base_w as usize)
        .checked_mul(base_h as usize)
        .and_then(|n| n.checked_mul(4))?;
    if base_rgba.len() < expected_src {
        return None;
    }
    let out_len = (crop_w as usize)
        .checked_mul(crop_h as usize)
        .and_then(|n| n.checked_mul(4))?;
    let mut out = vec![0u8; out_len];
    let x0 = crop_x.clamp(0, base_w as i32) as usize;
    let y0 = crop_y.clamp(0, base_h as i32) as usize;
    let cw = (crop_w as usize).min(base_w as usize - x0);
    let ch = (crop_h as usize).min(base_h as usize - y0);

    let src_stride = (base_w as usize) * 4;
    let dst_stride = (crop_w as usize) * 4;
    for row in 0..ch {
        let s = (y0 + row) * src_stride + x0 * 4;
        let d = row * dst_stride;
        out[d..d + cw * 4].copy_from_slice(&base_rgba[s..s + cw * 4]);
    }

    render_rgba_with_annotations(
        &mut out,
        crop_w,
        crop_h,
        annotations,
        (-(x0 as f32), -(y0 as f32)),
        font,
    );
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_angle_45_snaps_horizontal_and_diagonal() {
        let h = snap_angle_45((0.0, 0.0), (100.0, 10.0));
        assert!((h.1).abs() < 1e-3);
        let d = snap_angle_45((0.0, 0.0), (100.0, 95.0));
        assert!((d.0 - d.1).abs() < 1e-2);
    }

    #[test]
    fn render_annotations_draws_visible_pixels() {
        let base = vec![255u8; 100 * 100 * 4];
        let anns = vec![
            Annotation::Pen {
                points: vec![(10.0, 10.0), (30.0, 30.0)],
                color: [232, 33, 39, 255],
                width: 3.0,
            },
            Annotation::Line {
                start: (10.0, 50.0),
                end: (90.0, 50.0),
                color: [0, 128, 255, 255],
                width: 3.0,
            },
            Annotation::Arrow {
                start: (20.0, 80.0),
                end: (80.0, 80.0),
                color: [0, 200, 0, 255],
                width: 3.0,
            },
            Annotation::Rect {
                start: (50.0, 10.0),
                end: (90.0, 40.0),
                color: [0, 0, 0, 255],
                width: 2.0,
            },
            Annotation::Marker {
                points: vec![(10.0, 65.0), (90.0, 65.0)],
                color: [255, 230, 0, 255],
                width: 3.0,
            },
        ];
        let out = render_cropped_rgba(&base, 100, 100, 0, 0, 100, 100, &anns, None).unwrap();
        let changed = out
            .chunks_exact(4)
            .filter(|px| px[0] != 255 || px[1] != 255 || px[2] != 255)
            .count();
        assert!(changed > 300, "Expected >300 drawn pixels, got {changed}");
    }
}
