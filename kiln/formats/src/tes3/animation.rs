//! NIF 4 has no block lengths. Consume controller and skin records to reach the
//! static geometry in animated objects. The exterior uses their authored rest pose.
use super::Result;
use crate::bin::Cur;

fn keys(c: &mut Cur, n: usize, interpolation: u32, value: usize, quat: bool) -> Result<()> {
    if n == 0 {
        return Ok(());
    }
    let size = match interpolation {
        1 | 5 => 4 + value,
        2 if quat => 4 + value,
        2 => 4 + 3 * value,
        3 => 4 + value + 12,
        _ => return Err(format!("unsupported NIF key interpolation {interpolation}").into()),
    };
    c.skip(n * size)?;
    Ok(())
}

fn group(c: &mut Cur, value: usize) -> Result<()> {
    let n = c.u32()? as usize;
    if n > 0 {
        let interp = c.u32()?;
        keys(c, n, interp, value, false)?;
    }
    Ok(())
}

pub(super) fn skip(kind: &str, c: &mut Cur) -> Result<()> {
    match kind {
        "NiKeyframeController" => c.skip(30)?,
        "NiGeomMorpherController" => c.skip(31)?,
        "NiKeyframeData" => {
            let n = c.u32()? as usize;
            if n > 0 {
                let mode = c.u32()?;
                if mode == 4 {
                    c.skip(4)?;
                    for _ in 0..3 {
                        group(c, 4)?;
                    }
                } else {
                    keys(c, n, mode, 16, true)?;
                }
            }
            group(c, 12)?;
            group(c, 4)?;
        }
        "NiMorphData" => {
            let count = c.u32()?;
            let n = c.u32()? as usize;
            c.skip(1)?;
            for _ in 0..count {
                let k = c.u32()? as usize;
                let mode = c.u32()?;
                keys(c, k, mode, 4, false)?;
                c.skip(12 * n)?;
            }
        }
        "NiSkinInstance" => {
            c.skip(8)?;
            let n = c.u32()? as usize;
            c.skip(n * 4)?;
        }
        "NiSkinData" => {
            c.skip(52)?;
            let count = c.u32()?;
            c.skip(4)?;
            for _ in 0..count {
                c.skip(52 + 16)?;
                let n = c.u16()? as usize;
                c.skip(n * 6)?;
            }
        }
        "NiParticleSystemController" => {
            // Time controller, emission parameters, emitter link, spawn parameters.
            c.skip(26 + 56 + 8 + 1 + 12 + 2 + 12 + 4 + 16)?;
            let n = c.u16()? as usize;
            c.skip(2 + n * 40 + 13)?;
        }
        "NiParticleGrowFade" => c.skip(16)?,
        "NiParticleColorModifier" => c.skip(12)?,
        "NiGravity" => c.skip(44)?,
        "NiColorData" => group(c, 16)?,
        _ => return Err(format!("unsupported TES3 NIF block {kind}").into()),
    }
    Ok(())
}
