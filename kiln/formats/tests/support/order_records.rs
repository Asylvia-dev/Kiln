pub fn record(tag: &[u8; 4], flags: u32, id: u32, payload: &[u8]) -> Vec<u8> {
    let mut header = vec![0; 24];
    header[..4].copy_from_slice(tag);
    header[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    header[8..12].copy_from_slice(&flags.to_le_bytes());
    header[12..16].copy_from_slice(&id.to_le_bytes());
    header.extend_from_slice(payload);
    header
}

pub fn group(parent: u32, kind: i32, children: &[u8]) -> Vec<u8> {
    let mut bytes = record(b"GRUP", parent, kind as u32, children);
    let size = bytes.len() as u32;
    bytes[4..8].copy_from_slice(&size.to_le_bytes());
    bytes
}
