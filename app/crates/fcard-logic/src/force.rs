//! Force-directed layout simulation in world units. Deterministic, no randomness.

const REST: f32 = 60.0;
const REPEL: f32 = 1000.0;
const SPRING: f32 = 0.3;
const GRAVITY: f32 = 0.01;
const DAMPING: f32 = 0.85;
const MAX_STEP: f32 = 30.0;
const ALPHA_DECAY: f32 = 0.99;
const ALPHA_MIN: f32 = 0.02;

pub struct Sim {
    pos: Vec<(f32, f32)>,
    vel: Vec<(f32, f32)>,
    edges: Vec<(usize, usize)>,
    pinned: Vec<Option<(f32, f32)>>,
    alpha: f32,
}

/// Repulsion on node `i` at `p` from all others, plus gravity to the origin.
fn repulsion(i: usize, p: (f32, f32), all: &[(f32, f32)]) -> (f32, f32) {
    let f0 = (-GRAVITY * p.0, -GRAVITY * p.1);
    all.iter()
        .enumerate()
        .filter(|&(j, _)| j != i)
        .fold(f0, |(fx, fy), (j, &(qx, qy))| {
            let (mut dx, mut dy) = (p.0 - qx, p.1 - qy);
            if dx * dx + dy * dy < 1e-6 {
                // Coincident: split apart along x, opposite ways for the pair.
                (dx, dy) = (if i < j { 0.1 } else { -0.1 }, 0.0);
            }
            let d2 = (dx * dx + dy * dy).max(1.0);
            let k = REPEL / d2 / d2.sqrt();
            (fx + dx * k, fy + dy * k)
        })
}

impl Sim {
    pub fn new(n: usize, edges: &[(usize, usize)]) -> Self {
        let pos = (0..n)
            .map(|i| {
                #[expect(clippy::cast_precision_loss, reason = "node index in a spiral")]
                let i = i as f32;
                let (r, a) = (REST * 0.5 * (i + 0.5).sqrt(), i * 2.399_963_1);
                (r * a.cos(), r * a.sin())
            })
            .collect();
        Self {
            pos,
            vel: vec![(0.0, 0.0); n],
            edges: edges
                .iter()
                .copied()
                .filter(|&(a, b)| a < n && b < n && a != b)
                .collect(),
            pinned: vec![None; n],
            alpha: 1.0,
        }
    }

    /// One tick; returns the kinetic energy.
    pub fn step(&mut self) -> f32 {
        // shortcut: O(n^2) repulsion, fine below ~1500 nodes; Barnes-Hut beyond
        let mut force: Vec<(f32, f32)> = self
            .pos
            .iter()
            .enumerate()
            .map(|(i, &p)| repulsion(i, p, &self.pos))
            .collect();
        for &(a, b) in &self.edges {
            let (Some(&(ax, ay)), Some(&(bx, by))) = (self.pos.get(a), self.pos.get(b)) else {
                continue;
            };
            let (dx, dy) = (bx - ax, by - ay);
            let d = dx.hypot(dy);
            if d < 1e-3 {
                continue;
            }
            let k = SPRING * (d - REST) / d;
            if let Some(f) = force.get_mut(a) {
                f.0 += dx * k;
                f.1 += dy * k;
            }
            if let Some(f) = force.get_mut(b) {
                f.0 -= dx * k;
                f.1 -= dy * k;
            }
        }
        let mut energy = 0.0;
        let items = self
            .pos
            .iter_mut()
            .zip(&mut self.vel)
            .zip(&force)
            .zip(&self.pinned);
        for (((p, v), f), pin) in items {
            if let Some(at) = pin {
                *p = *at;
                *v = (0.0, 0.0);
                continue;
            }
            *v = (
                (v.0 + f.0 * self.alpha) * DAMPING,
                (v.1 + f.1 * self.alpha) * DAMPING,
            );
            let len = v.0.hypot(v.1);
            if len > MAX_STEP {
                *v = (v.0 * MAX_STEP / len, v.1 * MAX_STEP / len);
            }
            *p = (p.0 + v.0, p.1 + v.1);
            energy += 0.5 * v.0.hypot(v.1).powi(2);
        }
        self.alpha *= ALPHA_DECAY;
        energy
    }

    pub fn positions(&self) -> &[(f32, f32)] {
        &self.pos
    }

    /// Hold node i at a point (dragging) or release it (None). Out-of-range i is ignored.
    pub fn pin(&mut self, i: usize, at: Option<(f32, f32)>) {
        if let Some(slot) = self.pinned.get_mut(i) {
            *slot = at;
            if let (Some(p), Some(at)) = (self.pos.get_mut(i), at) {
                *p = at;
            }
        }
    }

    pub fn settled(&self) -> bool {
        self.alpha < ALPHA_MIN
    }

    pub fn reheat(&mut self) {
        self.alpha = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &mut Sim) {
        for _ in 0..2000 {
            s.step();
            if s.settled() {
                return;
            }
        }
    }

    #[test]
    fn pair_settles_near_rest() {
        let mut s = Sim::new(2, &[(0, 1)]);
        run(&mut s);
        assert!(s.settled());
        let (a, b) = (s.positions()[0], s.positions()[1]);
        let d = (a.0 - b.0).hypot(a.1 - b.1);
        assert!((d - REST).abs() < 15.0, "d = {d}");
    }

    #[test]
    fn degenerate_inputs_stay_finite() {
        for n in 0..2 {
            let mut s = Sim::new(n, &[(0, 5)]);
            assert!(s.step().is_finite());
        }
        let mut s = Sim::new(2, &[(0, 1)]);
        s.pin(0, Some((5.0, 5.0)));
        s.pin(1, Some((5.0, 5.0)));
        s.pin(9, None);
        s.step();
        s.pin(1, None);
        for _ in 0..10 {
            assert!(s.step().is_finite());
        }
        assert!(
            s.positions()
                .iter()
                .all(|p| p.0.is_finite() && p.1.is_finite())
        );
    }

    #[test]
    fn chain_settles() {
        let edges: Vec<_> = (0..49).map(|i| (i, i + 1)).collect();
        let mut s = Sim::new(50, &edges);
        let mut steps = 0;
        while !s.settled() && steps < 2000 {
            s.step();
            steps += 1;
        }
        assert!(s.settled());
        s.reheat();
        assert!(!s.settled());
    }
}
