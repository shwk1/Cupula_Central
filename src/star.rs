use std::f64::consts::PI;

const BRAILLE_BITS: [[u32; 2]; 4] = [
    [0x01, 0x08],
    [0x02, 0x10],
    [0x04, 0x20],
    [0x40, 0x80],
];

pub const STAR_MINI_FRAMES: &[char] = &['|', '/', '-', '\\', '|', '/', '-', '\\'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarAlert {
    Normal,
    Warn,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarCell {
    pub ch: char,
    /// Material / shading channel: 2 = Gold (scales/guard), 1 = Silver blade, 0 = Cyan chains/back
    pub depth: u8,
}

pub type StarFrame = Vec<Vec<StarCell>>;

type Vec3 = (f64, f64, f64);

/// Maps system load (0..=100) to rotation speed (frames per 100ms tick).
pub fn reactive_frame_step(load_pct: u8) -> usize {
    if load_pct >= 75 {
        3
    } else if load_pct >= 40 {
        2
    } else {
        1
    }
}

/// Evaluates thermal/service health to tint the 3D emblem.
pub fn compute_star_alert(gpu_temp_c: Option<f32>, has_failed_service: bool) -> StarAlert {
    if has_failed_service || gpu_temp_c.is_some_and(|t| t >= 82.0) {
        StarAlert::Critical
    } else if gpu_temp_c.is_some_and(|t| t >= 72.0) {
        StarAlert::Warn
    } else {
        StarAlert::Normal
    }
}

/// Builds the detailed 3D geometry of the authentic TempleOS logo:
/// - Silver diagonal sword (filled blade + fuller + grip) -> mat 1
/// - Golden crossguard, filled triangular scale beam & filled scale pans -> mat 2
/// - Hanging scale chains -> mat 0
fn build_temple_segments() -> Vec<(Vec3, Vec3, u8)> {
    let mut segs: Vec<(Vec3, Vec3, u8)> = Vec::with_capacity(180);

    // 1. Diagonal Sword (bottom-left pommel to top-right sharp tip)
    let (bx0, by0) = (-0.64_f64, 0.94_f64);
    let (gx, gy) = (-0.34_f64, 0.48_f64);
    let (tx, ty) = (0.64_f64, -0.96_f64);
    let dx = tx - bx0;
    let dy = ty - by0;
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux);

    // Solid-shaded blade (multiple parallel ribs + beveled edges + tip taper)
    let bw = 0.085_f64;
    let tip_base_x = tx - ux * 0.22;
    let tip_base_y = ty - uy * 0.22;
    for &frac in &[-1.0_f64, -0.5, 0.0, 0.5, 1.0] {
        let z = if frac.abs() < 0.1 { 0.09 } else { 0.03 };
        let w = bw * frac;
        segs.push(((gx + nx * w, gy + ny * w, z), (tip_base_x + nx * w, tip_base_y + ny * w, z), 1));
        segs.push(((tip_base_x + nx * w, tip_base_y + ny * w, z), (tx, ty, 0.0), 1));
        segs.push(((gx + nx * w, gy + ny * w, -z), (tip_base_x + nx * w, tip_base_y + ny * w, -z), 0));
    }

    // Grip / handle below crossguard (filled silver/cyan)
    let hw = 0.055_f64;
    for &frac in &[-1.0_f64, 0.0, 1.0] {
        let w = hw * frac;
        segs.push(((bx0 + nx * w, by0 + ny * w, 0.04), (gx + nx * w, gy + ny * w, 0.04), 1));
        segs.push(((bx0 + nx * w, by0 + ny * w, -0.04), (gx + nx * w, gy + ny * w, -0.04), 0));
    }
    segs.push(((bx0 + nx * hw, by0 + ny * hw, 0.04), (bx0 - nx * hw, by0 - ny * hw, 0.04), 1));

    // Golden Crossguard with classic upturned horns (filled)
    let gw = 0.28_f64;
    let gt = 0.06_f64;
    for &z in &[0.07_f64, -0.07] {
        for &s in &[-1.0_f64, -0.3, 0.4, 1.0] {
            let ox = ux * gt * s;
            let oy = uy * gt * s;
            segs.push(((gx + nx * gw + ox, gy + ny * gw + oy, z), (gx - nx * gw + ox, gy - ny * gw + oy, z), 2));
        }
        // Upturned horns at both tips of the crossguard
        segs.push(((gx + nx * gw - ux * gt, gy + ny * gw - uy * gt, z), (gx + nx * gw + ux * (gt * 2.5), gy + ny * gw + uy * (gt * 2.5), z), 2));
        segs.push(((gx - nx * gw - ux * gt, gy - ny * gw - uy * gt, z), (gx - nx * gw + ux * (gt * 2.5), gy - ny * gw + uy * (gt * 2.5), z), 2));
    }

    // 2. Scales of Justice: filled golden triangular beam
    let beam_apex_y = -0.58_f64;
    let beam_y = -0.28_f64;
    let beam_x = 0.78_f64;
    for &z in &[0.06_f64, -0.06] {
        // Horizontal fill scanlines inside the triangular beam
        for step in 0..=8 {
            let t = step as f64 / 8.0; // 0 = apex, 1 = bottom base
            let y = beam_apex_y + (beam_y - beam_apex_y) * t;
            let x = beam_x * t;
            segs.push(((-x, y, z), (x, y, z), 2));
        }
        segs.push(((0.0, beam_apex_y, z), (-beam_x, beam_y, z), 2));
        segs.push(((0.0, beam_apex_y, z), (beam_x, beam_y, z), 2));
    }

    // 3. Hanging chains (cyan) + filled golden scale pans
    let pan_top_y = 0.22_f64;
    let pan_bot_y = 0.36_f64;
    let pan_half = 0.21_f64;
    for &sx in &[-beam_x, beam_x] {
        // Crisp hanging cords
        segs.push(((sx, beam_y, 0.0), (sx - pan_half, pan_top_y, 0.05), 0));
        segs.push(((sx, beam_y, 0.0), (sx + pan_half, pan_top_y, 0.05), 0));
        segs.push(((sx, beam_y, 0.0), (sx, pan_top_y, -0.09), 0));

        // Filled golden pan bowls
        for &z in &[0.05_f64, -0.05] {
            for step in 0..=4 {
                let t = step as f64 / 4.0;
                let y = pan_top_y + (pan_bot_y - pan_top_y) * t;
                let half = pan_half * (1.0 - 0.45 * t * t);
                segs.push(((sx - half, y, z), (sx + half, y, z), 2));
            }
        }
    }

    segs
}

pub fn precompute_star_frames(
    w_cells: usize,
    h_cells: usize,
    num_frames: usize,
    tilt_x: f64,
) -> Vec<StarFrame> {
    let segs = build_temple_segments();
    let pw = (w_cells * 2) as f64;
    let ph = (h_cells * 4) as f64;
    let (cx, sx) = (tilt_x.cos(), tilt_x.sin());
    let mut frames = Vec::with_capacity(num_frames);

    for f in 0..num_frames {
        let ang = (2.0 * PI * f as f64) / num_frames as f64;
        let (cy, sy) = (ang.cos(), ang.sin());
        let mut mask = vec![vec![0u32; w_cells]; h_cells];
        let mut zmax = vec![vec![-9.0_f64; w_cells]; h_cells];
        let mut mat_grid = vec![vec![0u8; w_cells]; h_cells];

        let proj = |p: Vec3| -> Vec3 {
            let (x, y, z) = p;
            let x1 = x * cy + z * sy;
            let z1 = -x * sy + z * cy;
            let y2 = y * cx - z1 * sx;
            let z2 = y * sx + z1 * cx;
            let dist = 3.5;
            let scale = dist / (dist - z2);
            let px = (x1 * scale) * (pw * 0.45) + (pw - 1.0) / 2.0;
            let py = (y2 * scale) * (ph * 0.45) + (ph - 1.0) / 2.0;
            (px, py, z2)
        };

        for &(p0, p1, mat) in &segs {
            let (x0, y0, z0) = proj(p0);
            let (x1, y1, z1) = proj(p1);
            let steps = ((x1 - x0).hypot(y1 - y0) * 1.6).max(1.0) as usize;
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let px = (x0 + (x1 - x0) * t).round() as isize;
                let py = (y0 + (y1 - y0) * t).round() as isize;
                if px >= 0 && px < pw as isize && py >= 0 && py < ph as isize {
                    let (pxu, pyu) = (px as usize, py as usize);
                    let (r, c) = (pyu / 4, pxu / 2);
                    mask[r][c] |= BRAILLE_BITS[pyu % 4][pxu % 2];
                    let zz = z0 + (z1 - z0) * t;
                    // Gold/Silver front parts win depth tie-breakers cleanly
                    let bias = zz + (mat as f64) * 0.08;
                    if bias > zmax[r][c] {
                        zmax[r][c] = bias;
                        mat_grid[r][c] = mat;
                    }
                }
            }
        }

        let mut frame = Vec::with_capacity(h_cells);
        for r in 0..h_cells {
            let mut row = Vec::with_capacity(w_cells);
            for c in 0..w_cells {
                let ch = char::from_u32(0x2800 | mask[r][c]).unwrap_or('⠀');
                row.push(StarCell {
                    ch,
                    depth: mat_grid[r][c],
                });
            }
            frame.push(row);
        }
        frames.push(frame);
    }
    frames
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precomputes_non_empty_braille_star_frames() {
        let frames = precompute_star_frames(15, 7, 36, 0.22);
        assert_eq!(frames.len(), 36);
        assert_eq!(frames[0].len(), 7);
        assert_eq!(frames[0][0].len(), 15);
        let lit_cells = frames[0]
            .iter()
            .flatten()
            .filter(|cell| cell.ch != '⠀')
            .count();
        assert!(lit_cells > 20, "expected visible Braille star, got {lit_cells}");
    }

    #[test]
    fn reactive_speed_and_alert_thresholds() {
        assert_eq!(reactive_frame_step(10), 1);
        assert_eq!(reactive_frame_step(50), 2);
        assert_eq!(reactive_frame_step(90), 3);
        assert_eq!(compute_star_alert(Some(55.0), false), StarAlert::Normal);
        assert_eq!(compute_star_alert(Some(75.0), false), StarAlert::Warn);
        assert_eq!(compute_star_alert(Some(85.0), false), StarAlert::Critical);
        assert_eq!(compute_star_alert(Some(50.0), true), StarAlert::Critical);
    }
}
