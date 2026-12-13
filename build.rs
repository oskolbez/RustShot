//! Embeds the application icon and version info into the binary.
//!
//! Everything is generated here (no binary assets in the repo): the icon
//! pixels replicate the in-memory tray icon (dark disc, red ring, white
//! centre), rendered as BMP ICO entries for small sizes and a PNG entry for
//! 256x256. If no resource compiler (`llvm-windres`/`windres`) is found the
//! build continues without resources instead of failing.

use std::env;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

fn render_rgba(size: u32) -> Vec<u8> {
    let n = size as f32;
    let cx = n * 0.5;
    let cy = n * 0.5;
    let outer_r = 14.5 / 32.0 * n;
    let ring_r = 10.0 / 32.0 * n;
    let ring_half = 1.3 / 32.0 * n;
    let center_r = 4.0 / 32.0 * n;

    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let i = ((y * size + x) * 4) as usize;
            let mut px = [0u8; 4];
            blend(&mut px, [32, 37, 48], (0.5 - (d - outer_r)).clamp(0.0, 1.0));
            let ring_cov = (0.5 - ((d - ring_r).abs() - ring_half)).clamp(0.0, 1.0);
            blend(&mut px, [232, 65, 72], ring_cov);
            let center_cov = (0.5 - (d - center_r)).clamp(0.0, 1.0);
            blend(&mut px, [245, 247, 250], center_cov);
            rgba[i..i + 4].copy_from_slice(&px);
        }
    }
    rgba
}

/// Simple non-premultiplied "over" blending, mirroring the app's canvas.
fn blend(px: &mut [u8; 4], color: [u8; 3], cov: f32) {
    if cov <= 0.0 {
        return;
    }
    let dst_a = px[3] as f32 / 255.0;
    let out_a = cov + dst_a * (1.0 - cov);
    for ch in 0..3 {
        px[ch] = (color[ch] as f32 * cov + px[ch] as f32 * dst_a * (1.0 - cov)).round() as u8;
    }
    px[3] = (out_a * 255.0).round() as u8;
}

fn encode_png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(rgba).expect("png data");
    }
    out
}

fn encode_bmp_entry(size: u32, rgba: &[u8]) -> Vec<u8> {
    let xor_bytes = (size * size * 4) as usize;
    let and_row_bytes = (size.div_ceil(32) * 4) as usize;
    let and_bytes = and_row_bytes * size as usize;
    let mut out = Vec::with_capacity(40 + xor_bytes + and_bytes);
    // BITMAPINFOHEADER; height is doubled (XOR + AND masks).
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(size as i32).to_le_bytes());
    out.extend_from_slice(&(size as i32 * 2).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((xor_bytes + and_bytes) as u32).to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    // XOR mask: BGRA, bottom-up.
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            out.push(rgba[i + 2]);
            out.push(rgba[i + 1]);
            out.push(rgba[i]);
            out.push(rgba[i + 3]);
        }
    }
    // AND mask: 1 = transparent, rows padded to 32 bits, bottom-up.
    for y in (0..size).rev() {
        let mut row = vec![0u8; and_row_bytes];
        for x in 0..size {
            let alpha = rgba[((y * size + x) * 4 + 3) as usize];
            if alpha < 128 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

fn write_ico(path: &Path) -> std::io::Result<()> {
    let sizes: [u32; 4] = [16, 32, 48, 256];
    let mut entries: Vec<(u32, Vec<u8>)> = Vec::new();
    for &size in &sizes {
        let rgba = render_rgba(size);
        let data = if size >= 256 {
            encode_png(size, &rgba)
        } else {
            encode_bmp_entry(size, &rgba)
        };
        entries.push((size, data));
    }

    let count = entries.len() as u16;
    let header_size = 6 + 16 * entries.len() as u32;
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = header_size;
    for (size, data) in &entries {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim);
        out.push(dim);
        out.push(0); // palette colours
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bit count
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &entries {
        out.extend_from_slice(data);
    }
    fs::write(path, out)
}

fn find_windres() -> Option<PathBuf> {
    if let Some(dir) = env::var_os("WINDRES") {
        let p = PathBuf::from(dir);
        if p.exists() {
            return Some(p);
        }
    }
    let candidates = ["llvm-windres", "windres"];
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            for cand in candidates {
                for ext in ["exe", ""] {
                    let name = if ext.is_empty() {
                        cand.to_string()
                    } else {
                        format!("{cand}.{ext}")
                    };
                    let p = dir.join(name);
                    if p.exists() {
                        return Some(p);
                    }
                }
            }
        }
    }
    // Fall back to a WinGet-installed LLVM-MinGW tree.
    let local = env::var_os("LOCALAPPDATA")?;
    let packages = PathBuf::from(local).join("Microsoft/WinGet/Packages");
    for entry in fs::read_dir(&packages).ok()? {
        let Ok(entry) = entry else { continue };
        if !entry
            .file_name()
            .to_string_lossy()
            .starts_with("MartinStorsjo.LLVM-MinGW")
        {
            continue;
        }
        for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
            let bin = sub.path().join("bin");
            for cand in candidates {
                let p = bin.join(format!("{cand}.exe"));
                if p.exists() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let Some(out_dir) = env::var_os("OUT_DIR") else {
        return;
    };
    let out_dir = PathBuf::from(out_dir);
    let ico_path = out_dir.join("rustshot.ico");
    if let Err(e) = write_ico(&ico_path) {
        println!("cargo:warning=icon generation failed: {e}");
        return;
    }

    let ico_rc_path = ico_path.to_string_lossy().replace('\\', "\\\\");
    let rc = format!(
        "1 ICON \"{ico_rc_path}\"\n\
         \n\
         1 VERSIONINFO\n\
         \x20FILEVERSION 1,0,0,0\n\
         \x20PRODUCTVERSION 1,0,0,0\n\
         \x20FILEFLAGSMASK 0x3fL\n\
         \x20FILEFLAGS 0x0L\n\
         \x20FILEOS 0x40004L\n\
         \x20FILETYPE 0x1L\n\
         \x20FILESUBTYPE 0x0L\n\
         BEGIN\n\
         \x20BLOCK \"StringFileInfo\"\n\
         \x20BEGIN\n\
         \x20\x20BLOCK \"040904B0\"\n\
         \x20\x20BEGIN\n\
         \x20\x20\x20VALUE \"CompanyName\", \"RustShot\"\n\
         \x20\x20\x20VALUE \"FileDescription\", \"Fast, lightweight local Lightshot replacement\"\n\
         \x20\x20\x20VALUE \"FileVersion\", \"1.0.0.0\"\n\
         \x20\x20\x20VALUE \"InternalName\", \"rustshot\"\n\
         \x20\x20\x20VALUE \"OriginalFilename\", \"rustshot.exe\"\n\
         \x20\x20\x20VALUE \"ProductName\", \"RustShot\"\n\
         \x20\x20\x20VALUE \"ProductVersion\", \"1.0.0.0\"\n\
         \x20\x20END\n\
         \x20END\n\
         \x20BLOCK \"VarFileInfo\"\n\
         \x20BEGIN\n\
         \x20\x20VALUE \"Translation\", 0x409, 1200\n\
         \x20END\n\
         END\n"
    );
    let rc_path = out_dir.join("rustshot.rc");
    if let Err(e) = fs::write(&rc_path, rc) {
        println!("cargo:warning=resource script write failed: {e}");
        return;
    }

    let Some(windres) = find_windres() else {
        println!("cargo:warning=no llvm-windres/windres found; building without icon/version resources");
        return;
    };
    let obj_path = out_dir.join("rustshot_res.o");
    // `cargo:rustc-link-arg` cannot reliably carry paths with spaces to the
    // linker; skip resources rather than break the build in such checkouts.
    if obj_path.to_string_lossy().contains(' ') {
        println!("cargo:warning=build path contains spaces; building without resources");
        return;
    }
    let status = Command::new(&windres)
        .args(["-O", "coff", "-i"])
        .arg(&rc_path)
        .args(["-o"])
        .arg(&obj_path)
        .status();
    match status {
        Ok(s) if s.success() => {
            println!("cargo:rustc-link-arg={}", obj_path.display());
        }
        Ok(s) => println!("cargo:warning=windres failed with {s}; building without resources"),
        Err(e) => println!("cargo:warning=failed to run windres: {e}"),
    }
}
