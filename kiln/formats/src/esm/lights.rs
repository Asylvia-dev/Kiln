//! Skyrim LIGH and the light-specific fields on its placed REFRs.
//! xEdit: https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L7636-L7695
//! REFR: https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.6/Core/wbDefinitionsTES5.pas#L9387-L9409
use super::{sub, EsmError, Index, Plugin, Reference};
use crate::bin::Cur;

pub const NEGATIVE: u32 = 1 << 2;
pub const FLICKER: u32 = 1 << 3;
pub const OFF_BY_DEFAULT: u32 = 1 << 5;
pub const FLICKER_SLOW: u32 = 1 << 6;
pub const PULSE: u32 = 1 << 7;
pub const PULSE_SLOW: u32 = 1 << 8;
pub const SHADOW_SPOT: u32 = 1 << 10;
pub const SHADOW_HEMI: u32 = 1 << 11;
pub const SHADOW_OMNI: u32 = 1 << 12;

/// Base values, or values after applying one reference's overrides. Native distances
/// are game units. The CELL ambient/directional inheritance uses separate records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub radius: f32,
    pub color: [u8; 3],
    pub flags: u32,
    pub falloff_exponent: f32,
    pub fov: f32,
    pub near_clip: f32,
    pub period: f32,
    pub intensity_amplitude: f32,
    pub movement_amplitude: f32,
    pub fade: f32,
    pub end_distance_cap: f32,
    pub shadow_bias: f32,
}

type Fields<'a> = [([u8; 4], &'a [u8])];

fn finite(c: &mut Cur<'_>) -> Result<f32, EsmError> {
    let f = c.f32().map_err(|e| EsmError(e.to_string()))?;
    if !f.is_finite() { return Err(EsmError("non-finite light parameter".into())); }
    Ok(f)
}

impl PointLight {
    pub(super) fn read(fields: &Fields) -> Result<Self, EsmError> {
        let data = sub(fields, b"DATA").filter(|b| b.len() >= 48)
            .ok_or_else(|| EsmError("missing or short Skyrim LIGH DATA".into()))?;
        let mut c = Cur::new(&data[16..]);
        Ok(Self {
            radius: u32::from_le_bytes(data[4..8].try_into().unwrap()) as f32,
            color: data[8..11].try_into().unwrap(),
            flags: u32::from_le_bytes(data[12..16].try_into().unwrap()),
            falloff_exponent: finite(&mut c)?,
            fov: finite(&mut c)?,
            near_clip: finite(&mut c)?,
            period: finite(&mut c)?,
            intensity_amplitude: finite(&mut c)?,
            movement_amplitude: finite(&mut c)?,
            fade: sub(fields, b"FNAM").map(|b| finite(&mut Cur::new(b))).transpose()?.unwrap_or(1.0),
            end_distance_cap: 0.0,
            shadow_bias: 1.0,
        })
    }

    pub(super) fn placed(mut self, fields: &Fields, scale: f32) -> Result<Self, EsmError> {
        // xEdit's wbREFRRadiusToStr adds the signed on-disk XRDS to the base radius.
        let (radius, light) = placement_fields(fields)?;
        self.radius = (self.radius + radius) * scale;
        if let Some([fov, fade, cap, bias]) = light {
            self.fov += fov;
            self.fade += fade;
            self.end_distance_cap = cap;
            self.shadow_bias = bias;
        }
        Ok(self)
    }
}

pub(super) fn placement_fields(fields: &Fields) -> Result<(f32, Option<[f32; 4]>), EsmError> {
    let radius = sub(fields, b"XRDS").map(|b| finite(&mut Cur::new(b))).transpose()?.unwrap_or(0.0);
    let light = sub(fields, b"XLIG").map(|b| {
        // Some records carry a fifth, undocumented word.
        let mut c = Cur::new(b);
        Ok([finite(&mut c)?, finite(&mut c)?, finite(&mut c)?, finite(&mut c)?])
    }).transpose()?;
    Ok((radius, light))
}

impl Index {
    /// Resolve light parameters while reading the cell's normal REFRs. Outdoor streaming
    /// can continue to read references without retaining illumination data for every object.
    pub fn references_with_lights(
        &self, p: &Plugin, group: (usize, usize), mut light: impl FnMut(&Reference, PointLight),
    ) -> Result<Vec<Reference>, EsmError> {
        Self::read_references(p, group, |r, fields| {
            if let Some(base) = self.lights.get(&r.base) { light(r, base.placed(fields, r.scale)?); }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_placement_adjustments_do_not_change_the_base() {
        let mut data = [0u8; 48];
        data[4..8].copy_from_slice(&512u32.to_le_bytes());
        data[8..12].copy_from_slice(&[198, 162, 100, 0]);
        data[12..16].copy_from_slice(&0x1009u32.to_le_bytes());
        for (i, f) in [1.0f32, 90.0, 1.0, 0.333, 0.4, 16.0].iter().enumerate() {
            data[16 + 4*i..20 + 4*i].copy_from_slice(&f.to_le_bytes());
        }
        let base = PointLight::read(&[(*b"DATA", &data), (*b"FNAM", &2.0f32.to_le_bytes())]).unwrap();
        let xlig: Vec<u8> = [-5.0f32, -0.5, 0.0, 50.0, 0.0].iter().flat_map(|f| f.to_le_bytes()).collect();
        let light = base.placed(&[(*b"XRDS", &(-160.0f32).to_le_bytes()), (*b"XLIG", &xlig)], 0.5).unwrap();
        assert_eq!((light.radius, light.fade, light.fov, light.shadow_bias), (176.0, 1.5, 85.0, 50.0));
        assert_eq!((light.color, light.flags, light.period, light.movement_amplitude), ([198, 162, 100], 0x1009, 0.333, 16.0));
        assert_eq!(base.placed(&[], 1.0).unwrap(), base);
        assert!(base.placed(&[(*b"XLIG", &xlig[..12])], 1.0).is_err());
    }
}
