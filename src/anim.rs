// Spring + easing helpers. Springs give the island its "liquid" resize; they settle and then cost nothing.
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
    pub target: f32,
    pub k: f32, // stiffness
    pub c: f32, // damping
}
impl Spring {
    pub fn new(x: f32) -> Spring {
        // slightly under-damped: a small, quick overshoot like the CSS cubic-bezier(.2,.9,.3,1.1) of the original
        Spring { x, v: 0.0, target: x, k: 340.0, c: 30.0 }
    }
    pub fn soft(x: f32) -> Spring {
        Spring { x, v: 0.0, target: x, k: 170.0, c: 26.0 }
    }
    pub fn set(&mut self, t: f32) {
        self.target = t;
    }
    pub fn snap(&mut self, t: f32) {
        self.target = t;
        self.x = t;
        self.v = 0.0;
    }
    pub fn step(&mut self, dt: f32) -> bool {
        if self.settled() {
            self.x = self.target;
            self.v = 0.0;
            return false;
        }
        // fixed sub-steps keep it stable at any frame rate
        let mut t = dt.min(0.05);
        while t > 0.0 {
            let h = t.min(1.0 / 240.0);
            let a = -self.k * (self.x - self.target) - self.c * self.v;
            self.v += a * h;
            self.x += self.v * h;
            t -= h;
        }
        true
    }
    pub fn settled(&self) -> bool {
        (self.x - self.target).abs() < 0.05 && self.v.abs() < 0.5
    }
}

pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}
pub fn secs(t0: Instant) -> f32 {
    t0.elapsed().as_secs_f32()
}
/// CSS `animation: x <period>s ease-in-out infinite alternate` sampled at time t (0..1..0)
pub fn alternate(t: f32, period: f32, delay: f32) -> f32 {
    let p = ((t - delay) / period).rem_euclid(2.0);
    let u = if p < 1.0 { p } else { 2.0 - p };
    ease_in_out(u)
}
