use crate::platform::Sprite;
use crate::settings::{Mode, Settings};

pub struct Frame<'a> {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub pixels: &'a [u32],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Point {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) t: f64,
}

impl Point {
    fn dist(self, other: Self) -> f64 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
    fn lerp(self, b: Self, u: f64) -> Self {
        Self {
            x: self.x + (b.x - self.x) * u,
            y: self.y + (b.y - self.y) * u,
            t: self.t + (b.t - self.t) * u,
        }
    }
}

fn predict(points: &[Point], now: f64, lead: f64) -> Option<Point> {
    let &last = points.last()?;
    let age = now - last.t;
    if lead <= 0. || age >= 30. {
        return None;
    }
    let recent = &points[points.partition_point(|p| last.t - p.t >= 20.)..];
    if recent.len() < 3 {
        return None;
    }
    let start = recent[0];
    let mid = recent[(recent.len() - 1) / 2];
    let dt = last.t - start.t;
    if dt <= 0.2 {
        return None;
    }
    let speed = start.dist(last) / dt;
    if speed <= 0.05 {
        return None;
    }
    let (mut vx, mut vy) = ((last.x - start.x) / dt, (last.y - start.y) / dt);
    let (ax, ay, bx, by) = (
        mid.x - start.x,
        mid.y - start.y,
        last.x - mid.x,
        last.y - mid.y,
    );
    let omega = if ax * ax + ay * ay > 1. && bx * bx + by * by > 1. && dt > 0.4 {
        ((ax * by - ay * bx).atan2(ax * bx + ay * by) / (dt * 0.5)).clamp(-0.05, 0.05)
    } else {
        0.
    };
    let horizon = ((age + lead) * (1. - age / 30.)).min(250. / speed);
    let h = horizon / 6.;
    let (sin, cos) = (omega * h).sin_cos();
    let mut head = last;
    for _ in 0..6 {
        head.x += vx * h;
        head.y += vy * h;
        (vx, vy) = (vx * cos - vy * sin, vx * sin + vy * cos);
    }
    head.t += horizon;
    Some(head)
}

// Centripetal Catmull-Rom. Reflect the endpoints when a neighbour is missing.
fn curve(path: &mut Vec<Point>, points: &[Point], i: usize, smooth: bool) {
    let (a, b) = (points[i], points[i + 1]);
    let length = a.dist(b);
    if !smooth || length <= 2. {
        path.push(a);
        return;
    }
    let prev = if i > 0 { points[i - 1] } else { a.lerp(b, -1.) };
    let next = points.get(i + 2).copied().unwrap_or_else(|| b.lerp(a, -1.));
    let t1 = prev.dist(a).sqrt().max(1e-3);
    let t2 = t1 + length.sqrt();
    let t3 = t2 + b.dist(next).sqrt().max(1e-3);
    let count = (length / 2.).ceil().min(96.) as usize;
    for k in 0..count {
        let u = k as f64 / count as f64;
        let t = t1 + (t2 - t1) * u;
        let interp = |p: Point, q: Point, l: f64, r: f64| {
            let v = (r - t) / (r - l);
            let w = (t - l) / (r - l);
            Point {
                x: v * p.x + w * q.x,
                y: v * p.y + w * q.y,
                t: a.t + (b.t - a.t) * u,
            }
        };
        let x = interp(prev, a, 0., t1);
        let y = interp(a, b, t1, t2);
        let z = interp(b, next, t2, t3);
        path.push(interp(interp(x, y, 0., t2), interp(y, z, t1, t3), t1, t2));
    }
}

fn walk(path: &[Point], mut carry: f64, spacing: f64, out: &mut Vec<Point>) -> f64 {
    for seg in path.windows(2) {
        let len = seg[0].dist(seg[1]);
        if len < 1e-6 {
            continue;
        }
        while carry <= len {
            let mut p = seg[0].lerp(seg[1], carry / len);
            p.x = p.x.round_ties_even();
            p.y = p.y.round_ties_even();
            out.push(p);
            carry += spacing;
        }
        carry -= len;
    }
    carry
}

#[derive(Clone, Copy, Default)]
struct Rect {
    x: i32,
    y: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    fn w(self) -> usize {
        (self.right - self.x) as usize
    }
    fn h(self) -> usize {
        (self.bottom - self.y) as usize
    }
    fn include(&mut self, x: i32, y: i32, w: usize, h: usize) {
        let right = x + w as i32;
        let bottom = y + h as i32;
        if self.x == self.right {
            *self = Self {
                x,
                y,
                right,
                bottom,
            };
            return;
        }
        self.x = self.x.min(x);
        self.y = self.y.min(y);
        self.right = self.right.max(right);
        self.bottom = self.bottom.max(bottom);
    }
    fn offset(self, x: i32, y: i32) -> usize {
        (y - self.y) as usize * self.w() + (x - self.x) as usize
    }
}

#[derive(Default)]
struct Surface {
    bounds: Rect,
    pixels: Vec<u32>,
}

// Porter-Duff source over. Both arguments use premultiplied channels.
fn over(dst: &mut u32, src: u32, weight: u32) {
    if src == 0 || weight == 0 {
        return;
    }
    let inv = 255 - ((src >> 24) * weight + 32) / 64;
    let mut result = [0; 4];
    for ((out, s), d) in result
        .iter_mut()
        .zip(src.to_le_bytes())
        .zip(dst.to_le_bytes())
    {
        *out = (((s as u32 * weight + 32) / 64) + ((d as u32 * inv + 127) / 255)).min(255) as u8;
    }
    *dst = u32::from_le_bytes(result);
}

impl Surface {
    fn clear(&mut self, b: Rect) -> Option<()> {
        let count = b.w().checked_mul(b.h())?;
        if count > 64 * 1024 * 1024 {
            return None;
        }
        self.bounds = b;
        self.pixels.clear();
        self.pixels.try_reserve(count).ok()?;
        self.pixels.resize(count, 0);
        Some(())
    }
    fn stamp(&mut self, sp: &Sprite, p: Point, weight: u32) {
        if weight == 0 {
            return;
        }
        let start = self
            .bounds
            .offset(p.x as i32 - sp.hot_x, p.y as i32 - sp.hot_y);
        let stride = self.bounds.w();
        for (src, dst) in sp
            .pixels
            .chunks_exact(sp.w)
            .zip(self.pixels[start..].chunks_mut(stride))
        {
            for (&s, d) in src.iter().zip(dst) {
                over(d, s, weight)
            }
        }
    }

    fn decay(&mut self, factor: f64) -> Rect {
        let b = self.bounds;
        let mut dirty = Rect::default();
        if self.pixels.is_empty() {
            return dirty;
        }
        let lut: [u8; 256] = std::array::from_fn(|i| (i as f64 * factor) as u8);
        for (y, row) in self.pixels.chunks_mut(b.w()).enumerate() {
            let mut left = row.len();
            let mut right = 0;
            for (x, p) in row.iter_mut().enumerate() {
                if *p == 0 {
                    continue;
                }
                if lut[(*p >> 24) as usize] < 2 {
                    *p = 0;
                    continue;
                }
                *p = u32::from_le_bytes(p.to_le_bytes().map(|c| lut[c as usize]));
                left = left.min(x);
                right = x + 1;
            }
            if right > left {
                dirty.include(b.x + left as i32, b.y + y as i32, right - left, 1)
            }
        }
        dirty
    }
    fn copy(&mut self, src: &Self, area: Rect) {
        for y in area.y..area.bottom {
            let i = src.bounds.offset(area.x, y);
            let j = self.bounds.offset(area.x, y);
            self.pixels[j..j + area.w()].copy_from_slice(&src.pixels[i..i + area.w()]);
        }
    }

    fn frame(&self) -> Frame<'_> {
        let b = self.bounds;
        Frame {
            x: b.x,
            y: b.y,
            w: b.w(),
            h: b.h(),
            pixels: &self.pixels,
        }
    }
}

fn fade(age: f64, duration: f64) -> f64 {
    let f = (1. - age / duration).clamp(0., 1.);
    f * f * (3. - 2. * f)
}

fn trail_color(text: &str) -> u32 {
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() == 6
        && let Ok(rgb) = u32::from_str_radix(hex, 16)
    {
        return 0xff000000 | rgb;
    }
    0xffffffff
}

impl Surface {
    // Distance to a segment with round caps, with a one-pixel coverage ramp.
    fn line(&mut self, a: Point, b: Point, r: f64, color: u32, opacity: f64) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let denom = (dx * dx + dy * dy).max(1e-12);
        for y in (a.y.min(b.y) - r).floor() as i32..(a.y.max(b.y) + r).ceil() as i32 {
            for x in (a.x.min(b.x) - r).floor() as i32..(a.x.max(b.x) + r).ceil() as i32 {
                let px = x as f64 + 0.5 - a.x;
                let py = y as f64 + 0.5 - a.y;
                let t = ((px * dx + py * dy) / denom).clamp(0., 1.);
                let (u, v) = (px - t * dx, py - t * dy);
                let coverage = (r + 0.5 - (u * u + v * v).sqrt()).clamp(0., 1.);
                if coverage > 0. {
                    let idx = self.bounds.offset(x, y);
                    over(
                        &mut self.pixels[idx],
                        color,
                        (64. * coverage * opacity).round() as u32,
                    );
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Renderer {
    software_active: bool,
    light: Vec<[u32; 4]>,
    points: Vec<Point>,
    path: Vec<Point>,
    ghosts: Vec<Point>,
    stamped: usize,
    carry: f64,
    accum: Surface,
    output: Surface,
}

impl Renderer {
    pub fn sample(&mut self, x: i32, y: i32, now: f64) {
        let (x, y) = (x as f64, y as f64);
        if self.points.last().is_some_and(|p| p.x == x && p.y == y) {
            return;
        }
        self.points.push(Point { x, y, t: now });
        if self.points.len() > 3000 {
            self.discard(1)
        }
    }

    fn discard(&mut self, count: usize) {
        self.points.drain(..count);
        self.stamped = self.stamped.saturating_sub(count);
    }

    // Integrate the premultiplied cursor over this frame's path. Normalizing
    // the exposure keeps overlapping samples from becoming opaque duplicates.
    fn software(&mut self, now: f64, blur: i32, sp: &Sprite) -> Option<Frame<'_>> {
        let last = *self.points.last()?;
        // An empty frame at 240 Hz is only 4 ms. Keep the software pointer
        // through gaps between reports, but stop blurring on the first gap.
        if now - last.t >= 100. {
            self.software_active = false;
            self.points.clear();
            self.points.push(last);
            return None;
        }
        if self.points.len() < 2 || now - last.t >= 16. {
            self.points.clear();
            self.points.push(last);
            if !self.software_active {
                return None;
            }
            let mut bounds = Rect::default();
            bounds.include(
                last.x as i32 - sp.hot_x,
                last.y as i32 - sp.hot_y,
                sp.w,
                sp.h,
            );
            self.output.bounds = bounds;
            self.output.pixels.clone_from(&sp.pixels);
            return Some(self.output.frame());
        }
        self.software_active = true;
        self.ghosts.clear();
        self.ghosts.push(last);
        let mut carry = 1.;
        for pair in self.points.windows(2).rev() {
            let (a, b) = (pair[1], pair[0]);
            let len = a.dist(b);
            // Skip pointer warps rather than smearing across the desktop.
            if len > 256. {
                break;
            }
            while carry <= len && self.ghosts.len() < 97 {
                let mut p = a.lerp(b, carry / len);
                p.x = p.x.round_ties_even();
                p.y = p.y.round_ties_even();
                self.ghosts.push(p);
                carry += 1.;
            }
            if self.ghosts.len() >= 97 {
                break;
            }
            carry -= len;
        }
        self.points.clear();
        self.points.push(last);
        let n = self.ghosts.len() - 1;
        let mut bounds = Rect::default();
        let exposure = blur as f64 / 100.;
        let count = (n as f64 * exposure).ceil() as usize;
        self.ghosts.truncate(count + 1);
        for p in &self.ghosts {
            bounds.include(p.x as i32 - sp.hot_x, p.y as i32 - sp.hot_y, sp.w, sp.h);
        }
        self.output.clear(bounds)?;
        let pixels = &mut self.output.pixels;
        self.light.clear();
        self.light.try_reserve(pixels.len()).ok()?;
        self.light.resize(pixels.len(), [0u32; 4]);
        // Keep a visible tip even during fast flicks. Tiny movements stay crisp.
        let spread = 0.8 * exposure * (n as f64 / 12.).min(1.);
        let mut total = 0;
        for (i, p) in self.ghosts.iter().enumerate() {
            let weight = if i == 0 {
                1. - spread
            } else {
                spread * 2. * (count + 1 - i) as f64 / (count * (count + 1)) as f64
            };
            let weight = (weight * 65536.).round() as u32;
            total += weight;
            let start = bounds.offset(p.x as i32 - sp.hot_x, p.y as i32 - sp.hot_y);
            for (src, dst) in sp
                .pixels
                .chunks_exact(sp.w)
                .zip(self.light[start..].chunks_mut(bounds.w()))
            {
                for (&color, out) in src.iter().zip(dst) {
                    if color == 0 {
                        continue;
                    }
                    for (bucket, channel) in out.iter_mut().zip(color.to_le_bytes()) {
                        *bucket += channel as u32 * weight;
                    }
                }
            }
        }
        for (p, channels) in pixels.iter_mut().zip(&self.light) {
            *p = u32::from_le_bytes(channels.map(|v| ((v + total / 2) / total) as u8));
        }
        Some(self.output.frame())
    }

    pub fn render(
        &mut self,
        now: f64,
        frame_ms: f64,
        s: &Settings,
        sp: &Sprite,
    ) -> Option<Frame<'_>> {
        let last = *self.points.last()?;
        let lead = if s.latency_compensation_ms < 0. {
            frame_ms
        } else {
            s.latency_compensation_ms
        };
        if s.mode == Mode::Software {
            return self.software(now, s.software_blur, sp);
        }
        if s.mode == Mode::Monkey {
            let old = self.points.partition_point(|p| last.t - p.t > 32.);
            self.discard(old);
            let trail = crate::monkey::sample(&self.points, now, s.monkey_strength)?;
            let [dx, dy] = trail.extent();
            if dx == 0 && dy == 0 {
                return None;
            }
            let x = last.x as i32 - sp.hot_x;
            let y = last.y as i32 - sp.hot_y;
            let mut bounds = Rect::default();
            bounds.include(x, y, sp.w, sp.h);
            bounds.include(x + dx, y + dy, sp.w, sp.h);
            self.output.clear(bounds)?;
            trail.paint(sp, &mut self.output.pixels);
            return self
                .output
                .pixels
                .iter()
                .any(|p| *p != 0)
                .then(|| self.output.frame());
        }
        let duration = s.duration_ms as f64;
        let old = self.points[..self.points.len() - 1].partition_point(|p| p.t < now - duration);
        if old > 1 {
            self.discard(old - 1)
        }
        if self.points.len() < 2 || (s.mode != Mode::Phosphor && now - last.t >= duration) {
            return None;
        }
        let head = predict(&self.points, now, lead);
        let spacing = s.spacing_px as f64;
        self.path.clear();
        self.ghosts.clear();

        let mut persistent = 0;
        let mut dirty = Rect::default();
        if s.mode == Mode::Phosphor {
            // Wait for a real neighbour before committing the newest spline segment.
            let n = self.points.len();
            let end = if now - last.t > 20. { n - 1 } else { n - 2 };
            for i in self.stamped..end {
                self.path.clear();
                curve(&mut self.path, &self.points, i, s.smoothing);
                self.path.push(self.points[i + 1]);
                self.carry = walk(&self.path, self.carry, spacing, &mut self.ghosts);
            }
            self.stamped = self.stamped.max(end);
            persistent = self.ghosts.len();
            dirty = self.accum.decay(0.04_f64.powf(frame_ms / duration));
        } else {
            self.stamped = 0;
            self.carry = 0.;
            self.accum = Surface::default();
        }

        self.path.clear();
        let predicted = head.filter(|p| {
            s.mode == Mode::Phosphor || (last.x - p.x).abs() >= 0.5 || (last.y - p.y).abs() >= 0.5
        });
        if let Some(p) = predicted {
            self.points.push(p)
        }
        let n = self.points.len();
        for i in self.stamped..n - 1 {
            curve(
                &mut self.path,
                &self.points,
                i,
                s.smoothing && (s.mode == Mode::Phosphor || n >= 3),
            );
        }
        self.path.push(self.points[n - 1]);
        if predicted.is_some() {
            self.points.pop();
        }

        match s.mode {
            Mode::Trail => return self.trail(now, s),
            Mode::MotionBlur => {
                self.path.reverse();
                let length: f64 = self.path.windows(2).map(|w| w[0].dist(w[1])).sum();
                let step = spacing.max(length / 600.);
                walk(&self.path, step, step, &mut self.ghosts);
                self.ghosts.retain(|p| p.t >= now - duration);
            }
            Mode::Monkey | Mode::Software => return None,
            Mode::Phosphor => {
                // The preview uses a copy of the spacing phase.
                walk(&self.path, self.carry, spacing, &mut self.ghosts);
            }
        }
        let mut bounds = dirty;
        for p in &self.ghosts {
            bounds.include(p.x as i32 - sp.hot_x, p.y as i32 - sp.hot_y, sp.w, sp.h);
        }
        if bounds.w() == 0 || bounds.h() == 0 {
            self.accum = Surface::default();
            return None;
        }
        bounds.x -= 1;
        bounds.y -= 1;
        bounds.right += 1;
        bounds.bottom += 1;
        self.output.clear(bounds)?;
        self.output.copy(&self.accum, dirty);
        let power = (spacing / sp.w.max(8) as f64).clamp(0.02, 1.);
        let full = 1. - (1. - s.intensity).powf(power);
        let level = |p: Point| {
            let age = (now - p.t).max(0.);
            let a = if s.mode == Mode::Phosphor {
                full * 0.04_f64.powf(age / duration)
            } else {
                1. - (1. - s.intensity * fade(age, duration)).powf(power)
            };
            (64. * a).round_ties_even() as u32
        };
        for &p in &self.ghosts[..persistent] {
            self.output.stamp(sp, p, level(p));
        }
        if s.mode == Mode::Phosphor {
            // Keep the accumulated image separate from the predicted head.
            std::mem::swap(&mut self.output, &mut self.accum);
            if persistent == self.ghosts.len() {
                return Some(self.accum.frame());
            }
            self.output.bounds = bounds;
            self.output.pixels.clone_from(&self.accum.pixels);
        }
        for &p in &self.ghosts[persistent..] {
            self.output.stamp(sp, p, level(p));
        }
        Some(self.output.frame())
    }

    fn trail(&mut self, now: f64, s: &Settings) -> Option<Frame<'_>> {
        let mut bounds = Rect::default();
        let pad = s.trail_width / 2 + 2;
        for p in &self.path {
            let size = (2 * pad + 1) as usize;
            bounds.include(
                p.x.floor() as i32 - pad,
                p.y.floor() as i32 - pad,
                size,
                size,
            );
        }
        self.output.clear(bounds)?;
        let color = trail_color(&s.trail_color);
        for seg in self.path.windows(2) {
            let f = fade(now - seg[1].t, s.duration_ms as f64);
            if f > 0. {
                self.output.line(
                    seg[0],
                    seg[1],
                    (s.trail_width as f64 * f).max(1.) * 0.5,
                    color,
                    s.intensity * f,
                );
            }
        }
        Some(self.output.frame())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sprite() -> Sprite {
        Sprite {
            w: 1,
            h: 1,
            hot_x: 0,
            hot_y: 0,
            pixels: vec![0xffffffff],
        }
    }

    #[test]
    fn prediction_expires_and_limits_head_distance() {
        let mut r = Renderer::default();
        for i in 0..3 {
            r.sample(i * 100, 0, i as f64)
        }
        assert_eq!(predict(&r.points, 2., 10.).unwrap().x.round(), 450.);
        assert!(predict(&r.points, 32., 10.).is_none());
        assert!(predict(&r.points, 2., 0.).is_none());
    }

    #[test]
    fn crossing_a_corner_keeps_spacing() {
        let mut r = Renderer::default();
        r.sample(0, 0, 0.);
        r.sample(3, 0, 3.);
        r.sample(3, 4, 7.);
        let mut out = vec![];
        let carry = walk(&r.points[..2], 0., 2., &mut out);
        walk(&r.points[1..], carry, 2., &mut out);
        assert_eq!(
            out.iter().map(|p| p.t).collect::<Vec<_>>(),
            [0., 2., 4., 6.]
        );
    }

    #[test]
    fn draw_on_left_monitor_in_each_mode() {
        for mode in [Mode::Phosphor, Mode::MotionBlur, Mode::Trail] {
            let mut r = Renderer::default();
            let s = Settings {
                mode,
                ..Settings::default()
            };
            r.sample(-50, 0, 0.);
            r.sample(-30, 4, 5.);
            r.sample(-25, 3, 9.);
            let frame = r.render(10., 8., &s, &sprite()).unwrap();
            assert!(frame.x < 0);
            assert_eq!(frame.w * frame.h, frame.pixels.len());
            assert!(frame.pixels.iter().any(|&p| p > 0));
            if mode != Mode::Phosphor {
                assert!(r.render(1000., 8., &s, &sprite()).is_none());
            }
        }
    }

    #[test]
    fn monkey_draws_behind_current_cursor_then_disappears() {
        let mut r = Renderer::default();
        let s = Settings {
            mode: Mode::Monkey,
            ..Settings::default()
        };
        r.sample(-200, 12, 0.);
        assert!(r.render(0., 16., &s, &sprite()).is_none());
        r.sample(-100, 12, 16.);
        let frame = r.render(16., 16., &s, &sprite()).unwrap();
        assert_eq!(frame.x, -108);
        assert_eq!(frame.y, 12);
        assert!(frame.pixels.iter().any(|&p| p != 0));
        assert!(r.render(200., 16., &s, &sprite()).is_none());
    }
    #[test]
    fn monkey_uses_reports_between_frames() {
        let mut r = Renderer::default();
        let mut s = Settings {
            mode: Mode::Monkey,
            ..Settings::default()
        };
        r.sample(0, 0, 0.);
        r.sample(2, 0, 2.);
        r.sample(4, 0, 4.);
        let f = r.render(4., 8., &s, &sprite()).unwrap();
        assert_eq!(f.x, -4);
        assert_eq!(f.x + f.w as i32 - 1, 4);
        assert_eq!(f.pixels.last(), Some(&0));
        s.latency_compensation_ms = 0.;
        let f = r.render(4., 8., &s, &sprite()).unwrap();
        assert_eq!(f.x, -4);
        assert!(r.render(20., 8., &s, &sprite()).is_none());
    }
    #[test]
    fn software_exposure_is_normalized_and_returns_to_hardware_at_rest() {
        let mut r = Renderer::default();
        let s = Settings {
            mode: Mode::Software,
            software_blur: 100,
            ..Settings::default()
        };
        r.sample(-20, 4, 0.);
        assert!(r.render(0., 8., &s, &sprite()).is_none());
        r.sample(0, 4, 8.);
        let f = r.render(8., 8., &s, &sprite()).unwrap();
        assert_eq!((f.x, f.w), (-20, 21));
        let alpha: u32 = f.pixels.iter().map(|p| p >> 24).sum();
        assert!((251..=259).contains(&alpha));
        assert!(f.pixels.iter().all(|&p| p != 0 && p < 0xffffffff));
        for t in [12., 16., 24., 56., 104.] {
            let sp = sprite();
            let f = r.render(t, 1000. / 240., &s, &sp).unwrap();
            assert_eq!((f.x, f.y), (0, 4));
            assert_eq!(f.pixels, sp.pixels);
        }
        assert!(r.render(108., 8., &s, &sprite()).is_none());
        r.sample(1, 4, 112.);
        assert!(r.render(112., 8., &s, &sprite()).is_some());
    }

    #[test]
    fn software_preserves_hotspot_and_alpha_at_zero_blur() {
        let mut r = Renderer::default();
        let s = Settings {
            mode: Mode::Software,
            software_blur: 0,
            ..Settings::default()
        };
        let sp = Sprite {
            w: 2,
            h: 1,
            hot_x: 1,
            hot_y: 0,
            pixels: vec![0, 0x80402010],
        };
        r.sample(0, 0, 0.);
        r.sample(30, -10, 5.);
        let f = r.render(5., 8., &s, &sp).unwrap();
        assert_eq!((f.x, f.y), (29, -10));
        assert_eq!(f.pixels, sp.pixels);
    }
    #[test]
    fn preview_is_temporary_and_accumulation_fades() {
        let mut r = Renderer::default();
        let s = Settings {
            mode: Mode::Phosphor,
            ..Settings::default()
        };
        r.sample(0, 0, 0.);
        r.sample(10, 0, 1.);
        r.render(2., 10., &s, &sprite()).unwrap();
        assert!(r.accum.pixels.iter().all(|&p| p == 0));
        r.render(24., 10., &s, &sprite()).unwrap();
        assert!(r.accum.pixels.iter().any(|&p| p != 0));
        assert!(r.render(3024., 3000., &s, &sprite()).is_none());
    }
}
