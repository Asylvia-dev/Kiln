//! Small deterministic vector maths on libm: the same bits natively and in WebAssembly.

use core::ops::{Add, AddAssign, Div, Mul, Neg, Sub, SubAssign};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v3(x: f32, y: f32, z: f32) -> V3 {
    V3 { x, y, z }
}

impl V3 {
    pub const ZERO: V3 = v3(0.0, 0.0, 0.0);
    pub const X: V3 = v3(1.0, 0.0, 0.0);
    pub const Y: V3 = v3(0.0, 1.0, 0.0);
    pub const Z: V3 = v3(0.0, 0.0, 1.0);
    pub fn dot(self, o: V3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: V3) -> V3 {
        v3(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
    pub fn len_sq(self) -> f32 {
        self.dot(self)
    }
    pub fn len(self) -> f32 {
        libm::sqrtf(self.len_sq())
    }
    pub fn norm_or(self, fallback: V3) -> V3 {
        let l = self.len();
        if l > 1e-12 { self / l } else { fallback }
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    pub fn from_arr(a: [f32; 3]) -> V3 {
        v3(a[0], a[1], a[2])
    }
    pub fn arr(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
}

impl Add for V3 { type Output = V3; fn add(self, o: V3) -> V3 { v3(self.x + o.x, self.y + o.y, self.z + o.z) } }
impl Sub for V3 { type Output = V3; fn sub(self, o: V3) -> V3 { v3(self.x - o.x, self.y - o.y, self.z - o.z) } }
impl Mul<f32> for V3 { type Output = V3; fn mul(self, s: f32) -> V3 { v3(self.x * s, self.y * s, self.z * s) } }
impl Div<f32> for V3 { type Output = V3; fn div(self, s: f32) -> V3 { v3(self.x / s, self.y / s, self.z / s) } }
impl Neg for V3 { type Output = V3; fn neg(self) -> V3 { v3(-self.x, -self.y, -self.z) } }
impl AddAssign for V3 { fn add_assign(&mut self, o: V3) { *self = *self + o; } }
impl SubAssign for V3 { fn sub_assign(&mut self, o: V3) { *self = *self - o; } }

/// Unit quaternion (x, y, z, w).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Q {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub w: f32,
}

impl Default for Q {
    fn default() -> Self {
        Q::ID
    }
}

impl Q {
    pub const ID: Q = Q { x: 0.0, y: 0.0, z: 0.0, w: 1.0 };
    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Q {
        Q { x, y, z, w }
    }
    pub fn axis_angle(axis: V3, angle: f32) -> Q {
        let a = axis.norm_or(V3::X);
        let (s, c) = (libm::sinf(angle * 0.5), libm::cosf(angle * 0.5));
        Q { x: a.x * s, y: a.y * s, z: a.z * s, w: c }
    }
    pub fn xyz(self) -> V3 {
        v3(self.x, self.y, self.z)
    }
    pub fn conj(self) -> Q {
        Q { x: -self.x, y: -self.y, z: -self.z, w: self.w }
    }
    pub fn norm(self) -> Q {
        let l = libm::sqrtf(self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w);
        if l > 1e-12 { Q { x: self.x / l, y: self.y / l, z: self.z / l, w: self.w / l } } else { Q::ID }
    }
    pub fn rotate(self, v: V3) -> V3 {
        let u = self.xyz();
        let t = u.cross(v) * 2.0;
        v + t * self.w + u.cross(t)
    }
    /// q + 0.5 * [w, 0] * q * scale, normalised: the XPBD orientation update.
    pub fn integrate(self, w: V3, scale: f32) -> Q {
        let d = Q { x: w.x, y: w.y, z: w.z, w: 0.0 } * self;
        Q { x: self.x + 0.5 * scale * d.x, y: self.y + 0.5 * scale * d.y, z: self.z + 0.5 * scale * d.z, w: self.w + 0.5 * scale * d.w }.norm()
    }
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite() && self.w.is_finite()
    }
    /// Shortest-path spherical interpolation from self (t = 0) to b (t = 1).
    pub fn slerp(self, b: Q, t: f32) -> Q {
        let a = self;
        let mut d = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
        let b = if d < 0.0 {
            d = -d;
            Q { x: -b.x, y: -b.y, z: -b.z, w: -b.w }
        } else {
            b
        };
        if d > 0.9995 {
            return Q { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t, z: a.z + (b.z - a.z) * t, w: a.w + (b.w - a.w) * t }.norm();
        }
        let th = libm::acosf(d);
        let s = libm::sinf(th);
        let (wa, wb) = (libm::sinf((1.0 - t) * th) / s, libm::sinf(t * th) / s);
        Q { x: a.x * wa + b.x * wb, y: a.y * wa + b.y * wb, z: a.z * wa + b.z * wb, w: a.w * wa + b.w * wb }
    }
    /// From a rotation matrix given as columns.
    pub fn from_cols(c0: V3, c1: V3, c2: V3) -> Q {
        let (m00, m11, m22) = (c0.x, c1.y, c2.z);
        let tr = m00 + m11 + m22;
        let q = if tr > 0.0 {
            let s = libm::sqrtf(tr + 1.0) * 2.0;
            Q { w: 0.25 * s, x: (c1.z - c2.y) / s, y: (c2.x - c0.z) / s, z: (c0.y - c1.x) / s }
        } else if m00 > m11 && m00 > m22 {
            let s = libm::sqrtf(1.0 + m00 - m11 - m22) * 2.0;
            Q { w: (c1.z - c2.y) / s, x: 0.25 * s, y: (c1.x + c0.y) / s, z: (c2.x + c0.z) / s }
        } else if m11 > m22 {
            let s = libm::sqrtf(1.0 + m11 - m00 - m22) * 2.0;
            Q { w: (c2.x - c0.z) / s, x: (c1.x + c0.y) / s, y: 0.25 * s, z: (c2.y + c1.z) / s }
        } else {
            let s = libm::sqrtf(1.0 + m22 - m00 - m11) * 2.0;
            Q { w: (c0.y - c1.x) / s, x: (c2.x + c0.z) / s, y: (c2.y + c1.z) / s, z: 0.25 * s }
        };
        q.norm()
    }
}

impl Mul for Q {
    type Output = Q;
    fn mul(self, o: Q) -> Q {
        Q {
            w: self.w * o.w - self.x * o.x - self.y * o.y - self.z * o.z,
            x: self.w * o.x + self.x * o.w + self.y * o.z - self.z * o.y,
            y: self.w * o.y - self.x * o.z + self.y * o.w + self.z * o.x,
            z: self.w * o.z + self.x * o.y - self.y * o.x + self.z * o.w,
        }
    }
}

/// 3x3 matrix, row-major.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct M3 {
    pub r: [[f32; 3]; 3],
}

impl M3 {
    pub const ZERO: M3 = M3 { r: [[0.0; 3]; 3] };
    pub fn diag(d: V3) -> M3 {
        M3 { r: [[d.x, 0.0, 0.0], [0.0, d.y, 0.0], [0.0, 0.0, d.z]] }
    }
    pub fn mul_v(&self, v: V3) -> V3 {
        let r = &self.r;
        v3(r[0][0] * v.x + r[0][1] * v.y + r[0][2] * v.z, r[1][0] * v.x + r[1][1] * v.y + r[1][2] * v.z, r[2][0] * v.x + r[2][1] * v.y + r[2][2] * v.z)
    }
    /// s*I + t*(u u^T)
    pub fn iso_plus_axis(s: f32, t: f32, u: V3) -> M3 {
        let u = [u.x, u.y, u.z];
        let mut r = [[0.0; 3]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = t * u[i] * u[j] + if i == j { s } else { 0.0 };
            }
        }
        M3 { r }
    }
}

/// Signed angle from a to b about n (all unit, a and b perpendicular-ish to n), in [-pi, pi].
pub fn signed_angle(n: V3, a: V3, b: V3) -> f32 {
    let c = a.cross(b);
    let mut phi = libm::asinf(c.dot(n).clamp(-1.0, 1.0));
    if a.dot(b) < 0.0 {
        phi = core::f32::consts::PI - phi;
    }
    if phi > core::f32::consts::PI {
        phi -= core::f32::consts::TAU;
    }
    if phi < -core::f32::consts::PI {
        phi += core::f32::consts::TAU;
    }
    phi
}
