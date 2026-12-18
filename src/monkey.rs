//! Directional edge blur for a cursor drawn separately by Windows.
use crate::{platform::Sprite, renderer::Point};

pub(super) struct Trail {
    direction: [f64; 2],
    length: f64,
    opacity: f64,
}

pub(super) fn sample(points: &[Point], now: f64, strength: i32) -> Option<Trail> {
    let (&last, history) = points.split_last()?;
    let &prev = history.last()?;
    let age = (now - last.t).max(0.);
    let interval = last.t - prev.t;
    if strength <= 0 || interval <= 0. || interval > 32. || age >= 16. {
        return None;
    }

    // Prefer a short baseline over frame deltas. Do not average across a
    // reversal or a right-angle turn, even if both happened in one frame.
    let mut start = prev;
    for (segments, &p) in history.iter().rev().enumerate().skip(1) {
        if (segments >= 2 && last.t - start.t >= 6.) || last.t - p.t > 2. * interval.max(8.) {
            break;
        }
        let dot = (last.x - start.x) * (start.x - p.x) + (last.y - start.y) * (start.y - p.y);
        if dot <= 0. {
            break;
        }
        start = p;
    }
    let dx = last.x - start.x;
    let dy = last.y - start.y;
    let distance = dx.hypot(dy);
    let dt = last.t - start.t;
    let speed = distance / dt.max(2.);
    let length = (speed * 16.).min(16.) * strength.clamp(0, 300) as f64 / 100.;
    if length < 0.35 {
        return None;
    }

    let grace = interval.clamp(2., 8.);
    let opacity = ((16. - age) / (16. - grace)).clamp(0., 1.);
    Some(Trail {
        direction: [dx / distance, dy / distance],
        length,
        opacity,
    })
}

impl Trail {
    // Extend the canvas only behind the measured hotspot.
    pub(super) fn extent(&self) -> [i32; 2] {
        self.direction.map(|d| -(d * self.length).round() as i32)
    }

    pub(super) fn paint(&self, sprite: &Sprite, pixels: &mut [u32]) {
        let [dx, dy] = self.extent();
        let width = sprite.w + dx.unsigned_abs() as usize;
        let height = sprite.h + dy.unsigned_abs() as usize;
        let left = (-dx).max(0) as usize;
        let top = (-dy).max(0) as usize;
        let source = |x: usize, y: usize| {
            let u = x.wrapping_sub(left);
            let v = y.wrapping_sub(top);
            if u < sprite.w && v < sprite.h {
                sprite.pixels[v * sprite.w + u]
            } else {
                0
            }
        };

        // Sweep from the leading edge toward the tail. Each pixel inherits a
        // fraction of the previous scanline, interpolated at the travel angle.
        let [vx, vy] = self.direction;
        let horizontal = vx.abs() >= vy.abs();
        let (major, minor, lines, span) = if horizontal {
            (vx, vy, width, height)
        } else {
            (vy, vx, height, width)
        };
        let index = |line: usize, i: usize| {
            let j = if major > 0. { lines - 1 - line } else { line };
            if horizontal {
                i * width + j
            } else {
                j * width + i
            }
        };
        let slope = (minor / major).abs();
        let decay = (-4. / (self.length * major.abs())).exp();
        let gain = (self.opacity * 0.36 * (self.length / 4.).min(1.)) as f32;
        let a = (decay * (1. - slope)) as f32;
        let b = (decay * slope) as f32;
        let c = (1. - decay) as f32;
        for line in 0..lines {
            for i in 0..span {
                let dst = index(line, i);
                let current = source(dst % width, dst / width).to_le_bytes();
                let mut direct = [0; 4];
                let mut adjacent = [0; 4];
                if line > 0 {
                    direct = pixels[index(line - 1, i)].to_le_bytes();
                    let neighbor = if minor > 0. { i + 1 } else { i.wrapping_sub(1) };
                    if neighbor < span {
                        adjacent = pixels[index(line - 1, neighbor)].to_le_bytes();
                    }
                }
                pixels[dst] = u32::from_le_bytes(std::array::from_fn(|k| {
                    (a * direct[k] as f32 + b * adjacent[k] as f32 + c * current[k] as f32).round()
                        as u8
                }));
            }
        }
        // Windows already draws the pointer. Keep only coverage outside it.
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let mask = source(i % width, i / width) >> 24;
            let scale = if mask == 0 { gain } else { 0. };
            *pixel = u32::from_le_bytes(
                pixel
                    .to_le_bytes()
                    .map(|v| (v as f32 * scale).round() as u8),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(x: f64, y: f64, t: f64) -> Point {
        Point { x, y, t }
    }

    #[test]
    fn reverses_and_stops() {
        let path = [point(0., 0., 0.), point(100., 0., 16.), point(99., 0., 32.)];
        assert!(sample(&path[..1], 0., 100).is_none());
        assert_eq!(sample(&path[..2], 16., 100).unwrap().extent(), [-16, 0]);
        let reverse = sample(&path, 32., 100).unwrap();
        assert_eq!(reverse.direction, [-1., 0.]);
        assert!(sample(&path, 48., 100).is_none());
        assert!(sample(&path, 32., 0).is_none());
    }

    #[test]
    fn no_cursor_copy_or_gaps_at_max_strength() {
        let path = [point(0., 0., 0.), point(0., 100., 16.)];
        let trail = sample(&path, 16., 300).unwrap();
        assert_eq!(trail.extent(), [0, -48]);
        let sprite = Sprite {
            w: 1,
            h: 8,
            hot_x: 0,
            hot_y: 0,
            pixels: vec![0xffffffff; 8],
        };
        let mut pixels = [0; 56];
        trail.paint(&sprite, &mut pixels);
        assert!(pixels[48..].iter().all(|p| *p == 0));
        assert!(pixels[47] > 0);
        assert!(pixels[..48].windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn follows_latest_turn_before_next_frame() {
        let path = [
            point(0., 0., 0.),
            point(10., 0., 2.),
            point(10., 2., 4.),
            point(10., 4., 6.),
        ];
        let trail = sample(&path, 7., 50).unwrap();
        assert_eq!(trail.direction, [0., 1.]);
        assert_eq!(trail.extent(), [0, -8]);
        assert!(sample(&path, 14., 50).unwrap().opacity < trail.opacity);
    }
}
