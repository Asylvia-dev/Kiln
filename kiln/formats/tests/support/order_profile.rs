use super::fixture::record;
use kiln_formats::loadorder::LoadOrder;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, path::PathBuf, time::SystemTime};

pub struct Profile(pub PathBuf);
impl Profile {
    pub fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("kiln-order-{}-{stamp}-{n}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("Data")).unwrap();
        Self(dir)
    }
    pub fn plugin(&self, name: &str, flags: u32, masters: &[&str], records: &[u8]) {
        self.plugin_version(name, 1.71, flags, masters, records);
    }
    pub fn plugin_version(&self, name: &str, version: f32, flags: u32, masters: &[&str], records: &[u8]) {
        let mut hedr = version.to_le_bytes().to_vec();
        hedr.extend([0; 8]);
        let mut fields = field(b"HEDR", &hedr);
        for m in masters {
            fields.extend(field(b"MAST", format!("{m}\0").as_bytes()));
        }
        let mut bytes = record(b"TES4", flags, 0, &fields);
        bytes.extend(records);
        fs::write(self.0.join("Data").join(name), bytes).unwrap();
    }
    pub fn order(&self, list: &str) -> LoadOrder {
        let plugins = self.0.join("plugins.txt");
        fs::write(&plugins, list).unwrap();
        LoadOrder::from_profile(&self.0.join("Data"), Some(&plugins)).unwrap()
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

pub fn field(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = tag.to_vec();
    bytes.extend((data.len() as u16).to_le_bytes());
    bytes.extend(data);
    bytes
}

