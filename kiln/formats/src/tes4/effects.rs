//! Static traversal of version 20.0.0.4 effect NIFs. Follow the installed texture
//! and scene links. Particle buffers and controller keys have no fixed-frame triangles.
use super::{av, keys, object, refs, sized, Block, Cur, Result};

fn optional_array(c: &mut Cur, count: usize, stride: usize) -> Result<()> {
    if c.u8()? != 0 {
        c.skip(count * stride)?;
    }
    Ok(())
}

fn particle_data(c: &mut Cur) -> Result<()> {
    c.skip(4)?;
    let count = usize::from(c.u16()?);
    c.skip(2)?;
    optional_array(c, count, 12)?;
    let flags = c.u16()?;
    if c.u8()? != 0 {
        c.skip(12 * count)?;
        if flags & 4096 != 0 {
            c.skip(24 * count)?;
        }
    }
    c.skip(16)?; // sphere
    optional_array(c, count, 16)?;
    c.skip(8 * count * usize::from(flags & 63) + 6)?;
    optional_array(c, count, 4)?; // radii
    c.skip(2)?; // active
    for stride in [4, 16, 4, 12] {
        optional_array(c, count, stride)?;
    } // sizes, rotations, angles, axes
    c.skip(28 * count)?; // velocity, age, lifetime, last update, generation, code
    optional_array(c, count, 4)?; // rotation speeds
    Ok(c.skip(4)?)
}

pub(super) fn block(c: &mut Cur, kind: &str) -> Result<Block> {
    // Each handled type here is from the Oblivion 20.0.0.4 / Bethesda 11 layout.
    match kind {
        "NiParticleSystem" => {
            let av = av(c)?;
            c.skip(8)?; // geometry data, skin
            if c.u8()? != 0 {
                sized(c)?;
                c.skip(4)?;
            } // optional shader
            c.skip(1)?; // world space
            refs(c)?;
            return Ok(Block::Particle(av));
        }
        "NiPSysData" => particle_data(c)?,
        "NiPSysUpdateCtlr" => c.skip(26)?, // NiTimeController
        "NiPSysEmitterCtlr" => {
            c.skip(30)?;
            sized(c)?;
            c.skip(4)?;
        } // interpolator, modifier, visibility
        "NiZBufferProperty" => {
            object(c)?;
            c.skip(6)?;
        }
        "NiFloatInterpolator" => c.skip(8)?,
        "NiBoolInterpolator" => c.skip(5)?,
        "NiPoint3Interpolator" => c.skip(16)?,
        "NiBoolData" => keys(c, 1)?,
        "NiColorData" => keys(c, 16)?,
        "NiFlipController" => {
            c.skip(34)?;
            return Ok(Block::Flip(refs(c)?));
        }
        "NiMaterialColorController" => c.skip(32)?,
        "NiControllerManager" => {
            c.skip(27)?;
            refs(c)?;
            c.skip(4)?;
        }
        "NiMultiTargetTransformController" => {
            c.skip(26)?;
            let count = usize::from(c.u16()?);
            c.skip(4 * count)?;
        }
        "NiControllerSequence" => {
            sized(c)?;
            let count = c.u32()? as usize;
            c.skip(4 + 33 * count)?; // grow-by, interpolator/controller/priority and 6 string palette fields
            c.skip(28)?;
            sized(c)?;
            c.skip(4)?;
        }
        "NiBlendFloatInterpolator" | "NiBlendBoolInterpolator" | "NiBlendPoint3Interpolator" => {
            let flags = c.u8()?;
            let count = usize::from(c.u8()?);
            c.skip(4)?;
            if flags & 1 == 0 {
                c.skip(20 + 17 * count)?;
            }
            c.skip(match kind {
                "NiBlendBoolInterpolator" => 1,
                "NiBlendPoint3Interpolator" => 12,
                _ => 4,
            })?;
        }
        "NiStringPalette" => {
            sized(c)?;
            c.skip(4)?;
        }
        "NiTextKeyExtraData" => {
            sized(c)?;
            for _ in 0..c.u32()? {
                c.skip(4)?;
                sized(c)?;
            }
        }
        "NiDefaultAVObjectPalette" => {
            c.skip(4)?;
            for _ in 0..c.u32()? {
                sized(c)?;
                c.skip(4)?;
            }
        }
        "NiPSysAgeDeathModifier"
        | "NiPSysBoxEmitter"
        | "NiPSysCylinderEmitter"
        | "NiPSysSpawnModifier"
        | "NiPSysGrowFadeModifier"
        | "NiPSysColorModifier"
        | "NiPSysRotationModifier"
        | "NiPSysGravityModifier"
        | "NiPSysPositionModifier"
        | "NiPSysBoundUpdateModifier" => {
            sized(c)?;
            c.skip(9)?; // NiPSysModifier name, order, target, active
            c.skip(match kind {
                "NiPSysAgeDeathModifier" => 5,
                // speed/variation, angles, color, radii, life/variation, emitter ref and dimensions
                "NiPSysBoxEmitter" => 72,
                "NiPSysCylinderEmitter" => 68,
                "NiPSysSpawnModifier" => 26,
                "NiPSysGrowFadeModifier" => 12,
                "NiPSysColorModifier" => 4,
                "NiPSysRotationModifier" => 30,
                "NiPSysGravityModifier" => 36,
                "NiPSysBoundUpdateModifier" => 2,
                _ => 0,
            })?;
        }
        _ => return Err(format!("unsupported TES4 NIF block {kind}").into()),
    }
    Ok(Block::Other)
}
