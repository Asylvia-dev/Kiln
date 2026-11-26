//! Characters: a skeleton from the install, skinned meshes on it, and CPU skinning.
//! Everything here is in game space (Z up, game units) relative to the character's root.

use crate::{gpu::Gpu, world::{surf, Surface, TexData, Vertex}};
use glam::{Mat4, Vec3, Vec4};
use kiln_formats::{bsa::Archives, dds, nif, texture_path};

pub fn xf_to_mat(x: &nif::Xf) -> Mat4 {
    let m = &x.m;
    let s = x.s;
    Mat4::from_cols(
        Vec4::new(m[0][0] * s, m[1][0] * s, m[2][0] * s, 0.0),
        Vec4::new(m[0][1] * s, m[1][1] * s, m[2][1] * s, 0.0),
        Vec4::new(m[0][2] * s, m[1][2] * s, m[2][2] * s, 0.0),
        Vec4::new(x.t[0], x.t[1], x.t[2], 1.0),
    )
}

pub struct Skeleton {
    pub names: Vec<String>,
    pub parent: Vec<Option<usize>>,
    pub bind_local: Vec<Mat4>,
}

impl Skeleton {
    pub fn load(arch: &Archives, path: &str) -> Result<Skeleton, String> {
        let bytes = arch.read(path).map_err(|e| e.to_string())?.ok_or(format!("{path} not in archives"))?;
        let bones = nif::skeleton(&bytes).map_err(|e| e.to_string())?;
        Ok(Skeleton {
            names: bones.iter().map(|b| b.name.clone()).collect(),
            parent: bones.iter().map(|b| b.parent).collect(),
            bind_local: bones.iter().map(|b| xf_to_mat(&b.local)).collect(),
        })
    }
    pub fn find(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n.eq_ignore_ascii_case(name))
    }
    /// World (character-root) transforms from local ones. Parents always precede children.
    pub fn world(&self, local: &[Mat4]) -> Vec<Mat4> {
        let mut w: Vec<Mat4> = Vec::with_capacity(local.len());
        for (i, l) in local.iter().enumerate() {
            w.push(match self.parent[i] { Some(p) => w[p] * *l, None => *l });
        }
        w
    }
}

pub struct SkinPart {
    pub name: String,
    pub base: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub weights: Vec<[f32; 4]>,
    pub bone_slots: Vec<[u8; 4]>,
    /// Per skin bone slot: the skeleton bone it drives, and the mesh-to-bone (bind) offset.
    pub slot_bone: Vec<usize>,
    pub slot_offset: Vec<Mat4>,
    pub texture: TexData,
    pub normal_map: Option<TexData>,
    pub face_maps: Option<[TexData; 2]>,
    pub blend_coverage: bool,
    pub surface: Surface,
    /// Authored +U tangent in mesh bind space, w is the handedness of the UV island.
    pub bind_tangents: Vec<Vec4>,
    pub alpha_test: Option<f32>,
    pub two_sided: bool,
}

pub struct Character {
    pub skel: Skeleton,
    pub parts: Vec<SkinPart>,
    /// Bone names a mesh asked for that the skeleton doesn't have.
    pub missing_bones: Vec<String>,
}

fn texture_data(arch: &Archives, path: &str) -> Option<TexData> {
    let bytes = arch.read(&texture_path(path)).ok()??;
    let d = dds::parse(&bytes)?;
    if d.format.compressed() && (d.width % 4 != 0 || d.height % 4 != 0) { return None; }
    Some(TexData { format: d.format, width: d.width, height: d.height, levels: d.levels.iter().map(|l| l.to_vec()).collect() })
}

fn load_texture(arch: &Archives, path: Option<&str>) -> TexData {
    path.and_then(|p| texture_data(arch, p)).unwrap_or_else(|| TexData { format: dds::Format::Rgba8, width: 1, height: 1, levels: vec![vec![200; 4]] })
}

/// Skin meshes lit by model-space normal maps carry no vertex normals: rebuild smooth ones from
/// the triangles (area-weighted), welding vertices that share a position so UV seams don't show.
fn smooth_normals(v: &mut [Vertex], idx: &[u32]) {
    let key = |p: [f32; 3]| (p[0].to_bits(), p[1].to_bits(), p[2].to_bits());
    let mut sums: std::collections::HashMap<(u32, u32, u32), Vec3> = std::collections::HashMap::new();
    for t in idx.chunks_exact(3) {
        let (a, b, c) = (Vec3::from(v[t[0] as usize].pos), Vec3::from(v[t[1] as usize].pos), Vec3::from(v[t[2] as usize].pos));
        let n = (b - a).cross(c - a);
        for &i in t {
            *sums.entry(key(v[i as usize].pos)).or_insert(Vec3::ZERO) += n;
        }
    }
    for x in v.iter_mut() {
        if let Some(n) = sums.get(&key(x.pos)) {
            x.normal = n.normalize_or(Vec3::Z).into();
        }
    }
}

/// Worn ARMA models supply the heavy endpoint. Skyrim's weight slider blends the
/// corresponding vertices of its light sibling, leaving FaceGen's baked head alone.
fn apply_weight(arch: &Archives, path: &str, mesh: &mut nif::Mesh, weight: f32) -> Result<(), String> {
    let Some(stem) = path.strip_suffix("_1.nif") else { return Ok(()) };
    let light = format!("{stem}_0.nif");
    let Some(bytes) = arch.read(&light).map_err(|e| e.to_string())? else { return Ok(()) };
    let source = nif::parse(&bytes).map_err(|e| format!("{light}: {e}"))?;
    for shape in &mut mesh.shapes {
        let Some(skin) = &mut shape.skin else { continue };
        let other = source.shapes.iter().find(|s| s.name == shape.name)
            .and_then(|s| s.skin.as_ref())
            .filter(|s| s.positions.len() == skin.positions.len())
            .ok_or_else(|| format!("{light}: incompatible weight shape {}", shape.name))?;
        for (heavy, &thin) in skin.positions.iter_mut().zip(&other.positions) {
            *heavy = Vec3::from(thin).lerp((*heavy).into(), weight).into();
        }
        for (heavy, &thin) in skin.normals.iter_mut().zip(&other.normals) {
            *heavy = Vec3::from(thin).lerp((*heavy).into(), weight).normalize_or_zero().into();
        }
    }
    Ok(())
}

impl Character {
    pub fn load(arch: &Archives, skeleton: &str, meshes: &[&str]) -> Result<Character, String> {
        Self::load_parts(arch, skeleton, meshes, false, 1.0)
    }

    /// Load the normal/specular texture pairs for callers using upload_skin and update_skin.
    /// CPU diagnostics and diffuse-only clients don't incur that memory or archive I/O.
    pub fn load_shaded(arch: &Archives, skeleton: &str, meshes: &[&str]) -> Result<Character, String> {
        Self::load_parts(arch, skeleton, meshes, true, 1.0)
    }

    pub(crate) fn load_weighted(arch: &Archives, skeleton: &str, meshes: &[&str], weight: f32) -> Result<Character, String> {
        Self::load_parts(arch, skeleton, meshes, true, (weight / 100.0).clamp(0.0, 1.0))
    }


    fn load_parts(arch: &Archives, skeleton: &str, meshes: &[&str], shaded: bool, weight: f32) -> Result<Character, String> {
        let skel = Skeleton::load(arch, skeleton)?;
        let mut parts = Vec::new();
        let mut missing = Vec::new();
        for path in meshes {
            let bytes = arch.read(path).map_err(|e| e.to_string())?.ok_or(format!("{path} not in archives"))?;
            let mut mesh = nif::parse(&bytes).map_err(|e| format!("{path}: {e}"))?;
            if weight < 1.0 { apply_weight(arch, path, &mut mesh, weight)?; }
            for mut s in mesh.shapes {
                let Some(sk) = s.skin.take() else { continue };
                let mut slot_bone = Vec::with_capacity(sk.bones.len());
                for b in &sk.bones {
                    match skel.find(b) {
                        Some(i) => slot_bone.push(i),
                        None => {
                            missing.push(format!("{path}: {b}"));
                            slot_bone.push(0);
                        }
                    }
                }
                let mut base: Vec<Vertex> = (0..sk.positions.len())
                    .map(|i| Vertex { pos: sk.positions[i], normal: sk.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]), uv: s.uvs.get(i).copied().unwrap_or([0.0; 2]), color: s.colors.get(i).copied().unwrap_or([255; 4]) })
                    .collect();
                if sk.normals.len() < sk.positions.len() {
                    smooth_normals(&mut base, &s.indices);
                }
                // A NIF can mix tangent-space armor and model-space bare skin in separate
                // shapes. Only the former uses the tangent-space normal/specular sampler.
                let has_frame = !s.mat.model_space_normals() && sk.tangents.len() == base.len() && sk.bitangents.len() == base.len();
                let normal_map = s.normal_map.as_deref().filter(|_| shaded && has_frame).and_then(|p| texture_data(arch, p));
                let mut surface = Surface::from_nif(&s, false, normal_map.is_some());
                let face_maps = s.face_maps.as_ref().filter(|_| shaded).and_then(|[detail, tint]| {
                    Some([texture_data(arch, detail)?, texture_data(arch, tint)?])
                });
                // Hair's green vertex channel is the weight of its own shader tint.
                if let Some(tint) = s.hair_tint.filter(|_| shaded) {
                    surface.flags |= surf::VERTEX_COLORS;
                    for vertex in &mut base {
                        let weight = f32::from(vertex.color[1]) / 255.0;
                        let rgb = tint.map(|c| ((1.0 + weight * (c - 1.0)).clamp(0., 1.).powf(2.2) * 255.0).round() as u8);
                        vertex.color[..3].copy_from_slice(&rgb);
                    }
                }
                let blend_coverage = shaded && s.alpha_blend && path.contains(r"\facegeom\");
                // Skin's soft-lighting flag uses a different lighting model than leaf transmission.
                surface.flags &= !surf::FOLIAGE;
                if normal_map.as_ref().is_some_and(|t| t.format == dds::Format::Bc5) { surface.flags |= surf::NORMAL_XY; }
                let bind_tangents = if normal_map.is_some() {
                    base.iter().zip(&sk.tangents).zip(&sk.bitangents).map(|((v, &t), &b)| {
                        let t = Vec3::from(t);
                        let sign = if Vec3::from(v.normal).cross(t).dot(Vec3::from(b)) < 0.0 { -1.0 } else { 1.0 };
                        t.extend(sign)
                    }).collect()
                } else { Vec::new() };
                parts.push(SkinPart {
                    name: format!("{path}:{}", s.name),
                    base,
                    indices: s.indices.clone(),
                    weights: sk.weights,
                    bone_slots: sk.indices,
                    slot_offset: sk.bone_xf.iter().map(xf_to_mat).collect(),
                    slot_bone,
                    texture: load_texture(arch, s.diffuse.as_deref()),
                    normal_map, bind_tangents, surface, face_maps, blend_coverage,
                    alpha_test: s.alpha_test.map(|t| (t as f32 / 255.0).max(0.05)).or(blend_coverage.then_some(0.5)),
                    two_sided: s.two_sided,
                });
            }
        }
        Ok(Character { skel, parts, missing_bones: missing })
    }

    /// Skins one part for a pose given as world (character-root) bone transforms.
    pub fn skin(&self, part: usize, world: &[Mat4]) -> Vec<Vertex> {
        self.deform(part, world, None)
    }

    fn deform(&self, part: usize, world: &[Mat4], mut tangents: Option<&mut Vec<[i8; 4]>>) -> Vec<Vertex> {
        let p = &self.parts[part];
        // Bone world * bind offset (NiSkinData per bone). Raw positions are stored relative to the
        // mesh's own origin; this lands them in skeleton space. Settled by measurement: with it the
        // bind pose stands on z = 0, every bone agrees at bind, and each vertex sits by its bone.
        let mats: Vec<Mat4> = p.slot_bone.iter().zip(&p.slot_offset).map(|(&b, o)| world[b] * *o).collect();
        p.base
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let (w, s) = (p.weights[i], p.bone_slots[i]);
                let tangent = if tangents.is_some() { p.bind_tangents.get(i) } else { None };
                let (mut pos, mut nrm, mut tan) = (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
                for k in 0..4 {
                    if w[k] <= 0.0 {
                        continue;
                    }
                    let m = mats.get(s[k] as usize).copied().unwrap_or(Mat4::IDENTITY);
                    pos += m.transform_point3(Vec3::from(v.pos)) * w[k];
                    nrm += m.transform_vector3(Vec3::from(v.normal)) * w[k];
                    if let Some(t) = tangent { tan += m.transform_vector3(t.truncate()) * w[k]; }
                }
                let n = nrm.normalize_or(Vec3::Z);
                if let (Some(t), Some(out)) = (tangent, tangents.as_deref_mut()) {
                    let tdir = (tan - n * n.dot(tan)).try_normalize().unwrap_or_else(|| n.any_orthonormal_vector());
                    let sn = |x: f32| (x.clamp(-1.0, 1.0) * 127.0).round() as i8;
                    out.push([sn(tdir.x), sn(tdir.y), sn(tdir.z), sn(t.w)]);
                }
                Vertex { pos: pos.into(), normal: n.into(), ..*v }
            })
            .collect()
    }

    pub fn upload_skin(&self, gpu: &mut Gpu, i: usize, world: &[Mat4]) -> usize {
        let p = &self.parts[i];
        let mut tangents = Vec::with_capacity(p.bind_tangents.len());
        let vertices = self.deform(i, world, Some(&mut tangents));
        gpu.add_skin(&vertices, &tangents, p)
    }

    pub fn update_skin(&self, gpu: &Gpu, id: usize, i: usize, world: &[Mat4], model: Mat4) {
        let mut tangents = Vec::with_capacity(self.parts[i].bind_tangents.len());
        let vertices = self.deform(i, world, Some(&mut tangents));
        gpu.update_skin(id, &vertices, &tangents, model);
    }

    /// Verify the buffers uploaded for a posed armor mesh, including mirrored UV islands.
    /// A static tangent buffer can still be orthogonal to an idle arm; it must rotate with
    /// the triangles when the wrist turns, and +U must still advance in the texture's +U.
    pub fn check_armor_materials(&self, pose: &[Mat4], garments: [&str; 2]) -> bool {
        let mut mapped = [false; 2];
        let mut pass = true;
        for (i, p) in self.parts.iter().enumerate() {
            let Some(map) = &p.normal_map else { continue };
            let Some(slot) = garments.iter().position(|&path| p.name.starts_with(path)) else { continue };
            mapped[slot] = true;
            let mut frames = Vec::new();
            let mesh = self.deform(i, pose, Some(&mut frames));
            let mut worst = 0.0f32;
            let mut mirrored = 0;
            let mut signs_match = true;
            let mut align = 0.0;
            let mut samples = 0;
            let tangent = |t: &[i8; 4]| Vec3::new(t[0] as f32, t[1] as f32, t[2] as f32) / 127.0;
            for ((v, t), src) in mesh.iter().zip(&frames).zip(&p.bind_tangents) {
                let n = Vec3::from(v.normal);
                let u = tangent(t);
                signs_match &= n.is_finite() && (t[3] as f32 == src.w * 127.0);
                worst = worst.max(n.dot(u).abs()).max((u.length() - 1.0).abs());
                mirrored += usize::from(t[3] < 0);
            }
            if frames.len() != mesh.len() { return false; }
            for tri in p.indices.chunks_exact(3) {
                let [a,b,c] = [tri[0],tri[1],tri[2]].map(|k| k as usize);
                let uv = [a,b,c].map(|i| glam::Vec2::from(mesh[i].uv));
                let pos = [a,b,c].map(|i| Vec3::from(mesh[i].pos));
                let (uv1,uv2) = (uv[1]-uv[0], uv[2]-uv[0]);
                let det = uv1.perp_dot(uv2);
                if det.abs() < 1e-7 { continue; }
                let du = ((pos[1]-pos[0])*uv2.y - (pos[2]-pos[0])*uv1.y) * det.signum();
                let t = tangent(&frames[a]) + tangent(&frames[b]) + tangent(&frames[c]);
                if let (Some(du), Some(t)) = (du.try_normalize(), t.try_normalize()) {
                    align += du.dot(t);
                    samples += 1;
                }
            }
            let alignment = align / samples.max(1) as f32;
            let flags = surf::NORMAL_MAP | surf::SPECULAR;
            let ok = p.texture.width > 1 && map.width > 1 && p.surface.flags & flags == flags
                && signs_match && worst < 0.012 && alignment > 0.65;
            println!("{} {}: albedo {}×{} {:?}, normal/spec {}×{} {:?}, roughness {:.3}, {} bent tangents ({} mirrored), orthogonality error {:.4}, +U alignment {:.3}",
                if ok { "PASS" } else { "FAIL" }, p.name, p.texture.width,p.texture.height,p.texture.format,
                map.width,map.height,map.format, p.surface.rough,frames.len(),mirrored,worst,alignment);
            pass &= ok;
        }
        if mapped.contains(&false) { println!("FAIL player gauntlet and cuirass must both supply a normal/specular material"); }
        mapped == [true, true] && pass
    }

    pub fn bind_world(&self) -> Vec<Mat4> {
        self.skel.world(&self.skel.bind_local)
    }

    /// The format checks: bones resolve, the bind pose stands in skeleton space with every bone
    /// agreeing, and each vertex sits near the bone that drives it most.
    pub fn check(&self) -> Vec<(bool, String)> {
        let u = kiln_formats::UNIT_M;
        let mut out = Vec::new();
        out.push((self.missing_bones.is_empty(), format!("every bone the meshes name exists in the skeleton ({} missing{})", self.missing_bones.len(), self.missing_bones.first().map(|m| format!(", e.g. {m}")).unwrap_or_default())));
        let bind = self.bind_world();
        // At bind every bone's skin matrix must be the same rigid move (mesh origin -> skeleton).
        let mut disagree = 0f32;
        for p in &self.parts {
            let mats: Vec<Mat4> = p.slot_bone.iter().zip(&p.slot_offset).map(|(&b, o)| bind[b] * *o).collect();
            for m in &mats {
                disagree = disagree.max((m.w_axis.truncate() - mats[0].w_axis.truncate()).length());
            }
        }
        out.push((disagree * u < 0.002, format!("at bind every bone moves the mesh the same way (worst disagreement {:.4} m)", disagree * u)));
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let mut far = (0f32, String::new());
        let (mut sum, mut count, mut over) = (0f32, 0usize, 0usize);
        for (pi, p) in self.parts.iter().enumerate() {
            let skinned = self.skin(pi, &bind);
            for (i, v) in skinned.iter().enumerate() {
                let pt = Vec3::from(v.pos);
                lo = lo.min(pt.z);
                hi = hi.max(pt.z);
                let k = (0..4).max_by(|&a, &b| p.weights[i][a].partial_cmp(&p.weights[i][b]).unwrap()).unwrap();
                let bone = p.slot_bone.get(p.bone_slots[i][k] as usize).copied().unwrap_or(0);
                // Distance to the bone's segment: from the bone to its farthest-reaching child.
                let a = bind[bone].w_axis.truncate();
                let mut d = (pt - a).length();
                for (c, par) in self.skel.parent.iter().enumerate() {
                    if *par == Some(bone) {
                        let b = bind[c].w_axis.truncate();
                        let ab = b - a;
                        let t = if ab.length_squared() > 1e-6 { ((pt - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                        d = d.min((a + ab * t - pt).length());
                    }
                }
                sum += d * u;
                count += 1;
                if d * u > 0.15 { over += 1; }
                if d * u > far.0 {
                    far = (d * u, format!("{} on {}", p.name, self.skel.names[bone]));
                }
            }
        }
        out.push((lo * u > -0.05 && lo * u < 0.1 && hi * u > 1.6 && hi * u < 2.1, format!("the bind pose stands in skeleton space: feet {:.2} m, top {:.2} m", lo * u, hi * u)));
        out.push((far.0 < 0.3, format!("every vertex sits near the bone that drives it most (mean {:.3} m, {over} of {count} beyond 0.15 m, farthest {:.2} m, {})", sum / count.max(1) as f32, far.0, far.1)));
        out
    }
}

/// A rigid mesh (a weapon): shapes in the mesh's own space, game units.
pub struct Prop {
    pub parts: Vec<(Vec<Vertex>, Vec<u32>, TexData, Option<f32>, bool)>,
}

impl Prop {
    /// Loads the shapes of `path` whose names don't contain any of `skip` (a sheath, say).
    pub fn load(arch: &Archives, path: &str, skip: &[&str]) -> Result<Prop, String> {
        let bytes = arch.read(path).map_err(|e| e.to_string())?.ok_or(format!("{path} not in archives"))?;
        Self::from_bytes(arch, path, &bytes, skip)
    }

    pub(crate) fn attached(arch: &Archives, path: &str, skel: &Skeleton) -> Result<(Self, usize), String> {
        let bytes = arch.read(path).map_err(|e| e.to_string())?.ok_or(format!("{path} missing"))?;
        let (name, root) = nif::attachment(&bytes).map_err(|e| e.to_string())?.ok_or(format!("{path}: missing Prn"))?;
        let parent = skel.find(&name).ok_or(format!("{path}: skeleton has no {name}"))?;
        let local = xf_to_mat(&root).inverse();
        let mut object = Self::from_bytes(arch, path, &bytes, &[])?;
        for (vertices, ..) in &mut object.parts {
            for v in vertices {
                v.pos = local.transform_point3(v.pos.into()).into();
                v.normal = local.transform_vector3(v.normal.into()).normalize_or(Vec3::Z).into();
            }
        }
        Ok((object, parent))
    }

    fn from_bytes(arch: &Archives, path: &str, bytes: &[u8], skip: &[&str]) -> Result<Self, String> {
        let mesh = nif::parse(bytes).map_err(|e| format!("{path}: {e}"))?;
        let mut parts = Vec::new();
        for s in mesh.shapes {
            if skip.iter().any(|k| s.name.contains(k)) || s.skin.is_some() {
                continue;
            }
            let v: Vec<Vertex> = (0..s.positions.len())
                .map(|i| Vertex { pos: s.positions[i], normal: s.normals.get(i).copied().unwrap_or([0.0, 0.0, 1.0]), uv: s.uvs.get(i).copied().unwrap_or([0.0; 2]), color: s.colors.get(i).copied().unwrap_or([255; 4]) })
                .collect();
            parts.push((v, s.indices.clone(), load_texture(arch, s.diffuse.as_deref()), s.alpha_test.map(|t| (t as f32 / 255.0).max(0.05)), s.two_sided));
        }
        if parts.is_empty() {
            return Err(format!("{path}: no shapes"));
        }
        Ok(Prop { parts })
    }
}
