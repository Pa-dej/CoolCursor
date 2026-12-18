//! A fast-moving tip stretches away from a slower tail. The midpoint
//! follows at a third rate so a direction change bends the stroke.
use super::{Frame, Point, Rect, Settings, Surface, over, trail_color};

#[derive(Default)]
pub(super) struct Kitty {
    active: Option<Stroke>,
}

struct Stroke {
    tail: Point,
    bend: Point,
    updated: f64,
    triggered: f64,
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
        // Use a fixed window, not distance per frame. A 240 Hz display
        // should trigger at the same mouse speed as a 60 Hz display.
        let cutoff = head.t - 16.;
        let old = points.partition_point(|p| p.t <= cutoff);
        points.drain(..old.saturating_sub(1));
        let origin = points[0];
        let threshold = s.kitty_threshold_px as f64;
        let decay = s.kitty_decay_ms as f64;
        // At the minimum 30 Hz a jump can wait up to 33.3 ms for a frame.
        if now - head.t <= 34. && origin.dist(head) >= threshold {
            self.active
                .get_or_insert(Stroke {
                    tail: origin,
                    bend: origin,
                    updated: now,
                    triggered: head.t,
                })
                .triggered = head.t;
        }
        let stroke = self.active.as_mut()?;
        let age = now - stroke.triggered;
        if age >= decay || s.intensity == 0. {
            self.active = None;
            return None;
        }
        let dt = (now - stroke.updated).max(0.);
        stroke.updated = now;
        stroke.tail = stroke.tail.lerp(head, 1. - (-4.6 * dt / decay).exp());
        stroke.bend = stroke.bend.lerp(head, 1. - (-11. * dt / decay).exp());
        let tail = stroke.tail;
        let bend = stroke.bend;
        let length = tail.dist(bend) + bend.dist(head);
        if length < 0.75 {
            self.active = None;
            return None;
        }
        let opacity = s.intensity * super::fade(age, decay) * (length / threshold).min(1.);
        if opacity < 1. / 128. {
            return None;
        }
        let radius = s.trail_width as f64;
        let pad = radius as i32 + 2;
        let mut bounds = Rect::default();
        for p in [tail, bend, head] {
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
        // Short segments keep work proportional to stroke length, even
        // for diagonal jumps. Use maximum coverage at joins to avoid bands.
        let steps = (length / 6.).ceil().clamp(2., 1024.) as usize;
        let mut a = tail;
        for i in 1..=steps {
            let u = i as f64 / steps as f64;
            let b = tail.lerp(bend, u).lerp(bend.lerp(head, u), u);
            let radius_at = |f: f64| 0.5 + (radius - 0.5) * f;
            let start = (i - 1) as f64 / steps as f64;
            out.stroke(a, b, radius_at(start), radius_at(u), |dst, t, edge| {
                let f = start + (u - start) * t;
                let weight = (64. * opacity * edge * (0.15 + 0.85 * f)).round() as u32;
                let mut pixel = 0;
                over(&mut pixel, color, weight);
                *dst = (*dst).max(pixel);
            });
            a = b;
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

    // Kitty never draws a copy of the sprite.
    fn sprite() -> Sprite {
        Sprite {
            w: 1,
            h: 1,
            hot_x: 0,
            hot_y: 0,
            pixels: vec![0],
        }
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
