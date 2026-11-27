use kiln_formats::bsa::{Archives, AssetSource, Assets, Bsa};
use kiln_formats::loadorder::LoadOrder;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "kiln-assets-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("Data")).unwrap();
        Self(path)
    }

    fn data(&self) -> PathBuf {
        self.0.join("Data")
    }

    fn plugin(&self, name: &str) {
        let mut record = b"TES4".to_vec();
        record.extend(18u32.to_le_bytes());
        record.resize(24, 0);
        record.extend(b"HEDR\x0c\0");
        record.extend(1.71f32.to_le_bytes());
        record.extend([0; 8]);
        fs::write(self.data().join(name), record).unwrap();
    }

    fn assets(&self, plugins: &str) -> Assets {
        let profile = self.0.join("plugins.txt");
        fs::write(&profile, plugins).unwrap();
        let order = LoadOrder::from_profile(&self.data(), Some(&profile)).unwrap();
        Archives::from_load_order(&order).unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

// Single synthetic entry. Offsets and name lengths follow the v104/v105 disk layout.
fn archive(version: u32, flags: u32, body: &[u8]) -> Vec<u8> {
    let folder = b"meshes\0";
    let name = b"test.nif\0";
    let first_block: u32 = if version == 105 { 60 } else { 52 };
    let data_at = first_block + 1 + folder.len() as u32 + 16 + name.len() as u32;
    let mut b = b"BSA\0".to_vec();
    for word in [version, 36, flags, 1, 1, folder.len() as u32, name.len() as u32, 0] {
        b.extend(word.to_le_bytes());
    }
    b.extend([0; 8]); // folder hash
    b.extend(1u32.to_le_bytes());
    let folder_offset = first_block + name.len() as u32;
    if version == 105 {
        b.extend([0; 4]);
        b.extend(u64::from(folder_offset).to_le_bytes());
    } else {
        b.extend(folder_offset.to_le_bytes());
    }
    b.push(folder.len() as u8);
    b.extend(folder);
    b.extend([0; 8]); // file hash
    b.extend((body.len() as u32).to_le_bytes());
    b.extend(data_at.to_le_bytes());
    b.extend(name);
    b.extend(body);
    b
}

const KEY: &str = "MESHES/Test.Nif";

#[test]
fn active_plugin_order_overrides_named_defaults_then_loose_data_wins() {
    let f = Fixture::new();
    for name in ["Skyrim.esm", "Zulu.esp", "Alpha.esp", "Disabled.esp"] {
        f.plugin(name);
    }
    for (name, value) in [
        ("Skyrim - Misc.bsa", "misc"),
        ("Skyrim - Interface.bsa", "interface"),
        ("Skyrim - Patch.bsa", "patch"),
        ("Skyrim - Unlisted.bsa", "orphan"),
        ("zULu.BSA", "zulu"),
        ("Alpha.bsa", "alpha"),
        ("Alpha - Textures.bsa", "alpha textures"),
    ] {
        fs::write(f.data().join(name), archive(105, 3, value.as_bytes())).unwrap();
    }
    // A disabled archive is invisible even if its contents would fail to index.
    fs::write(f.data().join("Disabled.bsa"), b"garbage").unwrap();
    let read = |assets: &Assets| assets.read(KEY).unwrap().unwrap();
    assert_eq!(read(&f.assets("Disabled.esp")), b"patch");
    assert_eq!(read(&f.assets("*Alpha.esp\n*Zulu.esp")), b"zulu");
    let active = f.assets("*Zulu.esp\n*Alpha.esp");
    assert!(active.contains(KEY).unwrap());
    assert_eq!(read(&active), b"alpha textures");
    for path in ["/MESHES/Test.Nif", " //meshes/test.nif ", "meshes//test.nif", "/rooted", r"\\server\share", ""] {
        assert_eq!(active.read(path).unwrap(), active.archives.read(path).unwrap(), "{path}");
        assert_eq!(active.contains(path).unwrap(), active.archives.contains(path), "{path}");
    }
    assert!(matches!(active.source(KEY).unwrap(), Some(AssetSource::Archive(b)) if b.path.ends_with("Alpha - Textures.bsa")));
    let loose = f.data().join("mEsHeS");
    fs::create_dir(&loose).unwrap();
    fs::write(loose.join("TeSt.NiF"), b"loose").unwrap();
    fs::write(loose.join("LooseOnly.nif"), b"extra").unwrap();
    assert_eq!(read(&active), b"alpha textures"); // New loose names appear at the next open.
    let active = f.assets("*Zulu.esp\n*Alpha.esp");
    assert!(matches!(active.source(KEY).unwrap(), Some(AssetSource::Loose(p)) if p == loose.join("TeSt.NiF").canonicalize().unwrap()));
    assert!(active.contains("meshes/looseonly.nif").unwrap());
    assert!(!active.contains("meshes/missing.nif").unwrap());
    assert_eq!(active.read("meshes\\test.nif").unwrap().unwrap(), b"loose");
    for path in ["/MESHES/Test.Nif", "meshes//test.nif", "./meshes/../meshes/test.nif"] {
        assert_eq!(active.read(path).unwrap().unwrap(), b"loose");
        assert!(active.contains(path).unwrap());
    }
    assert!(active.read("meshes/missing.nif").unwrap().is_none());
    for path in [
        "../plugins.txt",
        "meshes/../../plugins.txt",
        "C:escape.txt",
        "textures/a:b",
        "NUL",
        "CON.txt",
    ] {
        assert!(active.read(path).is_err(), "{path}");
        assert!(active.contains(path).is_err(), "{path}");
    }
    #[cfg(unix)]
    {
        // Replace an indexed file after discovery. Reads must still check containment.
        fs::remove_file(loose.join("LooseOnly.nif")).unwrap();
        std::os::unix::fs::symlink(f.0.join("plugins.txt"), loose.join("LooseOnly.nif")).unwrap();
        assert!(active.read("meshes/looseonly.nif").is_err());
    }
}

#[test]
fn absent_list_retains_only_distinct_listed_active_names() {
    let f = Fixture::new();
    f.plugin("Skyrim.esm");
    fs::write(f.0.join("Skyrim.ccc"), "Missing.esl").unwrap();
    let list = f.0.join("plugins.txt");
    fs::write(&list, "*missing.ESL\nDisabled.esp\n*Gone.esp\n*MISSING.esl\n*Skyrim.esm").unwrap();
    let order = LoadOrder::from_profile(&f.data(), Some(&list)).unwrap();
    assert_eq!(order.absent_plugins(), ["missing.ESL", "Gone.esp"]);
}

#[test]
fn uninstalled_creation_club_catalog_entries_do_not_warn() {
    let f = Fixture::new();
    f.plugin("Skyrim.esm");
    fs::write(f.0.join("Skyrim.ccc"), "Unowned.esl\nAlsoUnowned.esm").unwrap();
    let order = LoadOrder::from_profile(&f.data(), None).unwrap();
    assert!(order.absent_plugins().is_empty());
}

#[test]
fn unreadable_active_archives_report_issues_without_hiding_valid_archives() {
    let f = Fixture::new();
    for name in ["Skyrim.esm", "Later.esp"] {
        f.plugin(name);
    }
    fs::write(f.data().join("Skyrim - Misc.bsa"), archive(105, 3, b"default")).unwrap();
    fs::write(f.data().join("Skyrim - Patch.bsa"), b"bad").unwrap();
    fs::write(f.data().join("Later.bsa"), archive(105, 3, b"later")).unwrap();
    fs::write(f.data().join("Later - Textures.bsa"), b"bad").unwrap();

    let assets = f.assets("*Later.esp");
    assert_eq!(assets.issues.len(), 2);
    for (issue, name) in assets.issues.iter().zip(["Skyrim - Patch.bsa", "Later - Textures.bsa"]) {
        let reason = issue.strip_prefix(name).unwrap().strip_prefix(": ").unwrap();
        assert!(!reason.is_empty());
    }
    assert_eq!(assets.archives.list.len(), 2);
    assert_eq!(assets.read(KEY).unwrap().unwrap(), b"later");
}

#[cfg(windows)]
#[test]
fn locked_loose_folder_is_reported_and_other_sources_stay_readable() {
    use std::os::windows::fs::OpenOptionsExt;

    let f = Fixture::new();
    f.plugin("Skyrim.esm");
    fs::write(f.data().join("Skyrim - Misc.bsa"), archive(105, 3, b"archive")).unwrap();
    let locked = f.data().join("meshes");
    fs::create_dir(&locked).unwrap();
    fs::write(locked.join("test.nif"), b"unavailable").unwrap();
    let sibling = f.data().join("textures");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("other.dds"), b"loose").unwrap();
    // FILE_FLAG_BACKUP_SEMANTICS opens the directory itself. Deny sharing until the test ends.
    let _lock = fs::OpenOptions::new().read(true).share_mode(0).custom_flags(0x02000000).open(&locked).unwrap();
    assert!(fs::read_dir(&locked).is_err());

    let assets = f.assets("");
    assert!(assets.issues.iter().any(|issue| issue.contains("meshes: ")), "{:?}", assets.issues);
    assert_eq!(assets.read(KEY).unwrap().unwrap(), b"archive");
    assert_eq!(assets.read("textures/other.dds").unwrap().unwrap(), b"loose");
}

#[test]
fn invalid_index_counts_offsets_and_sizes_are_rejected_before_payload_reads() {
    let f = Fixture::new();
    let path = f.data().join("bad.bsa");
    let valid = archive(105, 3, b"data");
    for (at, value) in [
        (8, 0),
        (16, u32::MAX),
        (20, u32::MAX),
        (28, u32::MAX),
        (44, 2),
        (76, 1 << 28),
        (80, 0),
    ] {
        let mut bytes = valid.clone();
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        fs::write(&path, bytes).unwrap();
        assert!(Bsa::open(&path).is_err(), "offset {at}");
    }
    let mut no_terminator = valid;
    let name_end = no_terminator.len() - b"data".len() - 1;
    no_terminator[name_end] = b'!';
    fs::write(&path, no_terminator).unwrap();
    assert!(Bsa::open(&path).is_err());
}

#[test]
fn folder_offsets_allow_gaps_and_packed_archives_can_have_stale_hints() {
    let f = Fixture::new();
    let path = f.data().join("layout.bsa");
    for version in [104, 105] {
        let first_block = if version == 105 { 60 } else { 52 };
        let offset_at = if version == 105 { 52 } else { 48 };
        let original = archive(version, 3, b"data");
        let gap = b"unused";
        let mut spaced = original.clone();
        for at in [offset_at, first_block + 20] {
            let old = u32::from_le_bytes(spaced[at..at + 4].try_into().unwrap());
            spaced[at..at + 4].copy_from_slice(&(old + gap.len() as u32).to_le_bytes());
        }
        spaced.splice(first_block..first_block, gap.iter().copied());
        fs::write(&path, spaced).unwrap();
        let archives = Archives::open_data_dir(&f.data()).unwrap();
        assert_eq!(archives.read(KEY).unwrap().unwrap(), b"data");
        drop(archives);

        for (at, value) in [(24, u32::MAX), (offset_at, 0)] {
            let mut packed = original.clone();
            packed[at..at + 4].copy_from_slice(&value.to_le_bytes());
            fs::write(&path, packed).unwrap();
            assert_eq!(Bsa::open(&path).unwrap().read(KEY).unwrap().unwrap(), b"data");
        }
    }
}

#[test]
fn embedded_name_is_skipped_within_entry_bounds() {
    let f = Fixture::new();
    let path = f.data().join("embedded.bsa");
    for (body, expected) in [
        (b"\x04namevalue".as_slice(), Some(b"value".as_slice())),
        (b"\xffshort", None),
    ] {
        fs::write(&path, archive(105, 0x103, body)).unwrap();
        let result = Bsa::open(&path).unwrap().read(KEY);
        match expected {
            Some(bytes) => assert_eq!(result.unwrap().unwrap(), bytes),
            None => assert!(result.is_err()),
        }
    }
}

#[test]
fn spare_bytes_after_declared_file_names_are_ignored() {
    let f = Fixture::new();
    let path = f.data().join("padded.bsa");
    let mut bytes = archive(105, 3, b"data");
    let padding = 9;
    for at in [28, 52, 80] {
        // file name table length, biased folder offset, payload offset
        let value = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) + padding;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    let at = bytes.len() - 4;
    for fill in [0, 0x7f] {
        let mut padded = bytes.clone();
        padded.splice(at..at, [fill; 9]);
        fs::write(&path, padded).unwrap();
        assert_eq!(Bsa::open(&path).unwrap().read(KEY).unwrap().unwrap(), b"data");
    }
}

fn read_body(path: &Path, version: u32, bytes: &[u8]) -> std::io::Result<Option<Vec<u8>>> {
    fs::write(path, archive(version, 7, bytes))?;
    Bsa::open(path)?.read(KEY)
}

#[test]
fn both_codecs_require_the_declared_output_length_and_a_bounded_size() {
    let f = Fixture::new();
    let path = f.data().join("compressed.bsa");
    let clear = vec![b'*'; 32 << 10];
    for version in [104, 105] {
        let payload = if version == 104 {
            miniz_oxide::deflate::compress_to_vec_zlib(&clear, 6)
        } else {
            let mut frame = lz4_flex::frame::FrameEncoder::new(Vec::new());
            frame.write_all(&clear).unwrap();
            frame.finish().unwrap()
        };
        let mut body = (clear.len() as u32).to_le_bytes().to_vec();
        body.extend(payload);
        assert_eq!(read_body(&path, version, &body).unwrap().unwrap(), clear);
        for claimed in [1u32, clear.len() as u32 + 1, u32::MAX] {
            body[..4].copy_from_slice(&claimed.to_le_bytes());
            assert!(read_body(&path, version, &body).is_err());
        }
    }
}
