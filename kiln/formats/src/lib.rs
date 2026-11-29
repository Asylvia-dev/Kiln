//! Readers for the data of the user's own installed game. Read-only: nothing here writes,
//! extracts to disk, or redistributes game files. Formats follow public documentation
//! (niftools nif.xml, OpenMW's loaders).

pub mod bin;
pub mod bsa;
pub mod dds;
pub mod esm;
pub mod exterior;
pub mod hkx;
pub mod loadorder;
pub mod lod;
pub mod magic;
pub mod navmesh;
pub mod nif;
pub mod pex;
pub mod swf;
pub mod tes3;
pub mod tes4;

/// One game unit in metres.
pub const UNIT_M: f32 = 0.014_287_5;

/// Archive key for a texture path as stored in a mesh or record. Some paths carry a build
/// machine prefix ("...\data\textures\x.dds"), some omit "textures\".
pub fn texture_path(p: &str) -> String {
    let n = norm_path(p);
    if let Some(i) = n.find("textures\\") {
        if i == 0 || n.as_bytes()[i - 1] == b'\\' {
            return n[i..].to_string();
        }
    }
    format!("textures\\{n}")
}

/// Lowercase, backslash-separated, no leading slash: the key archives are indexed by.
pub fn norm_path(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\").to_ascii_lowercase();
    while s.starts_with('\\') {
        s.remove(0);
    }
    s
}
