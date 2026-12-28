/// Procedurally generates the minimalist RoyoVoz icon (obsidian rounded square, crisp light ring, white sound waves).
/// Designed to pop clearly on BOTH dark and light Windows 11 taskbars, Desktop, and Explorer.
/// Returns RGBA pixels (`size * size * 4`).
pub fn generate_icon_rgba(size: usize) -> Vec<u8> {
    let mut buf = vec![0u8; size * size * 4];
    let sf = size as f32;
    let half = sf * 0.5;
    let radius = sf * 0.27;
    let ring_w = (sf * 0.055).max(1.2);

    // 5 bold symmetric vertical wave bars (matches the floating pill identity!)
    let bars: [(f32, f32); 5] = [
        (0.24, 0.24),
        (0.37, 0.45),
        (0.50, 0.64),
        (0.63, 0.45),
        (0.76, 0.24),
    ];
    let bar_w = (sf * 0.078).max(1.6);

    for py in 0..size {
        let y = py as f32 + 0.5;
        for px in 0..size {
            let x = px as f32 + 0.5;
            let dx = (x - half).abs();
            let dy = (y - half).abs();
            let qx = (dx - (half - 1.0 - radius)).max(0.0);
            let qy = (dy - (half - 1.0 - radius)).max(0.0);
            let dist = (qx * qx + qy * qy).sqrt() - radius;
            let bg_cov = (0.5 - dist).clamp(0.0, 1.0);
            if bg_cov <= 0.0 {
                continue;
            }

            // Deep obsidian fill + bright subtle outer ring so it stands out cleanly on dark taskbars too.
            let ring_cov = ((dist + ring_w) / 1.0).clamp(0.0, 1.0) * (0.5 - dist).clamp(0.0, 1.0);
            let mut r = 14.0 + ring_cov * 160.0;
            let mut g = 14.0 + ring_cov * 162.0;
            let mut b = 18.0 + ring_cov * 172.0;

            for &(cx_frac, h_frac) in &bars {
                let cx = cx_frac * sf;
                let hh = (h_frac * sf) * 0.5;
                let hw = bar_w * 0.5;
                let bx = (x - cx).abs();
                let by = (y - half).abs();
                let br = hw;
                let bqx = (bx - (hw - br)).max(0.0);
                let bqy = (by - (hh - br)).max(0.0);
                let bdist = (bqx * bqx + bqy * bqy).sqrt() - br;
                let bc = (0.5 - bdist).clamp(0.0, 1.0);
                if bc > 0.0 {
                    r = r * (1.0 - bc) + 255.0 * bc;
                    g = g * (1.0 - bc) + 255.0 * bc;
                    b = b * (1.0 - bc) + 255.0 * bc;
                }
            }

            let idx = (py * size + px) * 4;
            buf[idx] = r.round().clamp(0.0, 255.0) as u8;
            buf[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
            buf[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
            buf[idx + 3] = (bg_cov * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    buf
}

/// Encodes our procedural icon into a multi-size Windows `.ico` file (16, 32, 48, 64, 128, 256 px).
#[allow(dead_code)]
pub fn write_ico_file(path: &std::path::Path) -> anyhow::Result<()> {
    let sizes = [16usize, 32, 48, 64, 128, 256];
    let mut images: Vec<(usize, Vec<u8>)> = Vec::new();
    for s in sizes {
        let rgba = generate_icon_rgba(s);
        let mut dib = Vec::with_capacity(40 + s * s * 4 + s * ((s + 31) / 32) * 4);
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(s as i32).to_le_bytes());
        dib.extend_from_slice(&((s * 2) as i32).to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes());
        dib.extend_from_slice(&((s * s * 4) as u32).to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        for y in (0..s).rev() {
            for x in 0..s {
                let i = (y * s + x) * 4;
                dib.push(rgba[i + 2]);
                dib.push(rgba[i + 1]);
                dib.push(rgba[i]);
                dib.push(rgba[i + 3]);
            }
        }
        let row_bytes = ((s + 31) / 32) * 4;
        dib.resize(dib.len() + row_bytes * s, 0);
        images.push((s, dib));
    }

    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * images.len();
    for (s, dib) in &images {
        // In ICO format, 256px is encoded as byte 0.
        ico.push(if *s >= 256 { 0 } else { *s as u8 });
        ico.push(if *s >= 256 { 0 } else { *s as u8 });
        ico.push(0);
        ico.push(0);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(dib.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += dib.len();
    }
    for (_, dib) in images {
        ico.extend_from_slice(&dib);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, ico)?;
    Ok(())
}
