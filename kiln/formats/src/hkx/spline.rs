//! Skyrim SE stores each transform channel as a constant or a quantized B-spline.
//! Knots are block-local integer frame numbers. Rotation uses "smallest three" 40-bit encoding.
use super::{Transform, R};
use crate::bin::Cur;

struct Knots {
    degree: usize,
    bytes: Vec<u8>,
    count: usize,
}

impl Knots {
    fn read(c: &mut Cur) -> R<Self> {
        let count = usize::from(c.u16()?) + 1;
        let degree = usize::from(c.u8()?);
        if degree > 3 || count <= degree {
            return Err("invalid HKX spline degree".into());
        }
        let bytes = c.bytes(count + degree + 1)?.to_vec();
        if bytes.windows(2).any(|w| w[0] > w[1]) {
            return Err("unsorted HKX knots".into());
        }
        Ok(Self { degree, bytes, count })
    }
}

enum Channel<const N: usize> {
    Constant([f32; N]),
    Spline(Knots, Vec<[f32; N]>),
}

impl<const N: usize> Channel<N> {
    fn sample(&self, frame: u8) -> [f32; N] {
        let (k, points) = match self {
            Self::Constant(v) => return *v,
            Self::Spline(knots, points) => (knots, points),
        };
        let p = k.degree;
        let frame = frame.clamp(k.bytes[p], k.bytes[k.count]);
        let span = k.bytes.partition_point(|v| *v <= frame).saturating_sub(1).clamp(p, k.count - 1);
        let mut window = [[0.; N]; 4];
        window[..=p].copy_from_slice(&points[span - p..=span]);
        // de Boor evaluation. Cascaded interpolation also handles repeated endpoint knots.
        for r in 1..=p {
            for j in (r..=p).rev() {
                let i = span - p + j;
                let width = k.bytes[i + p + 1 - r] - k.bytes[i];
                let a = if width == 0 {
                    0.
                } else {
                    (f32::from(frame) - f32::from(k.bytes[i])) / f32::from(width)
                };
                for axis in 0..N {
                    let left = window[j - 1][axis];
                    window[j][axis] = left + (window[j][axis] - left) * a;
                }
            }
        }
        window[p]
    }
}

fn align4(c: &mut Cur) -> R<()> {
    c.skip((4 - c.p % 4) % 4)?;
    Ok(())
}

fn finite(c: &mut Cur) -> R<f32> {
    let v = c.f32()?;
    if !v.is_finite() {
        return Err("non-finite HKX spline control".into());
    }
    Ok(v)
}

fn vector(c: &mut Cur, mask: u8, precision: u8, default: f32) -> R<Channel<3>> {
    let dynamic = mask >> 4;
    let mut value = [default; 3];
    if dynamic == 0 {
        for (axis, v) in value.iter_mut().enumerate() {
            if mask & (1 << axis) != 0 {
                *v = finite(c)?;
            }
        }
        return Ok(Channel::Constant(value));
    }
    if precision > 1 {
        return Err("unsupported HKX vector precision".into());
    }
    let knots = Knots::read(c)?;
    align4(c)?;
    let mut width = [0.; 3];
    for axis in 0..3 {
        if dynamic & (1 << axis) != 0 {
            value[axis] = finite(c)?;
            width[axis] = finite(c)? - value[axis];
        } else if mask & (1 << axis) != 0 {
            value[axis] = finite(c)?;
        }
    }
    let lanes = (dynamic & 7).count_ones() as usize;
    // Bit 7 still introduces a knot table, but only X, Y and Z have control values.
    if lanes == 0 { return Ok(Channel::Constant(value)); }
    c.check_count(knots.count, lanes * (usize::from(precision) + 1))?;
    let mut points = Vec::with_capacity(knots.count);
    for _ in 0..knots.count {
        let mut point = value;
        for axis in 0..3 {
            if dynamic & (1 << axis) != 0 {
                let fraction =
                    if precision == 1 { f32::from(c.u16()?) / 65535. } else { f32::from(c.u8()?) / 255. };
                point[axis] += fraction * width[axis];
            }
        }
        points.push(point);
    }
    Ok(Channel::Spline(knots, points))
}

/// Havok THREECOMP40 keeps three 12-bit lanes around zero at 0x7ff,
/// followed by the index and sign of the omitted component.
fn unpack_quat(c: &mut Cur) -> R<[f32; 4]> {
    let mut le = [0; 8];
    le[..5].copy_from_slice(c.bytes(5)?);
    let mut bits = u64::from_le_bytes(le);
    let missing = ((bits >> 36) & 3) as usize;
    let sign = if bits & (1 << 38) == 0 { 1. } else { -1. };
    let mut result = [0.; 4];
    let mut square = 0.;
    for (i, value) in result.iter_mut().enumerate() {
        if i != missing {
            *value = ((bits & 0xfff) as i32 - 2047) as f32 * 0.000345436;
            square += *value * *value;
            bits >>= 12;
        }
    }
    result[missing] = sign * (1.0_f32 - square).max(0.).sqrt();
    Ok(result)
}

fn rotation(c: &mut Cur, mask: u8, precision: u8) -> R<Channel<4>> {
    if mask == 0 {
        return Ok(Channel::Constant([0., 0., 0., 1.]));
    }
    if precision != 1 {
        return Err(format!("unsupported HKX rotation precision {precision}").into());
    }
    if mask >> 4 == 0 {
        return Ok(Channel::Constant(unpack_quat(c)?));
    }
    let knots = Knots::read(c)?;
    c.check_count(knots.count, 5)?;
    let mut points: Vec<[f32; 4]> = Vec::with_capacity(knots.count);
    for _ in 0..knots.count {
        let mut q = unpack_quat(c)?;
        if let Some(prev) = points.last() {
            if prev.iter().zip(q).map(|(a, b)| a * b).sum::<f32>() < 0. {
                q = q.map(|v| -v);
            }
        }
        points.push(q);
    }
    Ok(Channel::Spline(knots, points))
}

pub(super) fn decode(bytes: &[u8], mask_size: usize, frames: &mut [Vec<Transform>], overlap: bool) -> R<()> {
    let tracks = frames[0].len();
    if mask_size < tracks * 4 || mask_size > bytes.len() {
        return Err("invalid HKX spline mask length".into());
    }
    let mut c = Cur::at(bytes, mask_size);
    for (track, mask) in bytes[..tracks * 4].chunks_exact(4).enumerate() {
        let translation = vector(&mut c, mask[1], mask[0] & 3, 0.)?;
        align4(&mut c)?;
        let rot = rotation(&mut c, mask[2], (mask[0] >> 2) & 15)?;
        align4(&mut c)?;
        let scale = vector(&mut c, mask[3], mask[0] >> 6, 1.)?;
        align4(&mut c)?;
        // Adjacent blocks include one shared key. Keep the prior block's endpoint.
        for (frame, pose) in frames.iter_mut().enumerate().skip(usize::from(overlap)) {
            let q = rot.sample(frame as u8);
            let length = q.iter().map(|v| v * v).sum::<f32>().sqrt();
            if !length.is_finite() || length < f32::EPSILON {
                return Err("invalid HKX quaternion".into());
            }
            pose[track] = Transform {
                translation: translation.sample(frame as u8),
                rotation: q.map(|v| v / length),
                scale: scale.sample(frame as u8),
            };
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_moving_rotation_and_preserves_the_block_overlap() {
        // One degree-1 XYZW rotation spline with knots at frames zero and two.
        let mut block = vec![0x45, 0, 0xf0, 0, 1, 0, 1, 0, 0, 2, 2];
        for x in [2047u64, 3071] {
            let xyz_w_positive = x | (2047u64 << 12) | (2047u64 << 24) | (3u64 << 36);
            block.extend_from_slice(&xyz_w_positive.to_le_bytes()[..5]);
        }
        block.resize(24, 0);
        let mut frames = vec![vec![Transform::default()]; 3];
        decode(&block, 4, &mut frames, false).unwrap();
        assert_eq!(frames[0][0].rotation, [0., 0., 0., 1.]);
        let x = 1024. * 0.000345436_f32;
        let angle = x.asin();
        for (i, frame) in frames.iter().enumerate() {
            let theta = angle * (i as f32 / 2.);
            assert!((frame[0].rotation[0] - theta.sin()).abs() < 1e-6);
            assert!((frame[0].rotation[3] - theta.cos()).abs() < 1e-6);
        }
        let endpoint = frames[2][0].rotation;
        frames[0][0].rotation = endpoint;
        decode(&block, 4, &mut frames, true).unwrap();
        assert_eq!(frames[0][0].rotation, endpoint);
        assert!(decode(&block[..20], 4, &mut frames, false).is_err());
    }

    #[test]
    fn evaluates_interior_knots_and_quadratic_endpoints() {
        let knots = Knots { degree: 2, bytes: vec![0, 0, 0, 2, 4, 4, 4], count: 4 };
        let curve = Channel::Spline(knots, vec![[0.], [4.], [8.], [0.]]);
        assert_eq!([0, 1, 2, 3, 4].map(|f| curve.sample(f)[0]), [0., 3.5, 6., 5.5, 0.]);
    }
}
