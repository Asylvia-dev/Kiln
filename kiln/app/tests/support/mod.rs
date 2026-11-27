use kiln_formats::loadorder::LoadOrder;
use std::{fs, path::PathBuf, sync::atomic::{AtomicU64, Ordering}};

pub fn field(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [tag.as_slice(), &(data.len() as u16).to_le_bytes(), data].concat()
}

pub fn record(tag: &[u8; 4], flags: u32, id: u32, data: &[u8]) -> Vec<u8> {
    [tag.as_slice(), &(data.len() as u32).to_le_bytes(), &flags.to_le_bytes(),
        &id.to_le_bytes(), &[0; 8], data].concat()
}

pub fn group(parent: u32, kind: i32, children: &[u8]) -> Vec<u8> {
    let mut bytes = record(b"GRUP", parent, kind as u32, children);
    let size = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}

pub struct Profile(pub PathBuf);

impl Profile {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("kiln-app-test-{}-{n}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    fs::create_dir(dir.join("Data")).unwrap();
                    return Self(dir);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("create test profile: {e}"),
            }
        }
    }

    pub fn plugin(&self, name: &str, flags: u32, masters: &[&str], records: &[u8]) {
        let mut hedr = [0; 12];
        hedr[..4].copy_from_slice(&1.71_f32.to_le_bytes());
        let mut header = field(b"HEDR", &hedr);
        for master in masters {
            header.extend(field(b"MAST", format!("{master}\0").as_bytes()));
        }
        let mut bytes = record(b"TES4", flags, 0, &header);
        bytes.extend(records);
        fs::write(self.0.join("Data").join(name), bytes).unwrap();
    }

    pub fn order(&self, list: &str) -> LoadOrder {
        let path = self.0.join("plugins.txt");
        fs::write(&path, list).unwrap();
        LoadOrder::from_profile(&self.0.join("Data"), Some(&path)).unwrap()
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
