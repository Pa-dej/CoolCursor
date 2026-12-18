//! The tail follows the sampled path. Decay acts on distance along the
//! path, so a long decay cannot pull a circular gesture toward its centre.
use super::{Frame, Point, Rect, Settings, Surface, over, trail_color};

#[derive(Default)]
pub(super) struct Kitty {
    active: Option<Stroke>,
    path: Vec<Point>,
}

struct Stroke {
    remaining: f64,
    updated: f64,
    triggered: f64,
    last_report: f64,
}

impl Kitty {
    pub(super) fn render<'a>(
        &mut self,
        points: &mut Vec<Point>,
        now: f64,
        s: &Settings,
        out: &'a mut Surface,
    ) -> Option<Frame<'a>> {
        let head = *points.last()?;
        let start = points
            .partition_point(|p| p.t <= head.t - 16.)
            .saturating_sub(1);
        let threshold = s.kitty_threshold_px as f64;
        let decay = s.kitty_decay_ms as f64;
        let fast = now - head.t <= 34. && points[start].dist(head) >= threshold;
        if self.active.is_none() {
            points.drain(..start);
            if !fast {
                return None;
            }
            self.active = Some(Stroke {
                remaining: 0.,
                updated: now,
                triggered: head.t,
                last_report: points[0].t,
            });
        }
        let stroke = self.active.as_mut()?;
        if fast {
            stroke.triggered = head.t;
        }
        let age = now - stroke.triggered;
        if age >= decay || s.intensity == 0. {
            self.active = None;
            return None;
        }
        let dt = (now - stroke.updated).max(0.);
        stroke.updated = now;
        let old = points.partition_point(|p| p.t <= stroke.last_report);
        let moved: f64 = points[old.saturating_sub(1)..]
            .windows(2)
            .map(|w| w[0].dist(w[1]))
            .sum();
        stroke.last_report = head.t;
        stroke.remaining = stroke.remaining * (-4.6 * dt / decay).exp() + moved;
        let length = stroke.remaining;
        if length < 0.75 {
            self.active = None;
            return None;
        }
        let opacity = s.intensity * super::fade(age, decay) * (length / threshold).min(1.);
        if opacity < 1. / 128. {
            return None;
        }
        // Walk back from the tip and cut only the final segment. Keep the
        // threshold window even when the animated part has become shorter.
        let radius = s.trail_width as f64;
        let pad = radius as i32 + 2;
        let mut bounds = Rect::default();
        let mut distance = 0.;
        let mut keep = 0;
        self.path.clear();
        self.path.push(Point { t: 1., ..head });
        for i in (0..points.len() - 1).rev() {
            let (a, b) = (points[i + 1], points[i]);
            let len = a.dist(b);
            let step = (length - distance).min(len);
            distance += step;
            let p = a.lerp(b, step / len);
            self.path.push(Point {
                t: 1. - distance / length,
                ..p
            });
            if distance >= length {
                keep = i;
                break;
            }
        }
        points.drain(..keep.min(start));
        for p in &self.path {
            let size = (2 * pad + 1) as usize;
            bounds.include(
                p.x.floor() as i32 - pad,
                p.y.floor() as i32 - pad,
                size,
                size,
            );
        }
        out.clear(bounds)?;
        let color = trail_color(&s.trail_color);
        let radius_at = |f: f64| 0.5 + (radius - 0.5) * f;
        for pair in self.path.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            // Bound rasterization work for large diagonal jumps.
            let steps = (a.dist(b) / 8.).ceil().clamp(1., 1024.) as usize;
            let mut from = a;
            for i in 1..=steps {
                let to = a.lerp(b, i as f64 / steps as f64);
                out.stroke(
                    from,
                    to,
                    radius_at(from.t),
                    radius_at(to.t),
                    |dst, t, edge| {
                        let f = from.t + (to.t - from.t) * t;
                        let mut pixel = 0;
                        over(
                            &mut pixel,
                            color,
                            (64. * opacity * edge * (0.15 + 0.85 * f)).round() as u32,
                        );
                        *dst = (*dst).max(pixel);
                    },
                );
                from = to;
            }
        }
        Some(out.frame())
    }
}

#[cfg(test)]
mod tests {
    use crate::{
        platform::Sprite,
        renderer::Renderer,
        settings::{Mode, Settings},
    };
    fn settings() -> Settings {
        Settings {
            mode: Mode::Kitty,
            ..Settings::default()
        }
    }

    fn sprite() -> Sprite {
        Sprite::from_pixels(1, 1, 0, 0, vec![0xffffffff]).unwrap()
    }

    #[test]
    fn small_moves_do_not_accumulate() {
        let mut r = Renderer::default();
        for i in 0..200 {
            r.sample(i, 0, i as f64 * 4.);
            assert!(
                r.render(i as f64 * 4., 4., &settings(), &sprite())
                    .is_none()
            );
        }
    }

    #[test]
    fn jump_stretches_then_contracts_at_both_refresh_rates() {
        for hz in [60., 240.] {
            let mut r = Renderer::default();
            let dt = 1000. / hz;
            let sp = sprite();
            r.sample(-200, 4, 0.);
            assert!(r.render(0., dt, &settings(), &sp).is_none());
            r.sample(-50, 4, 1000.);
            let f = r.render(1000., dt, &settings(), &sp).unwrap();
            assert!(f.x <= -200 && f.w >= 150);
            let row = &f.pixels[(4 - f.y) as usize * f.w..];
            assert!(row[(-180 - f.x) as usize] >> 24 < row[(-55 - f.x) as usize] >> 24);
            let width = f.w;
            for i in 1..=(hz as usize / 20) {
                let f = r
                    .render(1000. + i as f64 * dt, dt, &settings(), &sp)
                    .unwrap();
                assert!(f.w < width);
            }
            assert!(r.render(1180., dt, &settings(), &sp).is_none());
        }
    }

    #[test]
    fn arc_stays_on_the_sampled_circle() {
        for hz in [60., 144., 240.] {
            let mut effect = super::Kitty::default();
            let mut out = super::Surface::default();
            let mut points = Vec::new();
            let s = Settings {
                kitty_decay_ms: 400,
                ..settings()
            };
            let mut next = 0.;
            for i in 0..=600 {
                let t = i as f64;
                let angle = t * 0.015;
                points.push(super::Point {
                    x: 160. * angle.cos(),
                    y: 160. * angle.sin(),
                    t,
                });
                if t >= next {
                    effect.render(&mut points, t, &s, &mut out);
                    next += 1000. / hz;
                }
            }
            assert!(effect.path.len() > 50);
            for p in &effect.path {
                assert!((p.x.hypot(p.y) - 160.).abs() < 0.01);
            }
        }
    }
    #[test]
    fn vertical_turn_follows_new_tip() {
        let mut r = Renderer::default();
        let sp = sprite();
        r.sample(0, 0, 0.);
        r.sample(80, 0, 8.);
        r.render(8., 8., &settings(), &sp).unwrap();
        r.sample(80, -90, 16.);
        let f = r.render(16., 8., &settings(), &sp).unwrap();
        assert!(f.pixels[(-90 - f.y) as usize * f.w + (80 - f.x) as usize] != 0);
    }
}
