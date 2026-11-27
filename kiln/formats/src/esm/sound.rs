//! Skyrim SE sound records in the active load order. All links are session-global FormIDs.
//! A scalar link is absent (None), explicitly null (Some(0)), or a resolved ID.
//! Layouts follow the named records in [xEdit's TES5 definitions](https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas).
use super::{merged_records::checked_subrecords, EsmError, MergedIndex, MergedRecord, REC_DELETED};
use crate::bin::latin1;

mod descriptor;
pub use descriptor::*;
mod music;
pub use music::*;
mod space;
pub use space::*;

type Result<T> = std::result::Result<T, EsmError>;

/// An opaque subrecord, including the tag for condition string parameters.
#[derive(Debug, PartialEq)]
pub struct RawField {
    pub tag: [u8; 4],
    pub bytes: Vec<u8>,
}

/// A well-framed field retained alongside the typed record, in encounter order.
#[derive(Debug, PartialEq)]
pub enum FieldIssue {
    Unknown(RawField),
    /// The typed value comes from the first occurrence. This holds the later occurrence.
    RepeatedScalar(RawField),
}

#[derive(Debug)]
pub enum SoundData {
    Descriptor(Descriptor),
    Marker(Marker),
    Output(OutputModel),
    Category(Category),
    Music(MusicType),
    Track(MusicTrack),
    Space(AcousticSpace),
    Reverb(Reverb),
    Region(RegionAudio),
    Cell(CellAudio),
    /// Worldspace music from ZNAM (xEdit wbDefinitionsTES5.pas, WRLD).
    World {
        music: Option<u32>,
    },
}

#[derive(Debug)]
pub struct SoundRecord {
    pub editor_id: Option<String>,
    pub data: SoundData,
    pub issues: Vec<FieldIssue>,
}

impl SoundRecord {
    /// Read one winning live record. The entire subrecord stream must be well framed.
    pub fn read(index: &MergedIndex, id: u32) -> Result<Self> {
        let record = index
            .get(id)
            .filter(|r| r.header.flags & REC_DELETED == 0)
            .ok_or_else(|| EsmError(format!("missing live sound record {id:08X}")))?;
        let mut data = match &record.header.tag {
            b"CELL" => SoundData::Cell(CellAudio::default()),
            b"WRLD" => SoundData::World { music: None },
            b"ASPC" => SoundData::Space(AcousticSpace::default()),
            b"REVB" => SoundData::Reverb(Reverb::default()),
            b"REGN" => SoundData::Region(RegionAudio::default()),
            b"MUSC" => SoundData::Music(MusicType::default()),
            b"MUST" => SoundData::Track(MusicTrack::default()),
            b"SNDR" => SoundData::Descriptor(Descriptor::default()),
            b"SOUN" => SoundData::Marker(Marker::default()),
            b"SOPM" => SoundData::Output(OutputModel::default()),
            b"SNCT" => SoundData::Category(Category::default()),
            tag => return Err(EsmError(format!("unsupported sound record {}", latin1(tag)))),
        };
        let mut in_sound_entry = false;
        let mut editor_id = None;
        let mut issues = Vec::new();
        let payload = index.data(record)?;
        for (tag, bytes) in checked_subrecords(&payload)? {
            let mut f = Field {
                tag,
                bytes,
                index,
                record,
                issues: &mut issues,
            };
            if tag == *b"EDID" {
                f.set(&mut editor_id, Field::text)?;
                continue;
            }
            let result = match &mut data {
                SoundData::Cell(v) => v.field(&mut f),
                SoundData::World { music } => {
                    if &tag == b"ZNAM" {
                        f.set(music, Field::link)?;
                    }
                    Ok(())
                }
                SoundData::Space(v) => v.field(&mut f),
                SoundData::Reverb(v) => v.field(&mut f),
                SoundData::Region(v) => v.field(&mut f, &mut in_sound_entry),
                SoundData::Music(v) => v.field(&mut f),
                SoundData::Track(v) => v.field(&mut f),
                SoundData::Descriptor(v) => v.field(&mut f),
                SoundData::Marker(v) => v.field(&mut f),
                SoundData::Output(v) => v.field(&mut f),
                SoundData::Category(v) => v.field(&mut f),
            };
            result.map_err(|e| EsmError(format!("{} {id:08X} {}: {e}", latin1(&record.header.tag), latin1(&tag))))?;
        }
        Ok(Self {
            editor_id,
            data,
            issues,
        })
    }
}

struct Field<'a> {
    tag: [u8; 4],
    bytes: &'a [u8],
    index: &'a MergedIndex,
    record: &'a MergedRecord,
    issues: &'a mut Vec<FieldIssue>,
}

impl Field<'_> {
    fn fixed<const N: usize>(&self) -> Result<&[u8; N]> {
        self.bytes
            .try_into()
            .map_err(|_| EsmError(format!("expected {N} bytes, got {}", self.bytes.len())))
    }
    fn word(&self) -> Result<u16> {
        Ok(u16::from_le_bytes(*self.fixed()?))
    }
    fn uint(&self) -> Result<u32> {
        Ok(u32::from_le_bytes(*self.fixed()?))
    }
    fn link(&self) -> Result<u32> {
        self.index.link(self.record, self.uint()?)
    }
    fn entries<const N: usize>(&self) -> Result<&[[u8; N]]> {
        let (entries, tail) = self.bytes.as_chunks::<N>();
        if tail.is_empty() {
            Ok(entries)
        } else {
            Err(EsmError(format!("partial {N}-byte entry")))
        }
    }
    fn links(&self, ids: &mut Vec<u32>) -> Result<()> {
        for &raw in self.entries()? {
            ids.push(self.index.link(self.record, u32::from_le_bytes(raw))?);
        }
        Ok(())
    }
    fn float(&self) -> Result<f32> {
        Ok(f32::from_le_bytes(*self.fixed()?))
    }
    fn text(&self) -> Result<String> {
        let s = self
            .bytes
            .strip_suffix(&[0])
            .ok_or_else(|| EsmError("unterminated string".into()))?;
        if s.contains(&0) {
            return Err(EsmError("embedded NUL in string".into()));
        }
        Ok(latin1(s))
    }
    fn raw(&self) -> RawField {
        RawField {
            tag: self.tag,
            bytes: self.bytes.to_vec(),
        }
    }
    fn unknown(&mut self) {
        self.issues.push(FieldIssue::Unknown(self.raw()));
    }
    fn repeated(&mut self, already_present: bool) -> bool {
        if already_present {
            self.issues.push(FieldIssue::RepeatedScalar(self.raw()));
        }
        already_present
    }
    fn set<T>(&mut self, slot: &mut Option<T>, read: impl FnOnce(&Self) -> Result<T>) -> Result<()> {
        if !self.repeated(slot.is_some()) {
            *slot = Some(read(self)?);
        }
        Ok(())
    }
}

/// Base directory for descriptor/marker names and music track names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AudioDirectory {
    Sound,
    Music,
}

impl AudioDirectory {
    /// Resolve the authored name through the active loose-file and archive view.
    /// Skyrim commonly ships an XWM at the same stem as an authored WAV.
    pub fn find_file(self, assets: &crate::bsa::Assets, authored: &str) -> std::io::Result<Option<String>> {
        let normalized = crate::norm_path(authored);
        // The installed Falmer death descriptor retains the editor's absolute build path.
        // Only the part relative to its Data directory can be an asset name.
        let path = if normalized.as_bytes().get(1..3) == Some(b":\\") {
            let tail = normalized
                .rsplit_once("\\data\\")
                .map(|(_, tail)| tail)
                .unwrap_or(&normalized);
            if tail.split('\\').any(|part| part == ".." || part.contains(':')) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "invalid editor asset path",
                ));
            }
            tail
        } else {
            normalized.strip_prefix("data\\").unwrap_or(&normalized)
        };
        if path.is_empty() || path.ends_with('\\') {
            return Ok(None);
        }
        let dir = match self {
            Self::Sound => "sound\\",
            Self::Music => "music\\",
        };
        let mut paths = vec![path.to_owned()];
        if !path.starts_with(dir) {
            paths.push(format!("{dir}{path}"));
        }
        let compressed: Vec<_> = paths
            .iter()
            .filter_map(|p| p.strip_suffix(".wav"))
            .map(|stem| format!("{stem}.xwm"))
            .collect();
        for candidate in paths.into_iter().chain(compressed) {
            if assets.contains(&candidate)? {
                return Ok(Some(candidate));
            }
        }
        Ok(None)
    }
}
