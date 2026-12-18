//! GPUI motion_blur.rs velocity filter and Windows motion_sample falloff,
//! adapted to frame timestamps in milliseconds and cursor sprites.
#[derive(Default)]
pub(super) struct Motion {
    previous: Option<(i32, i32, f64)>,
    velocity: [f32; 2],
}

impl Motion {
    pub(super) fn sample(&mut self, x: i32, y: i32, now: f64, strength: i32) -> Option<Trail> {
        let strength = strength.clamp(0, 300) as f32 / 100.;
        if strength == 0. {
            *self = Self::default();
            return None;
        }
        let (px, py, time) = self.previous.replace((x, y, now))?;
        let dt = (((now - time) / 1000.) as f32).max(1. / 240.);
        let speed = [x - px, y - py].map(|d| (d as f32 / dt.min(1. / 30.)).clamp(-2100., 2100.));
        if speed[0] * self.velocity[0] + speed[1] * self.velocity[1] < 0. {
            self.velocity = [0.; 2];
        }
        let mix = 1. - (-55. * dt).exp();
        for (v, s) in self.velocity.iter_mut().zip(speed) {
            *v += (s - *v) * mix;
        }
        let magnitude = self.velocity[0].hypot(self.velocity[1]);
        let length = (magnitude * 0.016).min(16.) * strength;
        if length < 0.35 {
            self.velocity = [0.; 2];
            return None;
        }
        Some(Trail {
            offset: self.velocity.map(|v| -(v / magnitude) * length),
            length,
        })
    }
}

pub(super) struct Trail {
    offset: [f32; 2],
    length: f32,
}

impl Trail {
    pub(super) fn samples(self) -> impl Iterator<Item = (i32, i32, u32)> {
        let count = (self.length / 3.).ceil().clamp(3., 12.) as u32;
        let gain = (self.length / 16.).max(1.);
        (1..=count).rev().map(move |i| {
            let fraction = i as f32 / (count + 1) as f32;
            let alpha = (1.1 * gain * (-3.5 * fraction * fraction).exp() / count as f32).min(0.24);
            let [dx, dy] = self.offset.map(|d| (d * fraction).round() as i32);
            (dx, dy, (alpha * 64.).round() as u32)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reverses_and_stops() {
        let mut motion = Motion::default();
        assert!(motion.sample(0, 0, 0., 100).is_none());
        let trail = motion.sample(100, 0, 16., 100).unwrap();
        assert_eq!(trail.offset, [-16., 0.]);
        assert!(motion.sample(99, 0, 32., 100).unwrap().offset[0] > 0.);
        assert!(motion.sample(99, 0, 200., 100).is_none());
        assert!(motion.sample(100, 0, 220., 0).is_none());
        assert!(motion.sample(120, 0, 240., 100).is_none());
    }
    #[test]
    fn gpui_sample_limits_and_falloff() {
        let mut motion = Motion::default();
        motion.sample(0, 0, 0., 300);
        let trail = motion.sample(0, 100, 16., 300).unwrap();
        assert_eq!(trail.offset, [0., -48.]);
        let samples: Vec<_> = trail.samples().collect();
        assert_eq!(samples.len(), 12);
        assert_eq!(samples[0], (0, -44, 1));
        assert_eq!(samples[11], (0, -4, 15));
        assert!(samples.windows(2).all(|s| s[0].2 <= s[1].2));
    }
}
