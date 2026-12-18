//! Fixed-time exposures stay at their original positions as they fade.
//! Motion changes the spacing, never the brightness of the whole screen.
use super::{Frame, Point, Rect, Settings, Surface, fade, over, trail_color};

struct Mark {
    from: Point,
    to: Point,
    radius: f64,
    alpha: f64,
}

#[derive(Default)]
pub(super) struct Strobe {
    marks: Vec<Mark>,
}

impl Strobe {
    pub(super) fn render<'a>(
        &mut self,
        points: &mut Vec<Point>,
        now: f64,
        s: &Settings,
        out: &'a mut Surface,
    ) -> Option<Frame<'a>> {
        let period = s.strobe_interval_ms as f64;
        let lifetime = period * 10.;
        let old = points.partition_point(|p| p.t <= now - lifetime);
        points.drain(..old.saturating_sub(1));
        self.marks.clear();
        let color = trail_color(&s.trail_color);
        let size = s.trail_width as f64;
        let mut bounds = Rect::default();
        // Phase is tied to the monotonic clock. A missed frame must not
        // slide the existing marks or leave a hole in the sequence.
        let mut segment = 1;
        let latest = (now / period).floor() as u64;
        for tick in latest.saturating_sub(9)..=latest {
            let time = tick as f64 * period;
            while segment < points.len() && points[segment].t < time {
                segment += 1;
            }
            if segment == points.len() {
                break;
            }
            let a = points[segment - 1];
            let b = points[segment];
            let dt = b.t - a.t;
            if time < a.t || dt <= 0. || dt > 34. {
                continue;
            }
            let p = a.lerp(b, (time - a.t) / dt);
            let gap = a.dist(b) * period / dt;
            if gap < 2. {
                continue;
            }
            let life = fade(now - time, lifetime);
            let accent = tick % 4 == 0;
            let radius =
                (size * if accent { 0.62 } else { 0.40 }).min(gap * 0.23) * (0.45 + 0.55 * life);
            let alpha = s.intensity * life * if accent { 1. } else { 0.78 };
            if radius < 0.45 || alpha < 1. / 128. {
                continue;
            }
            // Orient short dashes along the measured tangent. Leave a
            // visible gap even when the pointer slows to a crawl.
            let half = (gap * 0.14).min(size * 1.5);
            let dx = (b.x - a.x) * half / a.dist(b);
            let dy = (b.y - a.y) * half / a.dist(b);
            let from = Point {
                x: p.x - dx,
                y: p.y - dy,
                ..p
            };
            let to = Point {
                x: p.x + dx,
                y: p.y + dy,
                ..p
            };
            let pad = (half + radius * 1.8).ceil() as i32 + 2;
            bounds.include(
                p.x.floor() as i32 - pad,
                p.y.floor() as i32 - pad,
                (2 * pad + 1) as usize,
                (2 * pad + 1) as usize,
            );
            self.marks.push(Mark {
                from,
                to,
                radius,
                alpha,
            });
        }
        if self.marks.is_empty() {
            return None;
        }
        out.clear(bounds)?;
        for m in &self.marks {
            let halo = m.radius * 1.8;
            out.stroke(m.from, m.to, halo, halo, |dst, _, edge| {
                let mut pixel = 0;
                over(
                    &mut pixel,
                    color,
                    (64. * m.alpha * edge * 0.14).round() as u32,
                );
                *dst = (*dst).max(pixel);
            });
            out.stroke(m.from, m.to, m.radius, m.radius, |dst, t, edge| {
                let mut pixel = 0;
                over(
                    &mut pixel,
                    color,
                    (64. * m.alpha * edge * (0.6 + 0.4 * t)).round() as u32,
                );
                *dst = (*dst).max(pixel);
            });
        }
        Some(out.frame())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn positions(speed: f64, fps: f64) -> Vec<f64> {
        let s = Settings {
            strobe_interval_ms: 16,
            ..Settings::default()
        };
        let mut effect = Strobe::default();
        let mut out = Surface::default();
        let mut points = vec![];
        let mut next = 0.;
        for i in 0..=160 {
            let t = i as f64;
            points.push(Point {
                x: t * speed,
                y: -20.,
                t,
            });
            if t >= next || i == 160 {
                effect.render(&mut points, t, &s, &mut out);
                next += 1000. / fps;
            }
        }
        let positions = effect
            .marks
            .iter()
            .map(|m| (m.from.x + m.to.x) * 0.5)
            .collect();
        assert!(effect.render(&mut points, 330., &s, &mut out).is_none());
        positions
    }
    #[test]
    fn spacing_encodes_speed_independently_of_frame_rate() {
        let normal = positions(1., 60.);
        assert_eq!(normal.len(), 10);
        assert_eq!(normal, positions(1., 240.));
        assert_eq!(normal[9] - normal[8], 16.);
        let fast = positions(2., 144.);
        assert_eq!(fast[9] - fast[8], 32.);
    }
}
