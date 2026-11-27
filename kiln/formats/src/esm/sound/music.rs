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
    pub(super) fn field(&mut self, f: &Field<'_>) -> Result<()> {
        match &f.tag {
            b"FNAM" => self.flags = Some(f.uint()?),
            b"PNAM" => {
                let &[p, q, d, e] = f.fixed()?;
                self.priority = Some(u16::from_le_bytes([p, q]));
                self.ducking_hundredths_db = Some(u16::from_le_bytes([d, e]));
            }
            b"WNAM" => self.fade_seconds = Some(f.float()?),
            b"TNAM" => f.links(&mut self.tracks)?,
            _ => return f.unknown(),
        }
        Ok(())
    }
}

/// xEdit wbDefinitionsTES5.pas, MUST. A palette links other tracks; a silent track has a duration.
#[derive(Debug, Default)]
pub struct MusicTrack {
    pub kind: Option<u32>,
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

#[derive(Debug, PartialEq)]
pub struct MusicLoop {
    pub begins: f32,
    pub ends: f32,
    pub count: u32,
}

impl MusicTrack {
    pub(super) fn field(&mut self, f: &Field<'_>) -> Result<()> {
        match &f.tag {
            b"CNAM" => self.kind = Some(f.uint()?),
            b"FLTV" => self.duration_seconds = Some(f.float()?),
            b"DNAM" => self.fade_out_seconds = Some(f.float()?),
            b"ANAM" => self.file = Some(f.text()?),
            b"BNAM" => self.finale = Some(f.text()?),
            b"LNAM" => {
                let bytes = f.fixed::<12>()?;
                self.loop_data = Some(MusicLoop {
                    begins: f32::from_le_bytes(bytes[..4].try_into().unwrap()),
                    ends: f32::from_le_bytes(bytes[4..8].try_into().unwrap()),
                    count: u32::from_le_bytes(bytes[8..].try_into().unwrap()),
                });
            }
            b"FNAM" => self
                .cue_points
                .extend(f.entries()?.iter().copied().map(f32::from_le_bytes)),
            b"SNAM" => f.links(&mut self.palette)?,
            b"CITC" => self.condition_count = Some(f.uint()?),
            b"CTDA" | b"CIS1" | b"CIS2" => self.conditions.push(f.raw()),
            _ => return f.unknown(),
        }
        Ok(())
    }
}
