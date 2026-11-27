//! Tree LOD lists: `<world>.lst` names the billboard types, each block's `.btt` places them.
//! Layout read from the install: LST is a count, then per type (index u32, width f32, height f32,
//! atlas u0 v0 u1 v1 f32, unknown u32). BTT is a type count, then per type (index u32, count u32,
//! then `count` instances of x y z rotation scale f32, reference u32, two unknown words).
//! Positions are absolute game units; sizes are game units before the instance scale.

use crate::bin::{Cur, R};

#[derive(Clone, Copy, Debug)]
pub struct TreeType {
    pub index: u32,
    pub width: f32,
    pub height: f32,
    /// Atlas rectangle: u0, v0, u1, v1.
    pub uv: [f32; 4],
}

#[derive(Clone, Copy, Debug)]
pub struct TreeRef {
    pub kind: u32,
    pub pos: [f32; 3],
    pub rot: f32,
    pub scale: f32,
    pub form: u32,
}

pub fn tree_types(b: &[u8]) -> R<Vec<TreeType>> {
    let mut c = Cur::new(b);
    let n = c.u32_count(32)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let index = c.u32()?;
        let (width, height) = (c.f32()?, c.f32()?);
        let uv = [c.f32()?, c.f32()?, c.f32()?, c.f32()?];
        c.u32()?;
        out.push(TreeType { index, width, height, uv });
    }
    Ok(out)
}

/// The trees of one block. Errors unless the counts account for every byte.
pub fn tree_refs(b: &[u8]) -> R<Vec<TreeRef>> {
    let mut c = Cur::new(b);
    let types = c.u32_count(8)?;
    let mut out = Vec::new();
    for _ in 0..types {
        let kind = c.u32()?;
        let n = c.u32_count(32)?;
        for _ in 0..n {
            let pos = c.vec3()?;
            let (rot, scale) = (c.f32()?, c.f32()?);
            let form = c.u32()?;
            c.skip(8)?;
            out.push(TreeRef { kind, pos, rot, scale, form });
        }
    }
    if c.left() != 0 {
        return Err(crate::bin::Eof(c.p));
    }
    Ok(out)
}
