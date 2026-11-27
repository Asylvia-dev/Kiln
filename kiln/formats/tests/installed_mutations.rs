use kiln_formats::{bsa::Archives, dds, esm, hkx, navmesh::Navmesh, nif};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::io::Write;
use std::path::PathBuf;

// Measure only the synchronous reader call on this test thread, excluding archive I/O,
// the original buffer, and construction of its mutation. Stop before forwarding an
// oversized request to the system allocator (a Rust allocation failure can abort).
thread_local! {
    static METER: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) }; // limit, live, peak
}

fn account(old: usize, new: usize) {
    METER.with(|meter| {
        let (limit, live, peak) = meter.get();
        if limit == 0 { return; }
        let live = live.saturating_sub(old).saturating_add(new);
        if live > limit {
            meter.set((0, 0, 0));
            let _ = writeln!(std::io::stderr(), "format reader requested {live} live bytes, limit {limit}");
            std::process::exit(1);
        }
        meter.set((limit, live, peak.max(live)));
    });
}

struct Counted;
#[global_allocator]
static ALLOCATOR: Counted = Counted;

// SAFETY: all requests and pointers go unchanged to the matching System operation.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        account(0, layout.size());
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        account(layout.size(), 0);
        unsafe { System.dealloc(p, layout) }
    }
    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new: usize) -> *mut u8 {
        account(layout.size(), new);
        unsafe { System.realloc(p, layout, new) }
    }
}

#[derive(Clone, Copy, Debug)]
enum Reader { Mesh, Texture, Clip, Skeleton, Nav(u32) }

impl Reader {
    fn read(self, bytes: &[u8], limit: usize) -> (bool, usize) {
        METER.with(|m| m.set((limit, 0, 0)));
        let ok = match self {
            Self::Mesh => {
                let ok = nif::parse(bytes).is_ok();
                let _ = nif::parse_effect(bytes);
                let _ = nif::furniture_slots(bytes);
                let _ = nif::ragdoll(bytes);
                let _ = nif::attachment(bytes);
                let _ = nif::skeleton(bytes);
                ok
            }
            Self::Texture => dds::parse(bytes).is_some(),
            Self::Clip => hkx::animation(bytes).is_ok(),
            Self::Skeleton => hkx::skeleton(bytes).is_ok(),
            Self::Nav(id) => Navmesh::read(id, bytes).is_ok(),
        };
        (ok, METER.with(|m| m.replace((0, 0, 0)).2))
    }
}

struct Sample(u64);

impl Sample {
    fn index(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.0 >> 32) as usize) % n
    }

    fn archive(&mut self, archives: &Archives, file: &str, extension: &str, reader: Reader) {
        let archive = archives.list.iter().find(|b| b.path.ends_with(file)).unwrap();
        let mut names: Vec<_> = archive.names().filter(|n| n.ends_with(extension)).collect();
        names.sort_unstable();
        for _ in 0..4 {
            let i = self.index(names.len());
            let name = names.swap_remove(i);
            self.exercise(reader, name, archive.read(name).unwrap().unwrap());
        }
    }

    fn exercise(&mut self, reader: Reader, name: &str, mut bytes: Vec<u8>) {
        eprintln!("checking {reader:?} {name} ({} bytes)", bytes.len());
        let (ok, original_peak) = reader.read(&bytes, 256 << 20);
        assert!(ok, "unmodified {name} must exercise a successful decode");
        // A four-byte NIF child ref can expand to a traversal entry with two
        // transforms, plus Vec growth. Allow 64x and fixed container overhead.
        // Compressed HKX clips also need room for their actual expanded poses.
        let expansion = 64.max(2 * original_peak.div_ceil(bytes.len()));
        let read = |b: &[u8]| reader.read(b, 16384 + expansion * b.len());
        for end in [0, 1, bytes.len() / 2, bytes.len() - 1, self.index(bytes.len())] {
            read(&bytes[..end]);
        }
        for i in 0..32 {
            let span = if i < 16 { bytes.len().min(256) } else { bytes.len() };
            let at = self.index(span);
            let mask = 1 << self.index(8);
            bytes[at] ^= mask;
            read(&bytes);
            bytes[at] ^= mask;
        }
    }
}

#[test]
#[ignore = "reads the player's Skyrim SE archives and Skyrim.esm"]
fn installed_reader_mutations() {
    let data = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let archives = Archives::open_data_dir(&data).unwrap();
    let mut sample = Sample(0x6b69_6c6e);
    for (file, extension, reader) in [
        ("Skyrim - Meshes0.bsa", ".nif", Reader::Mesh),
        ("Skyrim - Textures1.bsa", ".dds", Reader::Texture),
    ] {
        sample.archive(&archives, file, extension, reader);
    }
    let skeleton = r"meshes\actors\character\character assets\skeleton.hkx";
    sample.exercise(Reader::Skeleton, skeleton, archives.read(skeleton).unwrap().unwrap());
    let clips = ["1hm_idle", "1hm_attackright", "1hm_attackleft", "1hm_blockidle"];
    let selected = clips[sample.index(clips.len())];
    let clip = format!(r"meshes\actors\character\animations\{selected}.hkx");
    sample.exercise(Reader::Clip, &clip, archives.read(&clip).unwrap().unwrap());

    let plugin = esm::Plugin::open(&data.join("Skyrim.esm")).unwrap();
    let mut records = Vec::new();
    plugin.walk(0, plugin.data.len(), &mut |item| {
        if let esm::Item::Record(h) = item {
            if h.tag == *b"NAVM" && h.flags & (esm::REC_DELETED | esm::REC_IGNORED) == 0 {
                records.push(*h);
            }
        }
        true
    }).unwrap();
    for _ in 0..4 {
        let i = sample.index(records.len());
        let h = records.swap_remove(i);
        let record = plugin.record_data(&h).unwrap();
        let (_, nvnm) = esm::subrecords(&record).into_iter().find(|(t, _)| t == b"NVNM").unwrap();
        sample.exercise(Reader::Nav(h.form), &format!("NAVM {:08x}", h.form), nvnm.to_vec());
    }

    // Extend the original deterministic sequence after drawing its meshes, clips and NAVMs.
    sample.archive(&archives, "Skyrim - Meshes1.bsa", ".nif", Reader::Mesh);
    for name in clips.iter().copied().filter(|name| *name != selected).take(2) {
        let path = format!(r"meshes\actors\character\animations\{name}.hkx");
        sample.exercise(Reader::Clip, &path, archives.read(&path).unwrap().unwrap());
    }
}
