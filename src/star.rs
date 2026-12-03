use std::f64::consts::PI;

const BRAILLE_BITS: [[u32; 2]; 4] = [
    [0x01, 0x08],
    [0x02, 0x10],
    [0x04, 0x20],
    [0x40, 0x80],
];

pub const STAR_MINI_FRAMES: &[char] = &['◬', '▲', '△', '▲', '│', '▲', '△', '▲'];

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

/// Builds the 3D wireframe geometry of the iconic TempleOS temple logo:
/// pediment (triangular roof), architrave, 4 classical columns (front & back), and 2-step base.
fn build_temple_segments() -> Vec<(Vec3, Vec3)> {
    let mut segs = Vec::with_capacity(96);

    let add_box = |segs: &mut Vec<(Vec3, Vec3)>, xw: f64, y0: f64, y1: f64, zw: f64| {
        for &z in &[zw, -zw] {
            segs.push(((-xw, y0, z), (xw, y0, z)));
            segs.push(((-xw, y1, z), (xw, y1, z)));
            segs.push(((-xw, y0, z), (-xw, y1, z)));
            segs.push(((xw, y0, z), (xw, y1, z)));
        }
        for &(x, y) in &[(-xw, y0), (xw, y0), (-xw, y1), (xw, y1)] {
            segs.push(((x, y, zw), (x, y, -zw)));
        }
    };

    // 1. Pediment (triangular temple roof) — front & back + ridge/eaves depth
    let rz = 0.30_f64;
    let apex_y = -0.94_f64;
    let eave_y = -0.44_f64;
    let eave_x = 0.96_f64;
    for &z in &[rz, -rz] {
        segs.push(((0.0, apex_y, z), (-eave_x, eave_y, z)));
        segs.push(((0.0, apex_y, z), (eave_x, eave_y, z)));
        segs.push(((-eave_x, eave_y, z), (eave_x, eave_y, z)));
        // Inner pediment tympanum triangle for crisp classical detail
        segs.push(((0.0, -0.78, z), (-0.62, -0.50, z)));
        segs.push(((0.0, -0.78, z), (0.62, -0.50, z)));
        segs.push(((-0.62, -0.50, z), (0.62, -0.50, z)));
    }
    segs.push(((0.0, apex_y, rz), (0.0, apex_y, -rz)));
    segs.push(((-eave_x, eave_y, rz), (-eave_x, eave_y, -rz)));
    segs.push(((eave_x, eave_y, rz), (eave_x, eave_y, -rz)));

    // 2. Architrave beam directly below the pediment
    add_box(&mut segs, 0.88, -0.44, -0.32, 0.28);

    // 3. Four classical columns (front & back rows for rich 3D parallax)
    let col_xs = [-0.66_f64, -0.22, 0.22, 0.66];
    let col_top = -0.32_f64;
    let col_bot = 0.62_f64;
    for &cx in &col_xs {
        // Front facade double-fluted shafts + capital/base
        let zf = 0.24_f64;
        segs.push(((cx - 0.04, col_top, zf), (cx - 0.04, col_bot, zf)));
        segs.push(((cx + 0.04, col_top, zf), (cx + 0.04, col_bot, zf)));
        segs.push(((cx - 0.08, col_top + 0.03, zf), (cx + 0.08, col_top + 0.03, zf)));
        segs.push(((cx - 0.08, col_bot - 0.03, zf), (cx + 0.08, col_bot - 0.03, zf)));
        // Back facade shafts
        let zb = -0.24_f64;
        segs.push(((cx, col_top, zb), (cx, col_bot, zb)));
    }

    // 4. Two-step classical base (stylobate)
    add_box(&mut segs, 0.86, 0.62, 0.77, 0.32);
    add_box(&mut segs, 0.98, 0.77, 0.93, 0.38);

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
