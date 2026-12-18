//! Estimate motion at the newest mouse report, then place GPUI's directional
//! exposure at the estimated display position. Coordinates are physical pixels.
use crate::renderer::Point;

pub(super) struct Trail {
    direction: [f64; 2],
    advance: f64,
    length: f64,
    opacity: f64,
}

pub(super) fn sample(points: &[Point], now: f64, lead: f64, strength: i32) -> Option<Trail> {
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
    let mut segments = 1;
    for &p in history.iter().rev().skip(1) {
        if (segments >= 2 && last.t - start.t >= 6.) || last.t - p.t > 2. * interval.max(8.) {
            break;
        }
        let dot = (last.x - start.x) * (start.x - p.x) + (last.y - start.y) * (start.y - p.y);
        if dot <= 0. {
            break;
        }
        start = p;
        segments += 1;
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

    // One isolated jump may be a pointer warp. Only extrapolate after a
    // second consistent report. Withdraw prediction if reports dry up.
    let grace = interval.clamp(2., 8.);
    let opacity = ((16. - age) / (16. - grace)).clamp(0., 1.);
    let advance = if lead > 0. && segments >= 2 {
        let confidence = (1. - (age - grace).max(0.) / 6.).max(0.);
        (speed * (lead + age)).min(32.) * confidence
    } else {
        0.
    };
    Some(Trail {
        direction: [dx / distance, dy / distance],
        advance,
        length,
        opacity,
    })
}

impl Trail {
    pub(super) fn samples(self) -> impl Iterator<Item = (i32, i32, u32)> {
        let count = (self.length / 3.).ceil().clamp(3., 12.) as u32;
        let gain = (self.length / 16.).max(1.);
        (1..=count).rev().map(move |i| {
            let fraction = i as f64 / (count + 1) as f64;
            let alpha = (1.1 * gain * (-3.5 * fraction * fraction).exp() / count as f64).min(0.24);
            let shift = self.advance - self.length * fraction;
            let [dx, dy] = self.direction.map(|d| (d * shift).round() as i32);
            (dx, dy, (alpha * self.opacity * 64.).round() as u32)
        })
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
        assert!(sample(&path[..1], 0., 8., 100).is_none());
        assert!(
            sample(&path[..2], 16., 8., 100)
                .unwrap()
                .samples()
                .all(|(x, _, _)| x < 0)
        );
        let reverse = sample(&path, 32., 8., 100).unwrap();
        assert_eq!(reverse.direction, [-1., 0.]);
        assert_eq!(reverse.advance, 0.);
        assert!(sample(&path, 48., 8., 100).is_none());
        assert!(sample(&path, 32., 8., 0).is_none());
    }

    #[test]
    fn gpui_sample_limits_and_falloff() {
        let path = [point(0., 0., 0.), point(0., 100., 16.)];
        let trail = sample(&path, 16., 0., 300).unwrap();
        assert_eq!(trail.length, 48.);
        let samples: Vec<_> = trail.samples().collect();
        assert_eq!(samples.len(), 12);
        assert_eq!(samples[0], (0, -44, 1));
        assert_eq!(samples[11], (0, -4, 15));
        assert!(samples.windows(2).all(|s| s[0].2 <= s[1].2));
    }

    #[test]
    fn follows_latest_turn_before_next_frame() {
        let path = [
            point(0., 0., 0.),
            point(10., 0., 2.),
            point(10., 2., 4.),
            point(10., 4., 6.),
        ];
        let trail = sample(&path, 7., 8., 50).unwrap();
        assert_eq!(trail.direction, [0., 1.]);
        assert_eq!(trail.advance, 9.);
        assert_eq!(sample(&path, 7., 0., 50).unwrap().advance, 0.);
        assert_eq!(sample(&path, 14., 8., 50).unwrap().advance, 0.);
    }
}
