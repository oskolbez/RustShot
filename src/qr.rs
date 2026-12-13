use rqrr::PreparedImage;

/// Decodes every QR code found in an RGBA8 image.
///
/// Returns an empty vector when no QR code could be detected or decoded, and an
/// error only for invalid input buffers.
pub fn decode_qr_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<String>, String> {
    if width == 0 || height == 0 {
        return Err("Пустое изображение".into());
    }
    let w = width as usize;
    let h = height as usize;
    if rgba.len() < w * h * 4 {
        return Err("Буфер изображения меньше ожидаемого".into());
    }

    // rqrr works on luminance; use the standard luma coefficients.
    let mut img = PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let i = (y * w + x) * 4;
        let (r, g, b) = (rgba[i] as u32, rgba[i + 1] as u32, rgba[i + 2] as u32);
        ((r * 299 + g * 587 + b * 114) / 1000) as u8
    });

    let mut out = Vec::new();
    for grid in img.detect_grids() {
        if let Ok((_meta, content)) = grid.decode() {
            if !content.is_empty() {
                out.push(content);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrcode::QrCode;

    /// Renders a QR code as an RGBA bitmap: `scale` pixels per module and a
    /// `quiet` module quiet zone (required by the detector).
    fn qr_rgba_fixture(payload: &str, scale: usize, quiet: usize) -> (u32, u32, Vec<u8>) {
        let code = QrCode::new(payload.as_bytes()).expect("failed to encode test QR");
        let modules = code.width();
        let colors = code.to_colors();
        let side = (modules + quiet * 2) * scale;
        let mut rgba = vec![255u8; side * side * 4];
        for my in 0..modules {
            for mx in 0..modules {
                if colors[my * modules + mx] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let px = (quiet + mx) * scale + dx;
                            let py = (quiet + my) * scale + dy;
                            let i = (py * side + px) * 4;
                            rgba[i] = 0;
                            rgba[i + 1] = 0;
                            rgba[i + 2] = 0;
                            rgba[i + 3] = 255;
                        }
                    }
                }
            }
        }
        (side as u32, side as u32, rgba)
    }

    #[test]
    fn decodes_generated_qr_bitmap() {
        let (w, h, rgba) = qr_rgba_fixture("RustShot QR test", 4, 4);
        let codes = decode_qr_rgba(w, h, &rgba).expect("decode failed");
        assert_eq!(codes, vec!["RustShot QR test".to_string()]);
    }

    #[test]
    fn blank_image_has_no_qr() {
        let (w, h) = (64u32, 64u32);
        let rgba = vec![255u8; (w * h * 4) as usize];
        let codes = decode_qr_rgba(w, h, &rgba).expect("decode failed");
        assert!(codes.is_empty());
    }

    #[test]
    fn rejects_invalid_buffer() {
        assert!(decode_qr_rgba(0, 10, &[]).is_err());
        assert!(decode_qr_rgba(10, 10, &[0u8; 8]).is_err());
    }
}
