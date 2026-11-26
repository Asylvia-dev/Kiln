//! Classic-format base master, meshes and textures shipped with Oblivion Remastered.
mod archive;
mod mesh;
mod paint;
mod records;
mod tree;

use crate::bin::Cur;
use crate::exterior::{Exterior, Image, Issue, Landmark, Region, Source};
use std::collections::{BTreeMap,BTreeSet};
use std::error::Error;
use std::path::Path;

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const PLUGIN:&str="Oblivion.esm";
const MESHES:&str="Oblivion - Meshes.bsa";
const TEXTURES:&str="Oblivion - Textures - Compressed.bsa";

fn inflate(stored: &[u8]) -> Result<Vec<u8>> {
    let mut c = Cur::new(stored);
    let len = c.u32()? as usize;
    let out = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(c.bytes(c.left())?, len)
        .map_err(|e| format!("invalid Oblivion zlib payload: {:?}", e.status))?;
    if out.len() != len {return Err("Oblivion zlib payload length mismatch".into());}
    Ok(out)
}

/// Original headless survey of the sewer exit and its authored Havok wall.
pub fn exterior(data: &Path) -> Result<Exterior> {
    let (site,index)=records::landmark(&data.join(PLUGIN))?;
    let r=&site.placements[index];
    let nif=archive::Archive::open(&data.join(MESHES))?.read(&r.model)?;
    let model=mesh::decode(&nif)?;
    let visual=model.shapes.iter().flat_map(|s|s.indices.chunks_exact(3).map(|t|
        std::array::from_fn(|i|s.vertices[t[i] as usize].position)
    )).collect();
    Ok(Exterior {
        source: Source::Oblivion, world:site.world, plugin:PLUGIN, archive:MESHES,
        metres_per_unit:crate::UNIT_M,cell_units:records::CELL_UNITS,
        lands:site.lands.into_iter().map(|l|l.grid).collect(),reference_count:site.count,
        landmark:Landmark {
            reference:r.reference,base:site.landmark_name.ok_or("unresolved sewer exit base")?,model:r.model.clone(),
            position:r.position,rotation:r.rotation,scale:r.scale,visual,collision_source:mesh::COLLISION_SOURCE,collision:model.collision,
        }
    })
}

fn image(archive:&mut archive::Archive,path:&str)->Result<Image>{
    let bytes=archive.read(path)?;
    let dds=crate::dds::parse(&bytes).ok_or("unsupported or incomplete TES4 DDS")?;
    Ok(Image {format:dds.format,width:dds.width,height:dds.height,levels:dds.levels.into_iter().map(<[u8]>::to_vec).collect()})
}

/// Read the requested Tamriel cells and only the referenced entries in the named classic BSAs.
pub fn region(data:&Path,centre:(i32,i32),radius:i32)->Result<Region>{
    let mut site=records::survey(&data.join(PLUGIN),centre,radius)?;
    paint::share_edges(&mut site.lands);
    let mut meshes=archive::Archive::open(&data.join(MESHES))?;
    let mut archive=archive::Archive::open(&data.join(TEXTURES))?;
    let mut models=BTreeMap::new();
    let mut failures=BTreeMap::new();
    let mut textures=BTreeMap::new();
    let mut requests=BTreeSet::new();
    let mut issues=Vec::new();
    for l in &site.lands {
        for patch in &l.patches {
            for layer in &patch.layers {
                requests.insert((layer.texture.clone(),l.grid.cell,format!("LAND {:?}",l.grid.cell)));
            }
        }
    }
    for p in &site.placements {
        if !models.contains_key(&p.model)&&!failures.contains_key(&p.model){
            let result=if let Some((path,dimensions))=site.trees.get(&p.model){
                tree::model(path,*dimensions)
            }else{
                meshes.read(&p.model).and_then(|b|mesh::decode(&b))
            };
            match result {
                Ok(model)=>{models.insert(p.model.clone(),model);}
                Err(e)=>{failures.insert(p.model.clone(),e.to_string());}
            }
        }
        if let Some(why)=failures.get(&p.model) {
            issues.push(Issue{cell:p.cell,asset:p.model.clone(), reason:format!("REFR {:08X}: {why}",p.reference)});
        }else{
            for shape in &models[&p.model].shapes {
                if let Some(path)=&shape.texture {
                    requests.insert((path.clone(),p.cell,format!("REFR {:08X} {} / {}",p.reference,p.model,shape.name)));
                }
            }
        }
    }
    let mut missing=BTreeMap::new();
    for (path,cell,context) in requests {
        if !textures.contains_key(&path)&&!missing.contains_key(&path) {
            match image(&mut archive,&path) {
                Ok(img)=>{textures.insert(path.clone(),img);}
                Err(e)=>{missing.insert(path.clone(),e.to_string());}
            }
            if let Some(stem)=path.strip_suffix(".dds") {
                let normal=format!("{stem}_n.dds");
                if archive.contains(&normal) && !textures.contains_key(&normal) {
                    match image(&mut archive,&normal) {
                        Ok(img)=>{textures.insert(normal,img);}
                        Err(e)=>issues.push(Issue{cell,asset:normal,reason:format!("{context}: {e}")}),
                    }
                }
            }
        }
        if let Some(error)=missing.get(&path) {issues.push(Issue{cell,asset:path,reason:format!("{context}: {error}")});}
    }
    Ok(Region{source:Source::Oblivion,centre,cell_units:records::CELL_UNITS,metres_per_unit:crate::UNIT_M,
        placements:site.placements,lands:site.lands,models,textures,issues})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_sewer_materials() {
        let Some(path)=std::env::var_os("OBLIVION_DATA") else {return;};
        let centre=(11,20);
        let region=region(Path::new(&path),centre,2).unwrap();
        assert_eq!(region.lands.len(),25);
        let mut errors=BTreeSet::new();
        for issue in &region.issues {errors.insert((issue.cell==centre,&issue.asset,&issue.reason));}
        for (start,asset,why) in &errors { eprintln!("{} {asset}: {why}",if *start {"START"}else{"RING"}); }
        println!("{} models, {} placements, {} DDS, {} issues",region.models.len(),region.placements.len(),region.textures.len(),region.issues.len());
        let central:Vec<_>=region.placements.iter().filter(|p|p.cell==centre).collect();
        let paths:BTreeSet<_>=central.iter().map(|p|&p.model).collect();
        println!("START {} placements with {} keys",central.len(),paths.len());
        for path in &paths {
            let m=&region.models[*path];
            if m.collision.is_empty() {println!("NO SOLID {path}");}
        }
        for p in central {
            if let Some(model)=region.models.get(&p.model) {
                for s in &model.shapes {
                    if s.texture.is_none() {println!("BARE {:?} {:08X} {} / {} {} tris",p.position,p.reference,p.model,s.name,s.indices.len()/3); println!("color {:?}",s.vertices.first().map(|v|v.color));}
                }
            }
        }
        assert!(!errors.iter().any(|e|e.0));
    }
}
