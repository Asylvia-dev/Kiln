//! Skyrim SE's little-endian 64-bit Havok packfiles. Object pointers are relocated
//! through the data section's fixups. Pose transforms remain parent-local, in game units.
use crate::bin::Cur;
use std::collections::HashMap;

mod spline;
type R<T> = Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, Debug)]
pub struct Transform {
    pub translation: [f32; 3],
    /// Quaternion in XYZW order.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

impl Default for Transform {
    fn default() -> Self {
        Self { translation: [0.; 3], rotation: [0., 0., 0., 1.], scale: [1.; 3] }
    }
}

pub struct Skeleton {
    pub names: Vec<String>,
    pub parents: Vec<Option<usize>>,
    pub reference: Vec<Transform>,
}

pub struct Animation {
    pub duration: f32,
    /// Track number to skeleton bone number, materialized even for an implicit binding.
    pub bone_indices: Vec<usize>,
    /// Native sample frames, each in binding track order.
    pub frames: Vec<Vec<Transform>>,
    pub events: Vec<(f32, String)>,
}

fn word(bytes: &[u8], at: usize) -> R<usize> {
    Ok(Cur::at(bytes, at).u32()? as usize)
}

fn scalar(bytes: &[u8], at: usize) -> R<f32> {
    let value = Cur::at(bytes, at).f32()?;
    if !value.is_finite() {
        return Err("non-finite HKX value".into());
    }
    Ok(value)
}

fn floats<const N: usize>(bytes: &[u8], at: usize) -> R<[f32; N]> {
    let mut result = [0.; N];
    for (i, v) in result.iter_mut().enumerate() {
        *v = scalar(bytes, at + 4 * i)?;
    }
    Ok(result)
}

fn string(bytes: &[u8], at: usize) -> R<&str> {
    let tail = bytes.get(at..).ok_or("HKX string offset out of bounds")?;
    let end = tail.iter().position(|b| *b == 0).ok_or("unterminated HKX string")?;
    Ok(std::str::from_utf8(&tail[..end])?)
}

struct Pack<'a> {
    data: &'a [u8],
    pointers: HashMap<usize, usize>,
    objects: HashMap<&'a str, usize>,
}

impl<'a> Pack<'a> {
    fn open(bytes: &'a [u8]) -> R<Self> {
        if bytes.get(..8) != Some(&[0x57, 0xe0, 0xe0, 0x57, 0x10, 0xc0, 0xc0, 0x10])
            || word(bytes, 12)? != 8
            || bytes.get(16..18) != Some(&[8, 1])
        {
            return Err("expected a 64-bit Skyrim SE HKX packfile".into());
        }
        let count = word(bytes, 20)?;
        let table = Cur::at(bytes, 64).entries(count, 48)?;
        let mut sections = Vec::new();
        let mut payload = None;
        for header in table.chunks_exact(48) {
            let start = word(header, 20)?;
            let end = word(header, 44)?;
            let section = Cur::at(bytes, start).entries(end, 1)?;
            let cuts = [24, 28, 32, 36, 40, 44]
                .map(|at| u32::from_le_bytes(header[at..at + 4].try_into().unwrap()) as usize);
            if cuts.windows(2).any(|pair| pair[0] > pair[1]) {
                return Err("overlapping HKX section tables".into());
            }
            if string(header, 0)? == "__data__" {
                payload = Some((section, cuts));
            }
            sections.push(&section[..cuts[0]]);
        }
        let (section, cuts) = payload.ok_or("missing HKX data section")?;
        let data = &section[..cuts[0]];
        let mut pointers = HashMap::new();
        for record in section[cuts[0]..cuts[1]].chunks_exact(8) {
            let field = word(record, 0)?;
            if field == u32::MAX as usize {
                continue;
            }
            let dest = word(record, 4)?;
            if data.get(field..).is_none_or(|tail| tail.len() < 8) || dest > data.len() {
                return Err("invalid HKX pointer fixup".into());
            }
            pointers.insert(field, dest);
        }
        let mut objects = HashMap::new();
        for record in section[cuts[2]..cuts[3]].chunks_exact(12) {
            let object = word(record, 0)?;
            if object == u32::MAX as usize {
                continue;
            }
            let names = sections.get(word(record, 4)?).ok_or("invalid HKX class section")?;
            if object >= data.len() {
                return Err("invalid HKX object offset".into());
            }
            objects.entry(string(names, word(record, 8)?)?).or_insert(object);
        }
        Ok(Self { data, pointers, objects })
    }

    fn object(&self, name: &str) -> R<usize> {
        self.objects.get(name).copied().ok_or_else(|| format!("missing HKX class {name}").into())
    }
    fn pointer(&self, at: usize) -> R<usize> {
        self.pointers.get(&at).copied().ok_or_else(|| format!("missing HKX pointer at {at:#x}").into())
    }
    fn array(&self, field: usize, stride: usize) -> R<std::ops::Range<usize>> {
        let count = word(self.data, field + 8)?;
        if count == 0 {
            return Ok(0..0);
        }
        let at = self.pointer(field)?;
        let mut c = Cur::at(self.data, at);
        c.entries(count, stride)?;
        Ok(at..c.p)
    }
    // Distinct offsets can address overlapping string suffixes. Charge the length
    // of every owned copy; the bone and event array counts are bounded separately.
    fn text_budget(&self) -> usize { self.data.len().saturating_mul(8) }

    fn text(&self, field: usize, remaining: &mut usize) -> R<String> {
        let value = string(self.data, self.pointer(field)?)?;
        *remaining = remaining.checked_sub(value.len()).ok_or("HKX copied strings exceed data-section budget")?;
        Ok(value.to_owned())
    }
}

/// Read the native parent hierarchy and reference pose in the asset's original units.
pub fn skeleton(bytes: &[u8]) -> Result<Skeleton, String> {
    Pack::open(bytes).and_then(|p| read_skeleton(&p)).map_err(|e| e.to_string())
}

fn read_skeleton(p: &Pack) -> R<Skeleton> {
    let base = p.object("hkaSkeleton")?;
    let bones = p.array(base + 40, 16)?;
    let parent_range = p.array(base + 24, 2)?;
    let poses = p.array(base + 56, 48)?;
    let count = bones.len() / 16;
    if count == 0 || parent_range.len() / 2 != count || poses.len() / 48 != count {
        return Err("skeleton arrays differ in length".into());
    }
    let mut text_bytes = p.text_budget();
    let mut skeleton = Skeleton { names: Vec::new(), parents: Vec::new(), reference: Vec::new() };
    for i in 0..count {
        skeleton.names.push(p.text(bones.start + 16 * i, &mut text_bytes)?);
        let parent = Cur::at(p.data, parent_range.start + 2 * i).i16()?;
        if parent < -1 || parent as i32 >= i as i32 {
            return Err("invalid HKX skeleton hierarchy".into());
        }
        skeleton.parents.push((parent >= 0).then_some(parent as usize));
        let at = poses.start + 48 * i;
        skeleton.reference.push(Transform {
            translation: floats(p.data, at)?,
            rotation: floats(p.data, at + 16)?,
            scale: floats(p.data, at + 32)?,
        });
    }
    Ok(skeleton)
}

/// Sample one normal (absolute local pose) spline clip at its native frame rate.
pub fn animation(bytes: &[u8]) -> Result<Animation, String> {
    Pack::open(bytes).and_then(|p| read_animation(&p)).map_err(|e| e.to_string())
}

fn read_animation(p: &Pack) -> R<Animation> {
    let base = p.object("hkaSplineCompressedAnimation")?;
    let binding = p.object("hkaAnimationBinding")?;
    let tracks = word(p.data, base + 24)?;
    let nframes = word(p.data, base + 56)?;
    let blocks = word(p.data, base + 60)?;
    let max_frames = word(p.data, base + 64)?;
    let mask_size = word(p.data, base + 68)?;
    let duration = scalar(p.data, base + 20)?;
    if tracks == 0
        || nframes == 0
        || tracks.saturating_mul(nframes) > 2_000_000
        || max_frames == 0
        || max_frames > 256
        || blocks == 0
        || duration < 0.
    {
        return Err("invalid HKX animation dimensions".into());
    }
    let step = max_frames.saturating_sub(1).max(1);
    if blocks != (nframes.saturating_sub(1)).div_ceil(step).max(1) || (max_frames == 1 && nframes > 1) {
        return Err("inconsistent HKX animation blocks".into());
    }
    if p.data.get(binding + 64) != Some(&0) {
        return Err("unsupported additive HKX animation binding".into());
    }
    let packed = &p.data[p.array(base + 152, 1)?];
    let offsets = p.array(base + 88, 4)?;
    if offsets.len() / 4 != blocks {
        return Err("missing HKX spline block offsets".into());
    }
    let mut ends = offsets.step_by(4).map(|at| word(p.data, at)).collect::<R<Vec<_>>>()?;
    ends.push(packed.len());
    // Each block must physically contain its four mask bytes per track, even for
    // constant channels. Prove that before expanding the shared keys into poses.
    for range in ends.windows(2) {
        let block = packed.get(range[0]..range[1]).ok_or("invalid HKX spline block offsets")?;
        if mask_size < tracks * 4 || mask_size > block.len() {
            return Err("invalid HKX spline mask length".into());
        }
    }
    let indices = p.array(binding + 32, 2)?;
    let bone_indices = if indices.is_empty() {
        (0..tracks).collect()
    } else {
        if indices.len() != tracks * 2 {
            return Err("HKX binding length differs from track count".into());
        }
        indices
            .step_by(2)
            .map(|at| {
                let bone = Cur::at(p.data, at).i16()?;
                usize::try_from(bone).map_err(Into::into)
            })
            .collect::<R<Vec<_>>>()?
    };
    let mut events = Vec::new();
    let mut event_bytes = p.data.len();
    let mut text_bytes = p.text_budget();
    for track in p.array(base + 40, 24)?.step_by(24) {
        let records = p.array(track + 8, 16)?;
        event_bytes = event_bytes.checked_sub(records.len()).ok_or("HKX event arrays exceed data section")?;
        for event in records.step_by(16) {
            events.push((scalar(p.data, event)?, p.text(event + 8, &mut text_bytes)?));
        }
    }
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut frames = vec![vec![Transform::default(); tracks]; nframes];
    for (block, range) in ends.windows(2).enumerate() {
        let bytes = packed.get(range[0]..range[1]).ok_or("invalid HKX spline block offsets")?;
        let first = block * step;
        let end = (first + max_frames).min(nframes);
        spline::decode(bytes, mask_size, &mut frames[first..end], block != 0)?;
    }
    Ok(Animation { duration, bone_indices, frames, events })
}
