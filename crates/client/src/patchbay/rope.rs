//! The cable: a chain of points of a fixed length that falls, swings and lies on the floor. The resting loop and the
//! swing after a move both come out of these few lines. Everything is in braille dots.

pub(super) type Spot = (f32, f32);

/// Steps a second; the drawing asks for as many as time went by.
pub(super) const RATE: f32 = 30.0;
/// What each step adds to the fall.
const GRAVITY: f32 = 0.22;
/// Times a step pulls the links back to their length (more: a stiffer cable).
const PULLS: usize = 40;
/// A step that moves no point further than this is rest.
const REST: f32 = 0.02;
/// The longest it swings before it is held still.
const TIRED: u32 = 6 * RATE as u32;

/// What the cable hangs from and lies on.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) struct Hang {
    /// where it leaves the song's jack, downwards
    pub from: Spot,
    /// the plug's place, or None while it hangs loose
    pub to: Option<Spot>,
    pub length: f32,
    /// the row of dots it can't fall under
    pub floor: f32,
}

impl Hang {
    /// `at`, or as far towards it as the cable goes.
    pub fn reach(&self, at: Spot) -> Spot {
        let d = (at.0 - self.from.0, at.1 - self.from.1);
        let most = self.length * 0.97 / d.0.hypot(d.1).max(1.0);
        if most >= 1.0 { at } else { (self.from.0 + d.0 * most, self.from.1 + d.1 * most) }
    }
}

#[derive(Default)]
pub(super) struct Rope {
    points: Vec<Spot>,
    before: Vec<Spot>,
    hung: Hang,
    /// steps since it was last moved; None: at rest
    awake: Option<u32>,
}

impl Rope {
    /// A cable of `n` points, hanging still.
    pub fn settle(&mut self, n: usize, hang: Hang) {
        let to = hang.to.unwrap_or((hang.from.0 + hang.length * 0.5, hang.floor));
        let along = |a: f32, b: f32, t: f32| a + (b - a) * t;
        self.points.clear();
        self.points.extend((0..n).map(|i| i as f32 / (n - 1) as f32).map(|t| (along(hang.from.0, to.0, t), along(hang.from.1, to.1, t) + 30.0 * (std::f32::consts::PI * t).sin())));
        self.before.clone_from(&self.points);
        (self.hung, self.awake) = (hang, Some(0));
        while self.awake.is_some() {
            self.fall(0.93);
        }
    }

    /// One step on, hanging from `hang`. Costs nothing at rest.
    pub fn step(&mut self, hang: Hang) {
        if self.hung != hang {
            (self.hung, self.awake) = (hang, Some(0));
        }
        if self.awake.is_some() {
            self.fall(0.965);
        }
    }

    fn fall(&mut self, keep: f32) {
        let Hang { from, to, length, floor } = self.hung;
        let n = self.points.len();
        let link = length / (n - 1) as f32;
        for (p, q) in self.points.iter_mut().zip(&mut self.before) {
            let v = ((p.0 - q.0) * keep, (p.1 - q.1) * keep);
            *q = *p;
            // (what lies on the floor doesn't slide far)
            let slide = if p.1 >= floor - 0.5 { 0.5 } else { 1.0 };
            *p = (p.0 + v.0 * slide, p.1 + v.1 + GRAVITY);
        }
        for _ in 0..PULLS {
            self.pin(from, to, link);
            // every other link, then the ones between
            for first in [0, 1] {
                for i in (first..n - 1).step_by(2) {
                    let (a, b) = (self.points[i], self.points[i + 1]);
                    let d = (b.0 - a.0, b.1 - a.1);
                    let off = (1.0 - link / (d.0.hypot(d.1) + 1e-6)) / 2.0;
                    self.points[i] = (a.0 + d.0 * off, a.1 + d.1 * off);
                    self.points[i + 1] = (b.0 - d.0 * off, b.1 - d.1 * off);
                }
            }
            for p in &mut self.points {
                *p = (p.0.max(0.5), p.1.min(floor));
            }
        }
        self.pin(from, to, link);
        let moved = self.points.iter().zip(&self.before).any(|(p, q)| (p.0 - q.0).abs().max((p.1 - q.1).abs()) > REST);
        self.awake = self.awake.map(|n| n + 1).filter(|n| moved && *n < TIRED);
        if self.awake.is_none() {
            self.before.clone_from(&self.points);
        }
    }

    /// It leaves the jack downwards and goes into the socket from the side.
    fn pin(&mut self, from: Spot, to: Option<Spot>, link: f32) {
        let n = self.points.len();
        self.points[0] = from;
        self.points[1] = (from.0, from.1 + link);
        if let Some(to) = to {
            self.points[n - 1] = to;
            self.points[n - 2] = (to.0 - link, to.1);
        }
    }

    /// The plug at `to` now, the cable following with the next step.
    pub fn hold(&mut self, to: Spot) {
        if let Some(p) = self.points.last_mut() {
            *p = to;
        }
    }

    pub fn points(&self) -> &[Spot] {
        &self.points
    }

    /// Where the plug is.
    pub fn end(&self) -> Spot {
        self.points.last().copied().unwrap_or_default()
    }
}
