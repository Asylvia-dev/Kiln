use super::{Field, RawField, Result};

/// xEdit wbDefinitionsTES5.pas, SNDR. Attenuation is stored in hundredths of a dB.
#[derive(Debug, Default)]
pub struct Descriptor {
    pub kind: Option<DescriptorKind>,
    pub category: Option<u32>,
    pub alternate_for: Option<u32>,
    pub output_model: Option<u32>,
    pub files: Vec<String>,
    pub playback: Option<Playback>,
    pub levels: Option<Levels>,
    pub conditions: Vec<RawField>,
    pub localized_string: Option<Vec<u8>>,
}

/// SNDR.CNAM hashes in xEdit's TES5 definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DescriptorKind {
    Standard,
    Unknown(u32),
}

impl From<u32> for DescriptorKind {
    fn from(hash: u32) -> Self {
        match hash {
            0x1EEF_540A => Self::Standard,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug)]
pub struct Playback {
    /// 0 none, 8 loop, 16 fast envelope, 32 slow envelope.
    pub looping: u8,
    pub rumble: u8,
    pub unknown: [u8; 2],
}

#[derive(Debug)]
pub struct Levels {
    pub frequency_shift_percent: i8,
    pub frequency_variance_percent: i8,
    pub priority: u8,
    pub variance_db: u8,
    pub attenuation_hundredths_db: u16,
}

impl Descriptor {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"CNAM" => f.set(&mut self.kind, |f| f.uint().map(DescriptorKind::from))?,
            b"GNAM" => f.set(&mut self.category, Field::link)?,
            b"SNAM" => f.set(&mut self.alternate_for, Field::link)?,
            b"ONAM" => f.set(&mut self.output_model, Field::link)?,
            b"ANAM" => self.files.push(f.text()?),
            b"FNAM" => f.set(&mut self.localized_string, |f| Ok(f.bytes.to_vec()))?,
            b"CTDA" | b"CIS1" | b"CIS2" => self.conditions.push(f.raw()),
            b"LNAM" => f.set(&mut self.playback, |f| {
                let &[a, looping, b, rumble] = f.fixed()?;
                Ok(Playback {
                    looping,
                    rumble,
                    unknown: [a, b],
                })
            })?,
            b"BNAM" => f.set(&mut self.levels, |f| {
                let &[shift, spread, priority, variance_db, lo, hi] = f.fixed()?;
                Ok(Levels {
                    frequency_shift_percent: shift as i8,
                    frequency_variance_percent: spread as i8,
                    priority,
                    variance_db,
                    attenuation_hundredths_db: u16::from_le_bytes([lo, hi]),
                })
            })?,
            _ => f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, SOUN. Some markers retain an old FNAM pathname and SNDD.
#[derive(Debug, Default)]
pub struct Marker {
    pub descriptor: Option<u32>,
    pub bounds: Option<[i16; 6]>,
    pub legacy_file: Option<String>,
    pub legacy_data: Option<Vec<u8>>,
}

impl Field<'_> {
    pub(super) fn bounds(&self) -> Result<[i16; 6]> {
        let bytes = self.fixed::<12>()?;
        Ok(std::array::from_fn(|i| {
            i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]])
        }))
    }
}

impl Marker {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"SDSC" => f.set(&mut self.descriptor, Field::link)?,
            b"OBND" => f.set(&mut self.bounds, Field::bounds)?,
            b"FNAM" => f.set(&mut self.legacy_file, Field::text)?,
            b"SNDD" => f.set(&mut self.legacy_data, |f| Ok(f.bytes.to_vec()))?,
            _ => f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, SOPM.
#[derive(Debug, Default)]
pub struct OutputModel {
    pub flags: Option<u8>,
    pub unknown_nam1: Option<[u8; 2]>,
    pub reverb_send_percent: Option<u8>,
    pub kind: Option<u32>,
    /// ONAM rows in file order, each routing to L/R/C/LFE/RL/RR/BL/BR.
    /// Skyrim.esm's SOMStereo sends the first row to both front speakers, the second to
    /// left speakers and the third to right speakers. Mono, stereo-left and stereo-right
    /// inputs are inferred. [xEdit labels the rows by index and questions the third.](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas#L10332-L10347)
    pub routing: Option<[[u8; 8]; 3]>,
    pub attenuation: Option<Attenuation>,
    pub legacy_data: Vec<RawField>,
}

#[derive(Debug)]
pub struct Attenuation {
    pub unknown_prefix: [u8; 4],
    pub min_distance: f32,
    pub max_distance: f32,
    pub curve: [u8; 5],
    pub unknown_tail: [u8; 3],
}

impl OutputModel {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"NAM1" => {
                if !f.repeated(self.flags.is_some()) {
                    let &[flags, a, b, send] = f.fixed()?;
                    self.flags = Some(flags);
                    self.unknown_nam1 = Some([a, b]);
                    self.reverb_send_percent = Some(send);
                }
            }
            b"MNAM" => f.set(&mut self.kind, Field::uint)?,
            b"ONAM" => f.set(&mut self.routing, |f| {
                let bytes = f.fixed::<24>()?;
                Ok(std::array::from_fn(|i| bytes[i * 8..i * 8 + 8].try_into().unwrap()))
            })?,
            b"ANAM" => f.set(&mut self.attenuation, |f| {
                let bytes = f.fixed::<20>()?;
                Ok(Attenuation {
                    unknown_prefix: bytes[..4].try_into().unwrap(),
                    min_distance: f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
                    max_distance: f32::from_le_bytes(bytes[8..12].try_into().unwrap()),
                    curve: bytes[12..17].try_into().unwrap(),
                    unknown_tail: bytes[17..].try_into().unwrap(),
                })
            })?,
            b"CNAM" | b"SNAM" | b"FNAM" => {
                if !f.repeated(self.legacy_data.iter().any(|field| field.tag == f.tag)) {
                    self.legacy_data.push(f.raw());
                }
            }
            _ => f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, SNCT. The two volume fractions have denominator 65535.
#[derive(Debug, Default)]
pub struct Category {
    pub name_bytes: Option<Vec<u8>>,
    pub flags: Option<u32>,
    pub parent: Option<u32>,
    pub volume: Option<u16>,
    pub menu_value: Option<u16>,
}

impl Category {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"FULL" => f.set(&mut self.name_bytes, |f| Ok(f.bytes.to_vec()))?,
            b"FNAM" => f.set(&mut self.flags, Field::uint)?,
            b"PNAM" => f.set(&mut self.parent, Field::link)?,
            b"VNAM" => f.set(&mut self.volume, Field::word)?,
            b"UNAM" => f.set(&mut self.menu_value, Field::word)?,
            _ => f.unknown(),
        }
        Ok(())
    }
}
