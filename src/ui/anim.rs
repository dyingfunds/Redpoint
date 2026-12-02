//! Every moving thing in the window. Each value glides toward its target and settles; the window only
//! draws again while something is still moving, so it costs nothing when still.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::time::Instant;

pub struct Anims {
    values: HashMap<u64, Value>,
    /// Seconds since the last frame, capped so a stall does not jump.
    dt: f32,
    last: Instant,
    frame: u32,
    busy: bool,
    /// Only live readings are counting, which can go at a calmer frame rate.
    ambient: bool,
    /// How long most moves take to get most of the way, in seconds. 0 turns animation off.
    pub tau: f32,
}

struct Value {
    now: f32,
    target: f32,
    seen: u32,
}

fn key(k: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    h.finish()
}

impl Anims {
    pub fn new(now: Instant) -> Anims {
        Anims { values: HashMap::new(), dt: 0.0, last: now, frame: 0, busy: false, ambient: false, tau: 0.07 }
    }

    /// Call once at the start of each frame.
    pub fn begin(&mut self, now: Instant) {
        self.dt = now.saturating_duration_since(self.last).as_secs_f32().min(0.05);
        self.last = now;
        self.frame = self.frame.wrapping_add(1);
        self.busy = false;
        self.ambient = false;
        // Forget what was not drawn for a while, so the map stays small.
        let frame = self.frame;
        if frame.is_multiple_of(120) {
            self.values.retain(|_, v| frame.wrapping_sub(v.seen) < 120);
        }
    }

    /// Something is still moving, so draw again soon.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Only readings are counting to new values.
    pub fn counting(&self) -> bool {
        self.ambient && !self.busy
    }

    /// Glides toward `target`, starting there the first time it is asked for.
    pub fn to(&mut self, k: impl Hash, target: f32) -> f32 {
        self.glide(key(k), target, target, 1.0)
    }

    /// The same, but starting from `start` the first time, so it moves in.
    pub fn from(&mut self, k: impl Hash, start: f32, target: f32) -> f32 {
        self.glide(key(k), start, target, 1.0)
    }

    /// The same at a different pace: 2.0 takes twice as long.
    pub fn slow(&mut self, k: impl Hash, target: f32, pace: f32) -> f32 {
        self.glide(key(k), target, target, pace)
    }

    /// For counting numbers and filling bars: stops as soon as the change is smaller than `close`, so a
    /// reading that wobbles by a few RPM does not keep the window drawing.
    pub fn count(&mut self, k: impl Hash, target: f32, pace: f32, close: f32) -> f32 {
        let k = key(k);
        if let Some(v) = self.values.get_mut(&k) {
            if (v.target - target).abs() < close && (v.now - v.target).abs() < close {
                v.seen = self.frame;
                return v.now;
            }
        }
        let busy = std::mem::replace(&mut self.busy, false);
        let now = self.glide(k, target, target, pace);
        let v = self.values.get_mut(&k).expect("glide inserts it");
        if (v.target - now).abs() < close * 0.5 {
            v.now = target;
        }
        self.ambient |= v.now != v.target;
        self.busy = busy;
        v.now
    }

    /// Starts from `start` and moves at its own pace.
    pub fn paced(&mut self, k: impl Hash, start: f32, target: f32, pace: f32) -> f32 {
        self.glide(key(k), start, target, pace)
    }

    /// Jumps to `value` and glides on from there toward whatever the next target is.
    pub fn set(&mut self, k: impl Hash, value: f32) {
        let v = self.values.entry(key(k)).or_insert(Value { now: value, target: value, seen: self.frame });
        v.now = value;
    }

    fn glide(&mut self, k: u64, start: f32, target: f32, pace: f32) -> f32 {
        let frame = self.frame;
        let v = self.values.entry(k).or_insert(Value { now: start, target, seen: frame });
        v.target = target;
        v.seen = frame;
        if self.tau <= 0.0 {
            v.now = target;
            return target;
        }
        let step = 1.0 - (-self.dt / (self.tau * pace)).exp();
        v.now += (target - v.now) * step;
        if (target - v.now).abs() <= 0.002 * target.abs().max(1.0) {
            v.now = target;
        } else {
            self.busy = true;
        }
        v.now
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn run(a: &mut Anims, start: Instant, frames: u32, f: impl Fn(&mut Anims) -> f32) -> Vec<f32> {
        (1..=frames)
            .map(|i| {
                a.begin(start + Duration::from_millis(16 * i as u64));
                f(a)
            })
            .collect()
    }

    #[test]
    fn glides_and_settles() {
        let t = Instant::now();
        let mut a = Anims::new(t);
        let seen = run(&mut a, t, 60, |a| a.from("x", 0.0, 100.0));
        assert!(seen[0] > 0.0 && seen[0] < 50.0, "moves a little at first: {}", seen[0]);
        assert!(seen.windows(2).all(|w| w[1] >= w[0]));
        assert_eq!(*seen.last().unwrap(), 100.0);
        assert!(!a.busy(), "settled values ask for no more frames");
    }

    #[test]
    fn small_wobbles_do_not_animate() {
        let t = Instant::now();
        let mut a = Anims::new(t);
        a.begin(t);
        assert_eq!(a.count("rpm", 3670.0, 4.0, 1.0), 3670.0);
        a.begin(t + Duration::from_millis(16));
        assert_eq!(a.count("rpm", 3670.6, 4.0, 1.0), 3670.0);
        assert!(!a.busy());
        let seen = run(&mut a, t + Duration::from_millis(16), 200, |a| a.count("rpm", 3000.0, 4.0, 1.0));
        assert!(seen[0] > 3000.0 && seen[0] < 3670.0);
        assert_eq!(*seen.last().unwrap(), 3000.0);
        assert!(!a.busy());
    }

    #[test]
    fn off_means_instant() {
        let t = Instant::now();
        let mut a = Anims::new(t);
        a.tau = 0.0;
        a.begin(t);
        assert_eq!(a.from("x", 0.0, 1.0), 1.0);
        assert!(!a.busy());
    }

    #[test]
    fn first_ask_starts_at_the_target() {
        let t = Instant::now();
        let mut a = Anims::new(t);
        a.begin(t);
        assert_eq!(a.to("y", 5.0), 5.0);
        assert!(!a.busy());
    }
}
