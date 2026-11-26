//! TES4 supplies a diffuse billboard for each SpeedTree model and its physical size in TREE.BNAM.
//! The renderer turns the upright foliage card towards the viewer.

use super::Result;
use crate::exterior::{MeshShape, MeshVertex, Model};

pub(super) fn model(path: &str, [width, height]: [f32; 2]) -> Result<Model> {
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err(format!("invalid TREE billboard dimensions {width} x {height}").into());
    }
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .and_then(|s| s.strip_suffix(".spt"))
        .ok_or("expected a normalized SpeedTree model path")?;
    let x = width * 0.5;
    let vertices = [
        ([-x, 0., 0.], [0., 1.]),
        ([x, 0., 0.], [1., 1.]),
        ([x, 0., height], [1., 0.]),
        ([-x, 0., height], [0., 0.]),
    ]
    .map(|(position, uv)| MeshVertex {
        position,
        normal: [0., 0., 1.],
        uv,
        color: [255; 4],
    })
    .into();
    Ok(Model {
        collision: Vec::new(),
        shapes: vec![MeshShape {
            name: format!("{name} billboard"),
            vertices,
            indices: vec![0, 1, 2, 0, 2, 3],
            texture: Some(format!("textures\\trees\\billboards\\{name}.dds")),
            alpha_test: Some(0.5),
            two_sided: true,
        }],
    })
}
