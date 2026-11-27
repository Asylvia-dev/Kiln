use super::{EsmError, Field, Result};

/// xEdit wbDefinitionsTES5.pas, ASPC. RDAT supplies region sounds for an interior.
#[derive(Debug, Default)]
pub struct AcousticSpace {
    pub bounds: Option<[i16; 6]>,
    pub ambient: Option<u32>,
    pub region: Option<u32>,
    pub reverb: Option<u32>,
}

impl AcousticSpace {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"OBND" => f.set(&mut self.bounds, Field::bounds)?,
            b"SNAM" => f.set(&mut self.ambient, Field::link)?,
            b"RDAT" => f.set(&mut self.region, Field::link)?,
            b"BNAM" => f.set(&mut self.reverb, Field::link)?,
            _ => f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, REVB.
#[derive(Debug, Default)]
pub struct Reverb {
    pub parameters: Option<ReverbParameters>,
}

#[derive(Debug)]
pub struct ReverbParameters {
    pub decay_ms: u16,
    pub hf_reference_hz: u16,
    pub room_filter: i8,
    pub room_hf_filter: i8,
    pub reflections: i8,
    pub reverb_amplitude: i8,
    pub decay_hf_ratio_percent: u8,
    pub scaled_reflect_delay: u8,
    pub reverb_delay_ms: u8,
    pub diffusion_percent: u8,
    pub density_percent: u8,
    pub unknown: u8,
}

impl Reverb {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        if &f.tag != b"DATA" {
            f.unknown();
            return Ok(());
        }
        f.set(&mut self.parameters, |f| {
            let b = f.fixed::<14>()?;
            Ok(ReverbParameters {
                decay_ms: u16::from_le_bytes([b[0], b[1]]),
                hf_reference_hz: u16::from_le_bytes([b[2], b[3]]),
                room_filter: b[4] as i8,
                room_hf_filter: b[5] as i8,
                reflections: b[6] as i8,
                reverb_amplitude: b[7] as i8,
                decay_hf_ratio_percent: b[8],
                scaled_reflect_delay: b[9],
                reverb_delay_ms: b[10],
                diffusion_percent: b[11],
                density_percent: b[12],
                unknown: b[13],
            })
        })
    }
}

/// Audio projection of xEdit wbDefinitionsTES5.pas, REGN. Each RDAT starts a new entry.
/// RDSA is wbRegionSounds in wbDefinitionsCommon.pas (TES5 uses a float chance).
#[derive(Debug, Default)]
pub struct RegionAudio {
    pub entries: Vec<RegionSoundEntry>,
}

#[derive(Debug)]
pub struct RegionSoundEntry {
    pub flags: u8,
    pub priority: u8,
    /// All bytes following the six-byte sound RDAT header.
    pub unknown_tail: Vec<u8>,
    pub music: Option<u32>,
    pub sounds: Vec<RegionSound>,
}

#[derive(Debug)]
pub struct RegionSound {
    pub sound: u32,
    /// Low four bits select pleasant, cloudy, rainy and snowy weather.
    pub flags: u32,
    /// Playback chance as an authored fraction from 0.0 to 1.0.
    pub chance: f32,
}

impl RegionAudio {
    pub(super) fn field(&mut self, f: &mut Field<'_>, in_sound_entry: &mut bool) -> Result<()> {
        match &f.tag {
            b"RDAT" => {
                // xEdit leaves the trailing bytes unspecified; the first six are the header.
                let b = f.bytes.get(..6).ok_or_else(|| EsmError("short region header".into()))?;
                *in_sound_entry = u32::from_le_bytes(b[..4].try_into().unwrap()) == 7;
                if *in_sound_entry {
                    self.entries.push(RegionSoundEntry {
                        flags: b[4],
                        priority: b[5],
                        unknown_tail: f.bytes[6..].to_vec(),
                        music: None,
                        sounds: Vec::new(),
                    });
                }
            }
            b"RDMO" | b"RDSA" => {
                let entry = self
                    .entries
                    .last_mut()
                    .filter(|_| *in_sound_entry)
                    .ok_or_else(|| EsmError("region sound outside a sound RDAT".into()))?;
                if &f.tag == b"RDMO" {
                    f.set(&mut entry.music, Field::link)?;
                } else {
                    for b in f.entries::<12>()? {
                        entry.sounds.push(RegionSound {
                            sound: f.index.link(f.record, u32::from_le_bytes(b[..4].try_into().unwrap()))?,
                            flags: u32::from_le_bytes(b[4..8].try_into().unwrap()),
                            chance: f32::from_le_bytes(b[8..].try_into().unwrap()),
                        });
                    }
                }
            }
            _ => {} // Other region data (weather, map, objects, etc.) belongs to other readers.
        }
        Ok(())
    }
}

/// Audio projection of xEdit wbDefinitionsTES5.pas, CELL (XCAS, XCMO and XCLR).
#[derive(Debug, Default)]
pub struct CellAudio {
    pub acoustic_space: Option<u32>,
    pub music: Option<u32>,
    pub regions: Vec<u32>,
}

impl CellAudio {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"XCAS" => f.set(&mut self.acoustic_space, Field::link)?,
            b"XCMO" => f.set(&mut self.music, Field::link)?,
            b"XCLR" => f.links(&mut self.regions)?,
            _ => {}
        }
        Ok(())
    }
}
