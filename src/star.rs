use std::f64::consts::PI;

const BRAILLE_BITS: [[u32; 2]; 4] = [
    [0x01, 0x08],
    [0x02, 0x10],
    [0x04, 0x20],
    [0x40, 0x80],
];

pub const STAR_MINI_FRAMES: &[char] = &['⚖', '⚔', '⚖', '⚔', '│', '⚔', '⚖', '⚔'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarAlert {
    Normal,
    Warn,
    Critical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarCell {
    pub ch: char,
    /// 0 = back, 1 = mid, 2 = front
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

/// Evaluates thermal/service health to tint the 3D star emblem.
pub fn compute_star_alert(gpu_temp_c: Option<f32>, has_failed_service: bool) -> StarAlert {
    if has_failed_service || gpu_temp_c.is_some_and(|t| t >= 82.0) {
        StarAlert::Critical
    } else if gpu_temp_c.is_some_and(|t| t >= 72.0) {
        StarAlert::Warn
    } else {
        StarAlert::Normal
    }
}

/// Builds the 3D wireframe geometry of the authentic TempleOS logo:
/// diagonal sword (bottom-left to top-right) + balanced scales of justice.
fn build_temple_segments() -> Vec<(Vec3, Vec3)> {
    let mut segs = Vec::with_capacity(96);

    // 1. Diagonal Sword (from bottom-left pommel to top-right tip)
    // Unit direction vector along the blade + perpendicular vector
    let (bx0, by0) = (-0.64_f64, 0.94_f64); // pommel
    let (gx, gy) = (-0.36_f64, 0.50_f64);   // crossguard center
    let (tx, ty) = (0.64_f64, -0.96_f64);   // sharp blade tip
    let dx = tx - bx0;
    let dy = ty - by0;
    let len = dx.hypot(dy);
    let (ux, uy) = (dx / len, dy / len);
    let (nx, ny) = (-uy, ux); // perpendicular to blade

    // Blade edges (front/back z = ±0.05) + raised 3D central ridge (z = ±0.10)
    let bw = 0.075_f64;
    let tip_base_x = tx - ux * 0.20;
    let tip_base_y = ty - uy * 0.20;
    for &z in &[0.04_f64, -0.04] {
        // Left & right blade edges from guard to near tip, then tapering to tip
        let (glx, gly) = (gx + nx * bw, gy + ny * bw);
        let (grx, gry) = (gx - nx * bw, gy - ny * bw);
        let (tlx, tly) = (tip_base_x + nx * bw, tip_base_y + ny * bw);
        let (trx, try_) = (tip_base_x - nx * bw, tip_base_y - ny * bw);
        segs.push(((glx, gly, z), (tlx, tly, z)));
        segs.push(((grx, gry, z), (trx, try_, z)));
        segs.push(((tlx, tly, z), (tx, ty, 0.0)));
        segs.push(((trx, try_, z), (tx, ty, 0.0)));
    }
    // Central fuller / spine giving crisp 3D blade thickness
    segs.push(((gx, gy, 0.10), (tx, ty, 0.0)));
    segs.push(((gx, gy, -0.10), (tx, ty, 0.0)));

    // Handle / grip below the crossguard
    let hw = 0.045_f64;
    for &z in &[0.04_f64, -0.04] {
        segs.push(((bx0 + nx * hw, by0 + ny * hw, z), (gx + nx * hw, gy + ny * hw, z)));
        segs.push(((bx0 - nx * hw, by0 - ny * hw, z), (gx - nx * hw, gy - ny * hw, z)));
        segs.push(((bx0 + nx * hw, by0 + ny * hw, z), (bx0 - nx * hw, by0 - ny * hw, z)));
    }

    // Crossguard with classic upturned horns toward the blade
    let gw = 0.27_f64;
    let gt = 0.055_f64;
    for &z in &[0.07_f64, -0.07] {
        let (l_bot_x, l_bot_y) = (gx + nx * gw - ux * gt, gy + ny * gw - uy * gt);
        let (r_bot_x, r_bot_y) = (gx - nx * gw - ux * gt, gy - ny * gw - uy * gt);
        let (l_top_x, l_top_y) = (gx + nx * gw + ux * (gt * 2.2), gy + ny * gw + uy * (gt * 2.2));
        let (r_top_x, r_top_y) = (gx - nx * gw + ux * (gt * 2.2), gy - ny * gw + uy * (gt * 2.2));
        let (l_mid_x, l_mid_y) = (gx + nx * (gw * 0.55) + ux * gt, gy + ny * (gw * 0.55) + uy * gt);
        let (r_mid_x, r_mid_y) = (gx - nx * (gw * 0.55) + ux * gt, gy - ny * (gw * 0.55) + uy * gt);
        segs.push(((l_bot_x, l_bot_y, z), (r_bot_x, r_bot_y, z)));
        segs.push(((l_bot_x, l_bot_y, z), (l_top_x, l_top_y, z)));
        segs.push(((r_bot_x, r_bot_y, z), (r_top_x, r_top_y, z)));
        segs.push(((l_top_x, l_top_y, z), (l_mid_x, l_mid_y, z)));
        segs.push(((r_top_x, r_top_y, z), (r_mid_x, r_mid_y, z)));
        segs.push(((l_mid_x, l_mid_y, z), (r_mid_x, r_mid_y, z)));
    }

    // 2. Scales of Justice: triangular golden beam across the upper-middle
    let beam_apex_y = -0.56_f64;
    let beam_y = -0.28_f64;
    let beam_x = 0.74_f64;
    for &z in &[0.07_f64, -0.07] {
        segs.push(((0.0, beam_apex_y, z), (-beam_x, beam_y, z)));
        segs.push(((0.0, beam_apex_y, z), (beam_x, beam_y, z)));
        segs.push(((-beam_x, beam_y, z), (beam_x, beam_y, z)));
    }
    segs.push(((0.0, beam_apex_y, 0.07), (0.0, beam_apex_y, -0.07)));
    segs.push(((-beam_x, beam_y, 0.07), (-beam_x, beam_y, -0.07)));
    segs.push(((beam_x, beam_y, 0.07), (beam_x, beam_y, -0.07)));

    // 3. Left & Right hanging chains + scale pans
    let pan_top_y = 0.22_f64;
    let pan_bot_y = 0.34_f64;
    let pan_half = 0.19_f64;
    for &sx in &[-beam_x, beam_x] {
        // Chains in a V from beam tip to pan rim (front & back depth for 3D)
        segs.push(((sx, beam_y, 0.0), (sx - pan_half, pan_top_y, 0.04)));
        segs.push(((sx, beam_y, 0.0), (sx + pan_half, pan_top_y, 0.04)));
        segs.push(((sx, beam_y, 0.0), (sx, pan_top_y, -0.09)));

        // Pan bowl rim + rounded bottom
        for &z in &[0.05_f64, -0.05] {
            segs.push(((sx - pan_half, pan_top_y, z), (sx + pan_half, pan_top_y, z)));
            segs.push(((sx - pan_half, pan_top_y, z), (sx - pan_half * 0.55, pan_bot_y, z)));
            segs.push(((sx - pan_half * 0.55, pan_bot_y, z), (sx + pan_half * 0.55, pan_bot_y, z)));
            segs.push(((sx + pan_half * 0.55, pan_bot_y, z), (sx + pan_half, pan_top_y, z)));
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

        let proj = |p: Vec3| -> Vec3 {
            let (x, y, z) = p;
            let x1 = x * cy + z * sy;
            let z1 = -x * sy + z * cy;
            let y2 = y * cx - z1 * sx;
            let z2 = y * sx + z1 * cx;
            let dist = 3.4;
            let scale = dist / (dist - z2);
            let px = (x1 * scale) * (pw * 0.44) + (pw - 1.0) / 2.0;
            let py = (y2 * scale) * (ph * 0.44) + (ph - 1.0) / 2.0;
            (px, py, z2)
        };

        for &(p0, p1) in &segs {
            let (x0, y0, z0) = proj(p0);
            let (x1, y1, z1) = proj(p1);
            let steps = ((x1 - x0).hypot(y1 - y0) * 1.5).max(1.0) as usize;
            for i in 0..=steps {
                let t = i as f64 / steps as f64;
                let px = (x0 + (x1 - x0) * t).round() as isize;
                let py = (y0 + (y1 - y0) * t).round() as isize;
                if px >= 0 && px < pw as isize && py >= 0 && py < ph as isize {
                    let (pxu, pyu) = (px as usize, py as usize);
                    let (r, c) = (pyu / 4, pxu / 2);
                    mask[r][c] |= BRAILLE_BITS[pyu % 4][pxu % 2];
                    let zz = z0 + (z1 - z0) * t;
                    if zz > zmax[r][c] {
                        zmax[r][c] = zz;
                    }
                }
            }
        }

        let mut frame = Vec::with_capacity(h_cells);
        for r in 0..h_cells {
            let mut row = Vec::with_capacity(w_cells);
            for c in 0..w_cells {
                let ch = char::from_u32(0x2800 | mask[r][c]).unwrap_or('⠀');
                let z = zmax[r][c];
                let depth = if z > 0.22 {
                    2
                } else if z >= -0.22 {
                    1
                } else {
                    0
                };
                row.push(StarCell { ch, depth });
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
