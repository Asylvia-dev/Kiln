//! Only the active recipe's PROJ, ARTO and EXPL records are resolved. GPU parts own their
//! installed geometry and source DDS, so no plugin or archive borrow survives startup.
use super::*;
use kiln_formats::{bin::latin1, dds, esm, nif};

pub(super) fn load(gpu: &mut Gpu, plugin: &Plugin, archives: &Archives, records: &MagicRecords, effects: &[Effect], projectile: u32) -> Result<(), Box<dyn std::error::Error>> {
    let mut paths = Vec::new();
    if let Some(path) = records.projectiles.get(&projectile).and_then(|p| p.model.as_ref()) {
        paths.push((Art::Projectile(projectile), path.clone()));
    }
    let mut links = Vec::new();
    for e in effects {
        if let Some(mgef) = records.effects.get(&e.id) {
            links.extend([(mgef.casting_art, *b"ARTO", Art::Cast(e.id)), (mgef.hit_art, *b"ARTO", Art::Hit(e.id)),
                (mgef.explosion, *b"EXPL", Art::Explosion(e.id))].into_iter().filter(|(id, _, _)| *id != 0));
        }
    }
    let mut headers = Vec::new();
    plugin.walk(0, plugin.data.len(), &mut |item| match *item {
        esm::Item::Group { kind: esm::G_TOP, label, .. } => matches!(&label, b"ARTO" | b"EXPL"),
        esm::Item::Record(h) if h.flags & (esm::REC_DELETED | esm::REC_IGNORED) == 0 => {
            for &(id, tag, key) in &links {
                if h.form == id && h.tag == tag { headers.push((key, h)); }
            }
            false
        }
        _ => false,
    })?;
    for (key, header) in headers {
        let data = plugin.record_data(&header)?;
        if let Some((_, path)) = esm::subrecords(&data).into_iter().find(|(tag, _)| tag == b"MODL") {
            paths.push((key, latin1(path)));
        }
    }
    let uploader = gpu.stream_uploader();
    for (key, path) in paths {
        if gpu.spells.art.contains_key(&key) { continue; }
        let mut path = kiln_formats::norm_path(&path);
        if !path.starts_with("meshes\\") { path.insert_str(0, "meshes\\"); }
        let Some(bytes) = archives.read(&path)? else { continue; };
        let mesh = match nif::parse_effect(&bytes) {
            Ok(mesh) => mesh,
            Err(e) => { eprintln!("kiln: spell art {path}: {e}"); continue; }
        };
        // Authored root-relative shapes share a single scale. The physics radius sets
        // their reach on a missile, and impact/charge envelopes scale that same model.
        let extent = mesh.shapes.iter().flat_map(|s| &s.positions).map(|&p| {
            if matches!(key, Art::Projectile(_)) { p[0].hypot(p[2]) } else { Vec3::from_array(p).length() }
        })
            .fold(0.0f32, f32::max);
        let mut parts = Vec::new();
        let mut tris = 0;
        for s in mesh.shapes.iter().filter(|s| extent > 0.0 && !s.indices.is_empty()) {
            let Some(path) = &s.diffuse else { continue; };
            let Some(raw) = archives.read(&kiln_formats::texture_path(path))? else { continue; };
            let Some(dds) = dds::parse(&raw) else { continue; };
            let mut skip = 0;
            while skip + 1 < dds.levels.len() && (dds.width.max(dds.height) >> skip) > 512 { skip += 1; }
            let (width, height) = ((dds.width >> skip).max(1), (dds.height >> skip).max(1));
            if dds.format.compressed() && (width % 4 != 0 || height % 4 != 0) { continue; }
            let tex = TexData { format: dds.format, width, height, levels: dds.levels[skip..].iter().map(|l| l.to_vec()).collect() };
            let image = uploader.upload_texture(&tex, true, 0).create_view(&Default::default());
            let texture = bind(&gpu.device, &gpu.spells.model.get_bind_group_layout(1), &[(0, tv(&image)), (1, wgpu::BindingResource::Sampler(&gpu.repeat))]);
            let emission = Vec3::from_array(s.mat.emissive);
            let tint = if emission.max_element() > 0.0 { emission / emission.max_element() } else { Vec3::ONE };
            let vertices: Vec<_> = s.positions.iter().enumerate().map(|(i, &p)| {
                let c = s.colors.get(i).copied().unwrap_or([255; 4]).map(|v| v as f32 / 255.0);
                let uv = std::array::from_fn(|k| s.uvs[i][k] * s.mat.uv_scale[k] + s.mat.uv_offset[k]);
                // Animated zero-opacity bind poses take the live charge/impact envelope.
                let opacity = if s.effect_controller && s.mat.alpha == 0.0 { 1.0 } else { s.mat.alpha };
                let alpha = if s.mat.flags1 & 8 != 0 { c[3] } else { 1.0 };
                let rgb = if s.mat.vertex_colors() { Vec3::new(c[0], c[1], c[2]) } else { Vec3::ONE };
                let (position, billboard, fixed_axis) = if let Some((node, mode)) = s.billboard {
                    let pivot = Vec3::from_array(node.t);
                    // Invert the stored node rotation, preserving authored scale in the delta.
                    let inverse = glam::Mat3::from_cols_array_2d(&node.m);
                    let local = inverse * (Vec3::from_array(p) - pivot);
                    if mode == 1 || mode == 9 {
                        // NiBillboard ROTATE_ABOUT_UP keeps local Y fixed. On Fireball and
                        // Ice Spike that is the missile axis, including the authored long tail.
                        let axis = Vec3::from_array(node.rotate([0., 1., 0.]));
                        (pivot + axis * local.y, Vec3::new(local.x, 0., local.z), axis)
                    } else { (pivot, local, Vec3::ZERO) }
                } else { (Vec3::from_array(p), Vec3::ZERO, Vec3::ZERO) };
                ModelVertex { position: (position / extent).to_array(), billboard: (billboard / extent).to_array(), uv,
                    fixed_axis: fixed_axis.to_array(),
                    color: (rgb * tint).extend(alpha * opacity).to_array() }
            }).collect();
            let buffer = |name, usage, contents: &[u8]| gpu.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some(name), usage, contents });
            tris += s.indices.len() / 3;
            parts.push(Part { vertices: buffer("spell NIF vertices", wgpu::BufferUsages::VERTEX, bytemuck::cast_slice(&vertices)),
                indices: buffer("spell NIF indices", wgpu::BufferUsages::INDEX, bytemuck::cast_slice(&s.indices)), count: s.indices.len() as u32, texture });
        }
        println!("kiln: spell art {key:?} {path}: {tris} triangles, {} textured parts", parts.len());
        gpu.spells.art.insert(key, parts);
    }
    Ok(())
}
