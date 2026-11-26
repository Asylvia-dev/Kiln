//! Seeded randomness and noise. Integer and basic float ops only: bit-identical everywhere.

#[derive(Clone, Copy, Debug)]
pub struct Rng {
    pub s: u32,
}

impl Rng {
    pub fn new(seed: u32) -> Self {
        Rng { s: seed }
    }
    pub fn next(&mut self) -> f32 {
        self.s = self.s.wrapping_add(0x6d2b_79f5);
        let mut t = self.s;
        t = (t ^ (t >> 15)).wrapping_mul(1 | t);
        t = t.wrapping_add((t ^ (t >> 7)).wrapping_mul(61 | t)) ^ t;
        ((t ^ (t >> 14)) as f64 / 4_294_967_296.0) as f32
    }
    pub fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.next()
    }
}

pub fn hash2(ix: i32, iz: i32, seed: u32) -> f32 {
    let mut h = ix
        .wrapping_mul(374_761_393)
        .wrapping_add(iz.wrapping_mul(668_265_263))
        .wrapping_add((seed as i32).wrapping_mul(1_442_695_041)) as u32;
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^= h >> 16;
    (h as f64 / 4_294_967_296.0) as f32
}

pub fn value_noise(x: f32, z: f32, seed: u32) -> f32 {
    let fx0 = libm::floorf(x);
    let fz0 = libm::floorf(z);
    let (ix, iz) = (fx0 as i32, fz0 as i32);
    let (fx, fz) = (x - fx0, z - fz0);
    let u = fx * fx * (3.0 - 2.0 * fx);
    let v = fz * fz * (3.0 - 2.0 * fz);
    let a = hash2(ix, iz, seed);
    let b = hash2(ix + 1, iz, seed);
    let c = hash2(ix, iz + 1, seed);
    let d = hash2(ix + 1, iz + 1, seed);
    a + (b - a) * u + (c - a) * v + (a - b - c + d) * u * v
}

pub fn fbm(x: f32, z: f32, seed: u32, octaves: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0f32, 1.0f32, 0.0f32, 1.0f32);
    for i in 0..octaves {
        sum += amp * value_noise(x * f, z * f, seed.wrapping_add(i * 101));
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    sum / norm
}

/// Smooth polynomial bump: 1 at the centre, 0 at radius r and beyond.
pub fn bump(x: f32, z: f32, cx: f32, cz: f32, r: f32) -> f32 {
    let d2 = ((x - cx) * (x - cx) + (z - cz) * (z - cz)) / (r * r);
    if d2 >= 1.0 {
        return 0.0;
    }
    let t = 1.0 - d2;
    t * t * (3.0 - 2.0 * t)
}
