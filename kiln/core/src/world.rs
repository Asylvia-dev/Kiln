//! The static world: heightfield, placed features, colliders, line of sight.
//! Built from a seed; identical on every client and on the authority.

use crate::rng::{bump, fbm, value_noise, Rng};

pub const HALF: f32 = 320.0;
pub const STEP: f32 = 2.0;
pub const N: usize = 321; // grid samples per side: 640 m / 2 m + 1
pub const WATER: f32 = 0.0;
const CELL: f32 = 16.0;
const CELLS: usize = 40; // 640 / 16

pub const SHRINE: (f32, f32) = (8.0, 24.0);
pub const VILLAGE: (f32, f32) = (0.0, 0.0);
pub const RUINS: (f32, f32) = (150.0, -130.0);
pub const LAKE: (f32, f32) = (-110.0, 90.0);

// Feature kinds (shared with the renderer).
pub const F_PINE: u8 = 0;
pub const F_PINE_CROOKED: u8 = 1;
pub const F_TREE: u8 = 2;
pub const F_ROCK: u8 = 3;
pub const F_HOUSE: u8 = 4;
pub const F_PILLAR: u8 = 5;
pub const F_SHRINE: u8 = 6;

#[derive(Clone, Copy, Debug)]
pub struct Feature {
    pub kind: u8,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub rot: f32,
    pub scale: f32,
    pub r: f32,
}

#[derive(Clone, Copy, Debug)]
struct Collider {
    boxed: bool,
    x: f32,
    z: f32,
    a: f32, // radius, or half width
    b: f32, // half depth
}

pub struct World {
    pub seed: u32,
    pub grid: Vec<f32>,
    pub features: Vec<Feature>,
    colliders: Vec<Collider>,
    cells: Vec<Vec<u32>>,
}

fn raw_height(x: f32, z: f32, seed: u32) -> f32 {
    let n = fbm(x / 260.0, z / 260.0, seed, 5);
    let mut h = (n - 0.42) * 95.0;
    let m = value_noise(x / 90.0, z / 90.0, seed.wrapping_add(17));
    let ridge = 1.0 - libm::fabsf(m * 2.0 - 1.0);
    h += ridge * ridge * ridge * 16.0;
    h += bump(x, z, RUINS.0, RUINS.1, 75.0) * 34.0;
    h -= bump(x, z, LAKE.0, LAKE.1, 70.0) * 30.0;
    let e = libm::fmaxf(libm::fabsf(x), libm::fabsf(z)) / HALF;
    if e > 0.78 {
        let k = libm::fminf(1.0, (e - 0.78) / 0.22);
        h = h * (1.0 - k) - 9.0 * k;
    }
    let vb = bump(x, z, VILLAGE.0, VILLAGE.1, 80.0);
    h = h * (1.0 - vb) + 6.0 * vb;
    // Flatten the ruins' top a little so there's room to fight.
    let rb = bump(x, z, RUINS.0, RUINS.1, 24.0);
    let top = raw_peak(seed);
    h * (1.0 - rb) + top * rb
}

fn raw_peak(seed: u32) -> f32 {
    // Height of the ruins plateau, computed without the plateau term.
    let (x, z) = RUINS;
    let n = fbm(x / 260.0, z / 260.0, seed, 5);
    let m = value_noise(x / 90.0, z / 90.0, seed.wrapping_add(17));
    let ridge = 1.0 - libm::fabsf(m * 2.0 - 1.0);
    (n - 0.42) * 95.0 + ridge * ridge * ridge * 16.0 + 34.0
}

fn seg_dist(px: f32, pz: f32, ax: f32, az: f32, bx: f32, bz: f32) -> f32 {
    let (dx, dz) = (bx - ax, bz - az);
    let t = (((px - ax) * dx + (pz - az) * dz) / (dx * dx + dz * dz)).clamp(0.0, 1.0);
    let (qx, qz) = (ax + dx * t - px, az + dz * t - pz);
    libm::sqrtf(qx * qx + qz * qz)
}

pub fn on_path(x: f32, z: f32) -> bool {
    seg_dist(x, z, VILLAGE.0, VILLAGE.1, RUINS.0, RUINS.1) < 5.0
        || seg_dist(x, z, VILLAGE.0, VILLAGE.1, LAKE.0 + 40.0, LAKE.1 - 30.0) < 4.0
}

impl World {
    pub fn new(seed: u32) -> World {
        let mut grid = vec![0.0f32; N * N];
        for j in 0..N {
            for i in 0..N {
                let x = -HALF + i as f32 * STEP;
                let z = -HALF + j as f32 * STEP;
                grid[j * N + i] = raw_height(x, z, seed);
            }
        }
        let mut w = World { seed, grid, features: Vec::new(), colliders: Vec::new(), cells: vec![Vec::new(); CELLS * CELLS] };
        w.place_features();
        w
    }

    pub fn height_at(&self, x: f32, z: f32) -> f32 {
        let gx = ((x + HALF) / STEP).clamp(0.0, (N - 1) as f32 - 0.001);
        let gz = ((z + HALF) / STEP).clamp(0.0, (N - 1) as f32 - 0.001);
        let (i, j) = (gx as usize, gz as usize);
        let (fx, fz) = (gx - i as f32, gz - j as f32);
        let a = self.grid[j * N + i];
        let b = self.grid[j * N + i + 1];
        let c = self.grid[(j + 1) * N + i];
        let d = self.grid[(j + 1) * N + i + 1];
        a + (b - a) * fx + (c - a) * fz + (a - b - c + d) * fx * fz
    }

    fn slope(&self, x: f32, z: f32) -> f32 {
        let dx = self.height_at(x + 1.5, z) - self.height_at(x - 1.5, z);
        let dz = self.height_at(x, z + 1.5) - self.height_at(x, z - 1.5);
        libm::sqrtf(dx * dx + dz * dz) / 3.0
    }

    fn add(&mut self, f: Feature, col: Option<Collider>) {
        self.features.push(f);
        if let Some(c) = col {
            let idx = self.colliders.len() as u32;
            let reach = if c.boxed { libm::fmaxf(c.a, c.b) } else { c.a };
            let (x0, x1) = (cell_of(c.x - reach), cell_of(c.x + reach));
            let (z0, z1) = (cell_of(c.z - reach), cell_of(c.z + reach));
            for cz in z0..=z1 {
                for cx in x0..=x1 {
                    self.cells[cz * CELLS + cx].push(idx);
                }
            }
            self.colliders.push(c);
        }
    }

    fn place_features(&mut self) {
        let mut rng = Rng::new(self.seed ^ 0x9e37_79b9);
        // Shrine of Returning: where everyone is reborn.
        let (sx, sz) = SHRINE;
        let sy = self.height_at(sx, sz);
        self.add(Feature { kind: F_SHRINE, x: sx, y: sy, z: sz, rot: 0.0, scale: 1.0, r: 1.6 }, Some(Collider { boxed: false, x: sx, z: sz, a: 1.6, b: 0.0 }));
        // Emberwick: a ring of houses.
        let spots: [(f32, f32, u8); 7] = [(-22.0, -10.0, 0), (-12.0, -26.0, 1), (8.0, -27.0, 1), (24.0, -12.0, 0), (26.0, 10.0, 0), (-25.0, 12.0, 0), (-10.0, 28.0, 1)];
        for (x, z, rot) in spots {
            let (hw, hd) = if rot == 0 { (3.0, 4.0) } else { (4.0, 3.0) };
            let y = self.height_at(x, z);
            self.add(Feature { kind: F_HOUSE, x, y, z, rot: rot as f32, scale: 1.0, r: 5.0 }, Some(Collider { boxed: true, x, z, a: hw + 0.1, b: hd + 0.1 }));
        }
        // The Hollow Throne: a broken ring of pillars on the hill.
        let (rx, rz) = RUINS;
        for k in 0..10 {
            let a = k as f32 / 10.0 * core::f32::consts::TAU;
            let x = rx + libm::cosf(a) * 11.0;
            let z = rz + libm::sinf(a) * 11.0;
            let s = if k % 3 == 1 { rng.range(0.25, 0.5) } else { rng.range(0.8, 1.0) };
            let y = self.height_at(x, z);
            self.add(Feature { kind: F_PILLAR, x, y, z, rot: a, scale: s, r: 0.9 }, Some(Collider { boxed: false, x, z, a: 0.9, b: 0.0 }));
        }
        // Forest.
        let step = 7.0f32;
        let cells = (2.0 * HALF / step) as i32;
        for j in 0..cells {
            for i in 0..cells {
                let x = -HALF + (i as f32 + rng.next()) * step;
                let z = -HALF + (j as f32 + rng.next()) * step;
                let forest = fbm(x / 140.0, z / 140.0, self.seed.wrapping_add(33), 3);
                let roll = rng.next();
                let kind_roll = rng.next();
                let scale = rng.range(0.8, 1.35);
                let rot = rng.range(0.0, core::f32::consts::TAU);
                if roll > (forest - 0.4) * 3.2 { continue; }
                if !self.free_spot(x, z, 1.5, 45.0) || self.slope(x, z) > 0.8 { continue; }
                let y = self.height_at(x, z);
                let kind = if y > 18.0 || kind_roll < 0.55 { if kind_roll < 0.2 { F_PINE_CROOKED } else { F_PINE } } else { F_TREE };
                let r = 0.45 * scale;
                self.add(Feature { kind, x, y, z, rot, scale, r }, Some(Collider { boxed: false, x, z, a: r, b: 0.0 }));
            }
        }
        // Rocks.
        let step = 23.0f32;
        let cells = (2.0 * HALF / step) as i32;
        for j in 0..cells {
            for i in 0..cells {
                let x = -HALF + (i as f32 + rng.next()) * step;
                let z = -HALF + (j as f32 + rng.next()) * step;
                let roll = rng.next();
                let scale = rng.range(0.6, 2.2);
                let rot = rng.range(0.0, core::f32::consts::TAU);
                if roll > 0.4 || !self.free_spot(x, z, 0.5, 60.0) { continue; }
                let y = self.height_at(x, z);
                self.add(Feature { kind: F_ROCK, x, y, z, rot, scale, r: 0.9 * scale }, Some(Collider { boxed: false, x, z, a: 0.9 * scale, b: 0.0 }));
            }
        }
    }

    fn free_spot(&self, x: f32, z: f32, min_h: f32, max_h: f32) -> bool {
        let h = self.height_at(x, z);
        let near = |p: (f32, f32), r: f32| (x - p.0) * (x - p.0) + (z - p.1) * (z - p.1) < r * r;
        h > min_h && h < max_h && !near(VILLAGE, 46.0) && !near(RUINS, 22.0) && !near(SHRINE, 8.0) && !on_path(x, z)
            && libm::fabsf(x) < HALF - 6.0 && libm::fabsf(z) < HALF - 6.0
    }

    /// Push a circle of radius r out of every collider it overlaps.
    pub fn collide(&self, mut x: f32, mut z: f32, r: f32) -> (f32, f32) {
        for _ in 0..2 {
            let (cx, cz) = (cell_of(x), cell_of(z));
            for &idx in &self.cells[cz * CELLS + cx] {
                let c = self.colliders[idx as usize];
                if c.boxed {
                    let px = (x).clamp(c.x - c.a, c.x + c.a);
                    let pz = (z).clamp(c.z - c.b, c.z + c.b);
                    let (dx, dz) = (x - px, z - pz);
                    let d2 = dx * dx + dz * dz;
                    if d2 < r * r {
                        if d2 > 1e-8 {
                            let d = libm::sqrtf(d2);
                            x = px + dx / d * r;
                            z = pz + dz / d * r;
                        } else {
                            // Centre inside the box: leave by the nearest side.
                            let ex = c.a - libm::fabsf(x - c.x);
                            let ez = c.b - libm::fabsf(z - c.z);
                            if ex < ez { x = c.x + (c.a + r) * sign(x - c.x); } else { z = c.z + (c.b + r) * sign(z - c.z); }
                        }
                    }
                } else {
                    let (dx, dz) = (x - c.x, z - c.z);
                    let rr = r + c.a;
                    let d2 = dx * dx + dz * dz;
                    if d2 < rr * rr {
                        if d2 > 1e-8 {
                            let d = libm::sqrtf(d2);
                            x = c.x + dx / d * rr;
                            z = c.z + dz / d * rr;
                        } else {
                            x = c.x + rr;
                        }
                    }
                }
            }
        }
        (x, z)
    }

    /// False when the terrain hides b from a.
    pub fn line_of_sight(&self, ax: f32, ay: f32, az: f32, bx: f32, by: f32, bz: f32) -> bool {
        for k in 1..16 {
            let t = k as f32 / 16.0;
            let (x, y, z) = (ax + (bx - ax) * t, ay + (by - ay) * t, az + (bz - az) * t);
            if self.height_at(x, z) > y + 0.3 {
                return false;
            }
        }
        true
    }
}

fn sign(v: f32) -> f32 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

fn cell_of(v: f32) -> usize {
    (((v + HALF) / CELL) as i32).clamp(0, CELLS as i32 - 1) as usize
}
