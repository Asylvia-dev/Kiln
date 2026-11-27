use super::{Field, RawField, Result};

/// xEdit wbDefinitionsTES5.pas, MUSC. Track order and repeated selections are meaningful.
#[derive(Debug, Default)]
pub struct MusicType {
    pub flags: Option<u32>,
    pub priority: Option<u16>,
    pub ducking_hundredths_db: Option<u16>,
    pub fade_seconds: Option<f32>,
    pub tracks: Vec<u32>,
}

impl MusicType {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"FNAM" => f.set(&mut self.flags, Field::uint)?,
            b"PNAM" => {
                if !f.repeated(self.priority.is_some()) {
                    let &[p, q, d, e] = f.fixed()?;
                    self.priority = Some(u16::from_le_bytes([p, q]));
                    self.ducking_hundredths_db = Some(u16::from_le_bytes([d, e]));
                }
            }
            b"WNAM" => f.set(&mut self.fade_seconds, Field::float)?,
            b"TNAM" => f.links(&mut self.tracks)?,
            _ => f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, MUST. A palette links other tracks; a silent track has a duration.
#[derive(Debug, Default)]
pub struct MusicTrack {
    pub kind: Option<TrackKind>,
    pub duration_seconds: Option<f32>,
    pub fade_out_seconds: Option<f32>,
    pub file: Option<String>,
    pub finale: Option<String>,
    pub loop_data: Option<MusicLoop>,
    pub cue_points: Vec<f32>,
    pub palette: Vec<u32>,
    pub condition_count: Option<u32>,
    pub conditions: Vec<RawField>,
}

/// MUST.CNAM hashes in xEdit's TES5 definitions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackKind {
    Palette,
    Single,
    Silent,
    Unknown(u32),
}

impl From<u32> for TrackKind {
    fn from(hash: u32) -> Self {
        match hash {
            0x23F6_78C3 => Self::Palette,
            0x6ED7_E048 => Self::Single,
            0xA1A9_C4D5 => Self::Silent,
            other => Self::Unknown(other),
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct MusicLoop {
    pub begins: f32,
    pub ends: f32,
    pub count: u32,
}

impl MusicTrack {
    pub(super) fn field(&mut self, f: &mut Field<'_>) -> Result<()> {
        match &f.tag {
            b"CNAM" => f.set(&mut self.kind, |f| f.uint().map(TrackKind::from))?,
            b"FLTV" => f.set(&mut self.duration_seconds, Field::float)?,
            b"DNAM" => f.set(&mut self.fade_out_seconds, Field::float)?,
            b"ANAM" => f.set(&mut self.file, Field::text)?,
            b"BNAM" => f.set(&mut self.finale, Field::text)?,
            b"LNAM" => f.set(&mut self.loop_data, |f| {
                let bytes = f.fixed::<12>()?;
                Ok(MusicLoop {
                    begins: f32::from_le_bytes(bytes[..4].try_into().unwrap()),
                    ends: f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
                    count: u32::from_le_bytes(bytes[8..].try_into().unwrap()),
                })
            })?,
            b"FNAM" => self
                .cue_points
                .extend(f.entries()?.iter().copied().map(f32::from_le_bytes)),
            b"SNAM" => f.links(&mut self.palette)?,
            b"CITC" => f.set(&mut self.condition_count, Field::uint)?,
            b"CTDA" | b"CIS1" | b"CIS2" => self.conditions.push(f.raw()),
            _ => f.unknown(),
        }
        Ok(())
    }
}
