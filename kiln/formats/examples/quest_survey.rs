//! Installed quest census. Layouts: xEdit, Core/wbDefinitionsTES5.pas (QUST,
//! CTDA, VMAD, INFO, SCEN, CELL, placed references and their base records).
//! https://github.com/TES5Edit/TES5Edit/blob/dev-4.1.x/Core/wbDefinitionsTES5.pas
//! PEX: https://github.com/Orvid/Champollion/tree/main/Pex (FileReader and Instruction).
use kiln_formats::bin::{latin1, Cur};
use kiln_formats::bsa::{Archives, Assets};
use kiln_formats::esm::{subrecords, MergedIndex, MergedRecord, REC_DELETED};
use kiln_formats::loadorder::LoadOrder;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::path::Path;

type R<T> = Result<T, Box<dyn Error>>;
type Tag = [u8; 4];
type Fields<'a> = [(Tag, &'a [u8])];
type Set<T> = BTreeSet<T>;
type Counts = BTreeMap<String, usize>;

fn field<'a>(fields: &Fields<'a>, tag: &Tag) -> Option<&'a [u8]> {
    fields.iter().find(|(t, _)| t == tag).map(|(_, b)| *b)
}
fn word(b: &[u8], at: usize) -> R<u16> { Ok(Cur::at(b, at).u16()?) }
fn num(b: &[u8], at: usize) -> R<u32> { Ok(Cur::at(b, at).u32()?) }
fn inc(counts: &mut Counts, key: &str) { *counts.entry(key.to_owned()).or_default() += 1; }
fn summary(counts: &Counts) -> String {
    counts.iter().map(|(k,v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ")
}

struct Db<'a> {
    ix: &'a MergedIndex<'a>,
    assets: Assets,
    tables: HashMap<(usize, String), HashMap<u32, String>>,
}
impl Db<'_> {
    fn rec(&self, id: u32) -> R<&MergedRecord> {
        self.ix.get(id).filter(|r| r.header.flags & REC_DELETED == 0).ok_or_else(|| format!("missing live {id:08X}").into())
    }
    fn data(&self, id: u32) -> R<Vec<u8>> { Ok(self.ix.data(self.rec(id)?)?.into_owned()) }
    fn tag(&self, id: u32) -> Tag { self.ix.get(id).map_or(*b"????", |r| r.header.tag) }
    fn link(&self, id: u32, raw: u32) -> R<u32> {
        Ok(self.ix.resolve(self.rec(id)?, raw)?.map_or(0, |f| f.global))
    }
    fn linked(&self, id: u32, fields: &Fields, tag: &Tag) -> R<u32> {
        field(fields, tag).map_or(Ok(0), |b| self.link(id, num(b,0)?))
    }
    fn edid(&self, id: u32) -> R<String> { Ok(field(&subrecords(&self.data(id)?), b"EDID").map(latin1).unwrap_or_default()) }
    fn name(&self, id: u32) -> R<String> {
        if self.rec(id).is_err() { return Ok(format!("{id:08X}")); }
        Ok(format!("{}:{}[{id:08X}]", latin1(&self.tag(id)), self.edid(id)?))
    }
    fn ids(&self, tag: &Tag) -> Vec<u32> {
        let mut r: Vec<_> = self.ix.records().filter(|(_,r)| &r.header.tag==tag && r.header.flags & REC_DELETED==0).collect();
        r.sort_unstable_by_key(|(_,r)| (r.contributor,r.header.offset));
        r.into_iter().map(|(id,_)| id).collect()
    }
    fn local(&mut self, id: u32, b: &[u8], ext: &str) -> R<String> {
        let i = self.rec(id)?.contributor;
        let plugin = &self.ix.order().plugins()[i].header;
        if plugin.flags & 0x80 == 0 { return Ok(latin1(b)); }
        let key = num(b,0)?;
        if key==0 { return Ok(String::new()); }
        let table = (i, ext.to_string());
        if !self.tables.contains_key(&table) {
            let stem = plugin.name.rsplit_once('.').ok_or("plugin without extension")?.0;
            let path = format!("strings/{stem}_english.{ext}");
            let bytes = self.assets.read(&path)?.ok_or_else(|| format!("missing {path}"))?;
            let mut c = Cur::new(&bytes);
            let n = c.u32()? as usize;
            let size = c.u32()? as usize;
            let mut directory = Cur::new(c.bytes(n*8)?);
            let pool = c.bytes(size)?;
            let mut entries = HashMap::new();
            for _ in 0..n {
                let key = directory.u32()?;
                let mut entry = Cur::at(pool, directory.u32()? as usize);
                let value = if ext=="strings" {latin1(pool.get(entry.p..).ok_or("string offset")?)} else {entry.sized_string()?};
                entries.insert(key,value);
            }
            self.tables.insert(table.clone(),entries);
        }
        Ok(self.tables[&table].get(&key).cloned().unwrap_or_else(|| format!("<missing {ext} {key:X}>")))
    }
}

#[derive(Default)]
struct Slice {
    scripts: BTreeMap<String, Set<String>>,
    people: Set<u32>,
    refs: Set<u32>,
    cells: Set<u32>,
    related: Set<u32>,
    packages: Set<u32>,
    rewards: Set<u32>,
    counts: Counts,
    conditions: BTreeMap<String, Counts>,
}
fn pstr(c: &mut Cur) -> R<String> { let n = c.u16()?; Ok(latin1(c.bytes(n as usize)?)) }
fn object(c: &mut Cur, fmt: u16) -> R<(u32,i16)> {
    match fmt {
        1 => {let form=c.u32()?; let alias=c.i16()?; c.skip(2)?; Ok((form,alias))}
        2 => {c.skip(2)?; let alias=c.i16()?; Ok((c.u32()?,alias))}
        _ => Err(format!("unknown VMAD object format {fmt}").into()),
    }
}
fn scripts(db: &Db, id:u32, c: &mut Cur, fmt:u16, context:&str, slice:&mut Slice) -> R<()> {
    for _ in 0..c.u16()? {
        let script=pstr(c)?;
        c.skip(1)?;
        let mut props=Vec::new();
        for _ in 0..c.u16()? {
            let key=pstr(c)?;
            let kind=c.u8()?;
            c.skip(1)?;
            let n=if kind>=11 {c.u32()?} else {1};
            let mut values=Vec::new();
            for _ in 0..n {
                values.push(match kind {
                    0 => "None".into(),
                    1|11 => {let (form,a)=object(c,fmt)?; let target=db.link(id,form)?;
                        if db.tag(id)==*b"QUST" && db.tag(target)==*b"QUST" && target!=id {
                            slice.related.insert(target);
                        }
                        if db.tag(id)==*b"QUST" && db.tag(target)==*b"LVLI" {slice.rewards.insert(target);}
                        let mut s=db.name(target)?; if a>=0 {s.push_str(&format!("/alias{a}"));} s}
                    2|12 => format!("{:?}",pstr(c)?), 3|13 => c.i32()?.to_string(),
                    4|14 => c.f32()?.to_string(), 5|15 => (c.u8()?!=0).to_string(),
                    _=>return Err(format!("unknown VMAD property {kind}").into()),
                });
            }
            props.push(format!("{key}={}",values.join(",")));
        }
        println!("BIND {context} {script} {}",props.join(" "));
        slice.scripts.entry(script.to_lowercase()).or_default().insert(context.to_owned());
    }
    Ok(())
}
fn fragment(c:&mut Cur, context:&str, slice:&mut Slice) -> R<()> {
    let script=pstr(c)?;
    let func=pstr(c)?;
    println!("FRAGMENT {context} {script}.{func}");
    slice.scripts.entry(script.to_lowercase()).or_default().insert(context.to_owned());
    inc(&mut slice.counts,"fragment-bindings");
    Ok(())
}
fn vmad(db:&Db,id:u32,fields:&Fields,slice:&mut Slice) -> R<()> {
    let Some(b)=field(fields,b"VMAD") else {return Ok(())};
    let context=db.name(id)?;
    let mut c=Cur::new(b);
    let version=c.u16()?;
    if !matches!(version,4|5) {return Err(format!("{context} unsupported VMAD {version}").into())}
    let fmt=c.u16()?;
    scripts(db,id,&mut c,fmt,&context,slice)?;
    if c.left()==0 {return Ok(())}
    c.skip(1)?;
    match &db.tag(id) {
        b"QUST" => {
            let n=c.u16()?; pstr(&mut c)?;
            for _ in 0..n {
                let stage=c.u16()?; c.skip(2)?; let log=c.i32()?; c.skip(1)?;
                fragment(&mut c,&format!("{context} stage={stage} log={log}"),slice)?;
                inc(&mut slice.counts,"stage-fragments");
            }
            for _ in 0..c.u16()? {
                let (q,a)=object(&mut c,fmt)?; c.skip(2)?; let afmt=c.u16()?;
                scripts(db,id,&mut c,afmt,&format!("{} alias={a}", db.name(db.link(id,q)?)?),slice)?;
            }
        }
        b"INFO"|b"SCEN"|b"PACK" => {
            let flags=c.u8()?; pstr(&mut c)?;
            for bit in 0..3 {if flags & (1<<bit)!=0 {c.skip(1)?; fragment(&mut c,&format!("{context} event-bit={bit}"),slice)?;}}
            if db.tag(id)==*b"SCEN" {for _ in 0..c.u16()? {
                let flags=c.u8()?; let phase=c.u8()?; c.skip(4)?;
                fragment(&mut c,&format!("{context} phase={phase} flags={flags}"),slice)?;
            }}
        }
        _=>return Err(format!("unexpected fragment data in {context}").into()),
    }
    if c.left()!=0 {return Err(format!("unread VMAD bytes in {context}").into())}
    Ok(())
}

fn condition_name(op:u16) -> String {
    match op {
        1=>"GetDistance", 14=>"GetActorValue", 27=>"GetLineOfSight", 32=>"GetInSameCell", 35=>"GetDisabled",
        42=>"SameFaction", 46=>"GetDead", 47=>"GetItemCount", 56=>"GetQuestRunning", 58=>"GetStage",
        59=>"GetStageDone", 60=>"GetFactionRankDifference", 67=>"GetInCell", 68=>"GetIsClass", 69=>"GetIsRace",
        70=>"GetIsSex",71=>"GetInFaction",72=>"GetIsID", 74=>"GetGlobalValue", 77=>"GetRandomPercent",
        45=>"GetDetected",50=>"GetTalkedToPC",79=>"GetQuestVariable",84=>"GetDeadCount",99=>"GetHeadingAngle",
        123=>"IsGreetingPlayer",131=>"GetPCIsSex",136=>"GetIsReference",161=>"GetIsCurrentPackage",
        180=>"HasSameEditorLocAsRef",230=>"GetInCellParam",247=>"GetIsUsedItemType",249=>"IsInDialogueWithPlayer",
        286=>"IsSneaking",289=>"IsInCombat",300=>"IsInInterior",359=>"GetInCurrentLoc",365=>"IsChild",
        403=>"GetRelationshipRank",448=>"HasPerk",543=>"GetQuestCompleted",550=>"IsSceneActionComplete",
        566=>"GetIsAliasRef",624=>"GetInContainer",629=>"GetVMQuestVariable",
        _=>return format!("CTDA#{op}"),
    }.into()
}
fn condition(id:u32,b:&[u8],scope:&str,context:&str,slice:&mut Slice) -> R<()> {
    let op=word(b,8)?; let name=condition_name(op);
    let flags=b[0]; let val=num(b,4)?;
    let cmp=["==","!=",">",">=","<","<=","?","?"][(flags>>5) as usize];
    let value=if flags&4!=0 {format!("global:{val:08X}")} else {f32::from_bits(val).to_string()};
    println!("COND {context} {id:08X} {name}({:08X},{:08X}) {cmp} {value} flags={flags:02X} run-on={} ref={:08X} arg3={}",num(b,12)?,num(b,16)?,num(b,20)?,num(b,24)?,num(b,28)? as i32);
    inc(slice.conditions.entry(scope.to_owned()).or_default(),&name);
    Ok(())
}
fn quest(db:&mut Db,id:u32,s:&mut Slice)->R<()> {
    let data=db.data(id)?; let fields=subrecords(&data);
    vmad(db,id,&fields,s)?;
    let mut scope=String::from("quest dialogue");
    let mut alias=false;
    let mut log=0;
    for (tag,b) in fields {
        match &tag {
            b"FULL" => println!("QUEST {} {:?}", db.name(id)?, db.local(id,b,"strings")?),
            b"DNAM" => println!("QUEST-FLAGS {:04X} priority={}",word(b,0)?,b[2]),
            b"NEXT" => scope="quest event".into(),
            b"INDX"=>{scope=format!("stage {}",word(b,0)?);log=0;println!("STAGE {scope} flags={}",b[2]);inc(&mut s.counts,"stages");}
            b"QSDT"=>{println!("LOG {scope} entry={log} flags={}",b[0]);log+=1;inc(&mut s.counts,"log-entries");}
            b"CNAM"=>{println!("JOURNAL {scope} {:?}",db.local(id,b,"dlstrings")?);inc(&mut s.counts,"journal-texts");}
            b"QOBJ"=>{scope=format!("objective {}",word(b,0)?);inc(&mut s.counts,"objectives");}
            b"NNAM" if scope.starts_with("objective")=>println!("OBJECTIVE {scope} {:?}",db.local(id,b,"strings")?),
            b"QSTA"=>println!("TARGET {scope} {} flags={}",num(b,0)? as i32,b[4]),
            b"ALST"|b"ALLS"=>{alias=true;scope=format!("alias {} {}",latin1(&tag),num(b,0)?);inc(&mut s.counts,"aliases");}
            b"ALID"=>{scope.push(' ');scope.push_str(&latin1(b));println!("ALIAS {scope}");}
            b"ALED"=>{alias=false;scope="quest".into();}
            b"CTDA"=>condition(id,b,"quest",&scope,s)?,
            _ if alias=>{
                let value=match &tag {
                    b"ALFR"|b"ALUA"|b"ALFL"|b"ALEQ"|b"ALCO"|b"ALRT"|b"KNAM"|b"ALPC"|b"VTCK"|b"ALFC"|b"ALSP"|b"ALDN"|b"CNTO"=>{
                        let f=db.link(id,num(b,0)?)?;
                        if tag==*b"ALUA" {s.people.insert(f);}
                        if tag==*b"ALFR" {s.refs.insert(f);}
                        if tag==*b"ALPC" {s.packages.insert(f);}
                        let mut v=db.name(f)?;
                        if tag==*b"CNTO" {v.push_str(&format!(" x{}",num(b,4)? as i32));} v
                    }
                    _=>format!("{b:02X?}"),
                };
                println!("ALIAS-FIELD {scope} {} {value}",latin1(&tag));
            }
            _=>{}
        }
    }
    Ok(())
}

fn ref_cell(db:&Db,id:u32) -> R<Option<u32>> {
    let r=db.rec(id)?;
    let Some(cell)=r.cell else {return Ok(None)};
    let Some(world)=r.world else {return Ok(Some(cell))};
    if db.ix.persistent_cells.get(&world)!=Some(&cell) {return Ok(Some(cell))}
    let data=db.data(id)?; let fields=subrecords(&data);
    let b=field(&fields,b"DATA").ok_or("placed ref without transform")?;
    let xy=|at| -> R<i32> {Ok((f32::from_bits(num(b,at)?)/4096.).floor() as i32)};
    Ok(db.ix.cell_at(world,xy(0)?,xy(4)?).map(|c|c.form))
}
fn physical_anchors(db:&Db,s:&mut Slice)->R<()> {
    for id in db.ids(b"ACHR") {
        let data=db.data(id)?; let base=db.linked(id,&subrecords(&data),b"NAME")?;
        if s.people.contains(&base) {s.refs.insert(id);}
    }
    for &id in &s.refs {
        if !matches!(&db.tag(id),b"REFR"|b"ACHR") {continue}
        if let Some(cell)=ref_cell(db,id)? {
            println!("ANCHOR {} in {}",db.name(id)?,db.name(cell)?);
            s.cells.insert(cell);
        }
    }
    Ok(())
}

// Shortest connected walk in number of navmesh triangles. Endpoints are the
// actual exterior destination doors. A triangle route is one reproducible path.
fn outdoor_route(db:&Db,from:u32,to:u32)->R<Vec<u32>> {
    use kiln_formats::navmesh::Navmesh;
    use std::collections::VecDeque;
    let cell = |id| -> R<u32> {ref_cell(db,id)?.ok_or_else(||format!("door {id:08X} lacks cell").into())};
    let start_cell=cell(from)?; let end_cell=cell(to)?;
    let cells:HashMap<_,_>=db.ix.cells().map(|((w,x,y),c)|(c.form,(w,x,y))).collect();
    let (world,x0,y0)=cells[&start_cell]; let (w,x1,y1)=cells[&end_cell];
    if world!=w {return Err("route spans different worldspaces".into())}
    let mut meshes=BTreeMap::new(); let mut mesh_cell=HashMap::new(); let mut endpoints=HashMap::new();
    for (&cell,&(w,x,y)) in &cells {
        if w!=world || !(x0.min(x1)-4..=x0.max(x1)+4).contains(&x) || !(y0.min(y1)-4..=y0.max(y1)+4).contains(&y) {continue}
        for &id in db.ix.children(cell) {
            if db.tag(id)!=*b"NAVM" {continue}
            let data=db.data(id)?; let fields=subrecords(&data);
            let Some(b)=field(&fields,b"NVNM") else {continue};
            let mut mesh=Navmesh::read(id,b)?;
            for link in &mut mesh.links {link.mesh=db.link(id,link.mesh)?;}
            for door in &mesh.doors {
                let d=db.link(id,door.door)?;
                if d==from || d==to {endpoints.entry(d).or_insert_with(Set::new).insert((id,door.tri));}
            }
            mesh_cell.insert(id,cell); meshes.insert(id,mesh);
        }
    }
    // Some one-way exits have no NAVM door triangle. Anchor those at the
    // nearest exterior walkable triangle centre and print the gap in game units.
    for door in [from,to] {
        if endpoints.contains_key(&door) {continue}
        let data=db.data(door)?; let fields=subrecords(&data);
        let mut c=Cur::new(field(&fields,b"DATA").ok_or("door lacks transform")?);
        let pos=c.vec3()?;
        let mut nearest=None;
        for (&id,m) in &meshes {
            if mesh_cell[&id]!=cell(door)? {continue}
            for (i,t) in m.tris.iter().enumerate() {
                let dist=(0..3).map(|axis|{
                    let centre=t.v.iter().map(|&v|m.verts[v as usize][axis]).sum::<f32>()/3.;
                    (centre-pos[axis]).powi(2)
                }).sum::<f32>();
                if nearest.is_none_or(|(best,_)|dist<best) {nearest=Some((dist,(id,i as u16)));}
            }
        }
        if let Some((dist,node))=nearest {println!("ROUTE-ANCHOR {door:08X} nearest triangle {},{} gap={:.1} units",node.0,node.1,dist.sqrt());endpoints.insert(door,Set::from([node]));}
    }
    let start=endpoints.get(&from).ok_or_else(||format!("no navmesh triangle for door {from:08X}"))?;
    let end=endpoints.get(&to).ok_or_else(||format!("no navmesh triangle for door {to:08X}"))?;
    let mut queue=VecDeque::new(); let mut prev=HashMap::new();
    for &node in start {queue.push_back(node); prev.insert(node,node);}
    while let Some(node @ (id,t))=queue.pop_front() {
        if end.contains(&node) {
            let mut path=vec![mesh_cell[&id]]; let mut step=node;
            while prev[&step]!=step {step=prev[&step];path.push(mesh_cell[&step.0]);}
            path.reverse();path.dedup();return Ok(path)
        }
        let m=&meshes[&id]; let tri=&m.tris[t as usize];
        for k in 0..3 {
            if tri.edge[k]<0 || m.broken.contains(&(t,k as u8)) {continue}
            let n=if tri.external(k) {
                let l=&m.links[tri.edge[k] as usize];
                if l.kind!=0 || !meshes.get(&l.mesh).is_some_and(|m|(l.tri as usize)<m.tris.len()) {continue}
                (l.mesh,l.tri)
            } else {(id,tri.edge[k] as u16)};
            if let std::collections::hash_map::Entry::Vacant(e)=prev.entry(n) {e.insert(node);queue.push_back(n);}
        }
    }
    Err("exterior door triangles disconnected inside search window".into())
}
fn route(db:&Db,quest:u32,s:&mut Slice)->R<()> {
    physical_anchors(db,s)?;
    if !db.edid(quest)?.eq_ignore_ascii_case("MS13") {return Ok(())}
    // Scope the named itinerary, including the Sanctum shortcut back outside.
    // Other quests use only their own reference/unique-actor anchor cells.
    let interior=|edid:&str| db.ix.interior_by_edid().get(edid).copied().ok_or_else(||format!("missing interior {edid}"));
    let shop=interior("RiverwoodRiverwoodTrader")?;
    let temple=interior("BleakFallsBarrow01")?;
    let sanctum=interior("BleakFallsBarrow02")?;
    s.cells.extend([shop,temple,sanctum]);
    let exits=|cell|->R<Vec<u32>>{
        let mut doors=Vec::new();
        for r in db.ix.placements(cell)? {if let Some(t)=r.teleport {if db.rec(t.door)?.world.is_some(){doors.push(t.door);}}}
        doors.sort();Ok(doors)
    };
    let shop_doors=exits(shop)?;
    for (label,a,b) in [("out",shop_doors.clone(),exits(temple)?),("return",exits(sanctum)?,shop_doors)] {
        let mut best=None;
        let mut errors=Vec::new();
        for &from in &a {for &to in &b {match outdoor_route(db,from,to) {
            Ok(path) if best.as_ref().is_none_or(|(_,_,p):&(u32,u32,Vec<u32>)|path.len()<p.len())=>best=Some((from,to,path)),
            Ok(_)=>{},Err(e)=>errors.push(e.to_string()),
        }}}
        let (from,to,path)=best.ok_or_else(||format!("{label} route {a:x?} -> {b:x?}: {errors:?}"))?;
        let names=path.iter().map(|&c|db.name(c)).collect::<R<Vec<_>>>()?;
        println!("ROUTE {label} {from:08X} -> {to:08X} {}",names.join(" > "));
        s.cells.extend(path);
    }
    Ok(())
}

// MergedIndex exposes CELL parents but not DIAL children. Read just the DIAL
// groups in contributor order, and accept only the actual winning INFO header.
fn info_parents(db:&Db)->R<BTreeMap<u32,u32>> {
    use kiln_formats::esm::{Plugin, Item};
    let mut parents=BTreeMap::new();
    for (i,p) in db.ix.order().plugins().iter().enumerate() {
        let file=Plugin::open(&db.ix.order().data_dir().join(&p.header.name))?;
        let mut group=None;
        file.walk(0,file.data.len(),&mut |item| match *item {
            Item::Group{kind:0,label,..}=>label==*b"DIAL",
            Item::Group{kind:7,label,end,..}=>{group=Some((u32::from_le_bytes(label),end));true}
            Item::Record(h) if h.tag==*b"INFO"=>{
                if let Some((parent,_))=group.filter(|(_,end)|h.offset<*end) {
                    if let Ok(Some(id))=db.ix.order().resolve(i,h.form) {
                        if db.rec(id.global).is_ok_and(|r|r.contributor==i && r.header.offset==h.offset) {
                            if let Ok(Some(d))=db.ix.order().resolve(i,parent) {parents.insert(id.global,d.global);}
                        }
                    }
                }
                false
            }
            _=>false,
        })?;
    }
    Ok(parents)
}
type VoiceKey=(String,u32,u8);
fn voice_index(db:&Db)->R<BTreeMap<VoiceKey,Set<String>>> {
    let mut paths=Set::new();
    for archive in &db.assets.archives.list {
        paths.extend(archive.names().filter(|p|p.starts_with("sound\\voice\\")).cloned());
    }
    let root=db.ix.order().data_dir();
    let mut dirs=vec![root.join("sound/voice")];
    while let Some(dir)=dirs.pop() {
        if !dir.is_dir() {continue}
        for entry in std::fs::read_dir(dir)? {
            let e=entry?; let path=e.path(); let kind=e.file_type()?;
            if kind.is_dir() {dirs.push(path);} else if kind.is_file() {
                paths.insert(path.strip_prefix(root)?.to_string_lossy().replace('/',"\\").to_lowercase());
            }
        }
    }
    let mut out=BTreeMap::new();
    for path in paths {
        let parts:Vec<_>=path.split('\\').collect();
        if parts.len()!=5 {continue}
        let Some((stem,ext))=parts[4].rsplit_once('.') else {continue};
        if !matches!(ext,"fuz"|"wav"|"xwm"|"lip") {continue}
        let mut suffix=stem.rsplit('_');
        let Some(n)=suffix.next().and_then(|s|s.parse().ok()) else {continue};
        let Some(id)=suffix.next().and_then(|s|u32::from_str_radix(s,16).ok()) else {continue};
        out.entry((parts[2].to_owned(),id,n)).or_insert_with(Set::new).insert(path);
    }
    Ok(out)
}
fn responses(db:&mut Db,id:u32,voices:&BTreeMap<VoiceKey,Set<String>>,scope:&str,s:&mut Slice)->R<()> {
    let mut src=id;
    let mut seen=Set::new();
    while seen.insert(src) {
        let data=db.data(src)?; let fields=subrecords(&data);
        let shared=db.linked(src,&fields,b"DNAM")?;
        if shared!=0 {println!("SHARED {id:08X} -> {}",db.name(shared)?);src=shared;continue}
        let r=db.rec(src)?;
        let owner=db.ix.resolve(r,r.header.form)?.ok_or("INFO owner")?;
        let plugin=owner.plugin.to_lowercase();
        let mut number=0;
        for (tag,b) in fields {
            if tag==*b"TRDT" {number=*b.get(12).ok_or("short TRDT")?;}
            if tag!=*b"NAM1" {continue}
            let text=db.local(src,b,"ilstrings")?;
            let mut audio=false; let mut lip=false; let mut files=Vec::new();
            for path in voices.get(&(plugin.clone(),owner.local,number)).into_iter().flatten() {
                let mut a=false;let mut l=false;
                if path.ends_with(".fuz") {
                    let buf=db.assets.read(path)?.ok_or("indexed voice missing")?;
                    if buf.get(..4)!=Some(b"FUZE") || num(&buf,4)?!=1 {return Err(format!("invalid FUZ {path}").into())}
                    let len=num(&buf,8)? as usize;
                    if 12+len>buf.len() {return Err(format!("short FUZ {path}").into())}
                    a=buf.len()>12+len;l=len>0;
                } else if path.ends_with(".lip"){l=true;}else{a=true;}
                audio|=a;lip|=l;files.push(format!("{path}(audio={a},lip={l})"));
            }
            println!("RESPONSE {scope} {id:08X}/{number} {text:?} {}",files.join(" "));
            inc(&mut s.counts,&format!("{scope}-response-lines"));
            if audio {inc(&mut s.counts,&format!("{scope}-voiced-lines"));}
            if lip {inc(&mut s.counts,&format!("{scope}-lip-lines"));}
        }
        return Ok(())
    }
    Err(format!("shared response cycle at {src:08X}").into())
}
fn dialogue(db:&mut Db,q:u32,s:&mut Slice)->R<()> {
    let voices=voice_index(db)?;
    let parents=info_parents(db)?;
    let edid=db.edid(q)?.to_lowercase();
    let mut family=Set::from([q]);
    for &f in &s.related {if db.edid(f)?.to_lowercase().starts_with(&edid){family.insert(f);}}
    let mut actors=Set::new();
    for qid in db.ids(b"QUST") {
        let data=db.data(qid)?;let fields=subrecords(&data);let mut alias=None;
        if family.contains(&qid) && q!=qid {println!("RELATED {}",db.name(qid)?);vmad(db,qid,&fields,s)?;}
        for (tag,b) in fields {
            match &tag {
                b"ALST"=>alias=Some(num(b,0)?),
                b"ALED"=>alias=None,
                b"ALUA"|b"ALFR" if alias.is_some()=>{
                    let id=db.link(qid,num(b,0)?)?;
                    if s.people.contains(&id) || (db.tag(id)==*b"ACHR" && s.people.contains(&db.linked(id,&subrecords(&db.data(id)?),b"NAME")?)) {
                        actors.insert((qid,alias.unwrap()));
                    }
                }
                _=>{}
            }
        }
    }
    let mut topic_quests=HashMap::new();let mut topics=Set::new();let mut scene_topics=Set::new();
    for id in db.ids(b"DIAL") {
        let data=db.data(id)?;let fields=subrecords(&data);
        topic_quests.insert(id,db.linked(id,&fields,b"QNAM")?);
    }
    for id in db.ids(b"SCEN") {
        let data=db.data(id)?;let fields=subrecords(&data);
        let owner=fields.iter().rev().find(|(t,_)|t==b"PNAM").map_or(Ok(0),|(_,b)|db.link(id,num(b,0)?))?;
        let actor=fields.iter().any(|(t,b)| t==b"ALID" && num(b,0).is_ok_and(|a|actors.contains(&(owner,a))));
        if !family.contains(&owner) && !actor {continue}
        let scope=if owner==q {"quest"}else if family.contains(&owner) {"related"} else {"speaker"};
        let name=db.name(id)?;
        println!("SCENE {scope} {name} owner={}",db.name(owner)?);
        inc(&mut s.counts,&format!("{scope}-scenes"));vmad(db,id,&fields,s)?;
        let mut phase=false;let mut phase_idx=0;let mut action=false;
        for (tag,b) in fields {
            match &tag {
                b"HNAM"=>{phase=!phase;if phase {println!("PHASE {name} {phase_idx}");phase_idx+=1;inc(&mut s.counts,&format!("{scope}-phases"));}}
                b"NAM0"=>println!("SCENE-NAME {:?}",latin1(b)),
                b"ANAM"=>{action=!b.is_empty();if action {println!("ACTION type={}",word(b,0)?);}}
                b"ALID"=>println!("SCENE-ALIAS {}",num(b,0)? as i32),
                b"SNAM"|b"ENAM" if action=>println!("ACTION-{} {:08X}",latin1(&tag),num(b,0)?),
                b"DATA"|b"PNAM" if action=>{let target=db.link(id,num(b,0)?)?;println!("ACTION-LINK {}",db.name(target)?);
                    if db.tag(target)==*b"DIAL" {scene_topics.insert(target);} else if db.tag(target)==*b"PACK"{s.packages.insert(target);}}
                b"CTDA"=>condition(id,b,"scene",&name,s)?,
                b"CIS1"|b"CIS2"=>println!("COND-STRING {}",latin1(b)),
                _=>{}
            }
        }
    }
    for (id,topic) in parents {
        let owner=topic_quests.get(&topic).copied().unwrap_or(0);
        let data=db.data(id)?;let fields=subrecords(&data);
        let mut explicit=s.people.contains(&db.linked(id,&fields,b"ANAM")?);
        let mut quest_condition=false;
        for (_,b) in fields.iter().filter(|(t,_)|t==b"CTDA") {
            let op=word(b,8)?;let raw=num(b,12)?;let target=||db.link(id,raw);
            match op {
                72 if b[0]&2==0=>explicit|=s.people.contains(&target()?),
                136 if b[0]&2==0=>explicit|=s.refs.contains(&target()?) && db.tag(target()?)==*b"ACHR",
                566=>explicit|=actors.contains(&(owner,raw)),
                56|58|59|79|543|629 if b[0]&2==0=>quest_condition|=target()?==q,
                _=>{}
            }
        }
        if !family.contains(&owner) && !explicit && !quest_condition && !scene_topics.contains(&topic) {continue}
        let scope=if owner==q {"quest"}else if family.contains(&owner) {"related"}else{"speaker"};
        if topics.insert(topic) {
            let td=db.data(topic)?;let tf=subrecords(&td);
            let prompt=field(&tf,b"FULL").map(|b|db.local(topic,b,"strings")).transpose()?.unwrap_or_default();
            println!("TOPIC {scope} {} owner={} branch={} {prompt:?}",db.name(topic)?,db.name(owner)?,db.name(db.linked(topic,&tf,b"BNAM")?)?);
            inc(&mut s.counts,&format!("{scope}-topics"));
        }
        let prompt=field(&fields,b"RNAM").map(|b|db.local(id,b,"strings")).transpose()?.unwrap_or_default();
        println!("INFO {scope} {id:08X} topic={topic:08X} speaker={} prompt={prompt:?}",db.name(db.linked(id,&fields,b"ANAM")?)?);
        inc(&mut s.counts,&format!("{scope}-infos"));
        for (t,b) in &fields {match t {
            b"CTDA"=>condition(id,b,&format!("{scope}-talk"),"INFO",s)?,
            b"CIS1"|b"CIS2"=>println!("COND-STRING {}",latin1(b)),
            b"TCLT"|b"TWAT"=>println!("INFO-LINK {}",db.name(db.link(id,num(b,0)?)?)?),
            _=>{}
        }}
        vmad(db,id,&fields,s)?;
        responses(db,id,&voices,scope,s)?;
    }
    for id in s.packages.clone() {
        let data=db.data(id)?;vmad(db,id,&subrecords(&data),s)?;
    }
    Ok(())
}

#[derive(Default)]
struct Content {
    inspected:Set<u32>,
    records:Set<Tag>,
    races:Set<u32>,
    npcs:Set<u32>,
    containers:Set<u32>,
    lists:Set<u32>,
    sound:Set<u32>,
    sound_files:BTreeMap<String,bool>,
    placements:Counts,
}

fn media(db:&Db,path:&str,dir:&str)->R<(String,bool)> {
    let normalized=kiln_formats::norm_path(path);
    let path=normalized.strip_prefix("data\\").unwrap_or(&normalized).to_owned();
    let mut candidates=vec![path.clone()];
    if !path.starts_with(&format!("{dir}\\")) {candidates.push(format!("{dir}\\{path}"));}
    for name in candidates.clone() {
        if name.ends_with(".wav") {candidates.push(format!("{}.xwm",&name[..name.len()-4]));}
    }
    for name in &candidates {if db.assets.contains(name)? {return Ok((name.clone(),true))}}
    Ok((candidates.join("|"),false))
}
fn sound(db:&Db,id:u32,c:&mut Content)->R<()> {
    if id==0 || !c.sound.insert(id) {return Ok(())}
    let tag=db.tag(id);c.records.insert(tag);
    let data=db.data(id)?; let fields=subrecords(&data);
    let name=db.name(id)?;
    println!("AUDIO-RECORD {name}");
    for (t,b) in fields {
        if matches!((&tag,&t),(b"SNDR",b"ANAM")|(b"MUST",b"ANAM"|b"BNAM")) {
            let p=latin1(b);if p.is_empty() {continue}
            let (path,exists)=media(db,&p,if tag==*b"MUST" {"music"} else {"sound"})?;
            println!("AUDIO-FILE {name} {path} exists={exists}");c.sound_files.insert(path,exists);
        }
        let stride=match (&tag,&t) {
            (b"MUSC",b"TNAM")|(b"MUST",b"SNAM")|(b"ASPC",b"SNAM"|b"RDAT"|b"BNAM")|
            (b"REGN",b"RDMO")|(b"SOUN",b"SDSC")|(b"SNDR",b"SNAM"|b"GNAM"|b"ONAM")=>4,
            (b"REGN",b"RDSA")=>12,_=>continue,
        };
        for entry in b.chunks(stride) {
            let next=db.link(id,num(entry,0)?)?;
            if next!=0 {println!("AUDIO-LINK {name} {} {}",latin1(&t),db.name(next)?);sound(db,next,c)?;}
        }
    }
    Ok(())
}
fn examine(db:&Db,id:u32,s:&mut Slice,c:&mut Content)->R<()> {
    if id==0 || !c.inspected.insert(id) {return Ok(())}
    let tag=db.tag(id);c.records.insert(tag);
    let data=db.data(id)?;let fields=subrecords(&data);
    vmad(db,id,&fields,s)?;
    match &tag {
        b"LVLI"|b"LVLN"=>{
            c.lists.insert(id);
            println!("LEVEL-LIST {} chance-none={} flags={} global={}",db.name(id)?,field(&fields,b"LVLD").and_then(|b|b.first()).unwrap_or(&0),
                field(&fields,b"LVLF").and_then(|b|b.first()).unwrap_or(&0),db.name(db.linked(id,&fields,b"LVLG")?)?);
            for (_,b) in fields.iter().filter(|(t,_)|t==b"LVLO") {
                let item=db.link(id,num(b,4)?)?;
                println!("LEVEL-ENTRY {} level={} {} x{}",db.name(id)?,word(b,0)?,db.name(item)?,word(b,8)?);
                examine(db,item,s,c)?;
            }
        }
        b"NPC_"|b"CONT"=>{
            if tag==*b"NPC_" {
                c.npcs.insert(id);
                let template=db.linked(id,&fields,b"TPLT")?;let race=db.linked(id,&fields,b"RNAM")?;
                let flags=field(&fields,b"ACBS").ok_or("NPC without ACBS")?;
                println!("ACTOR-BASE {} female={} declared-race={} template={} inherit={:04X} death-item={}",db.name(id)?,num(flags,0)?&1!=0,db.name(race)?,db.name(template)?,word(flags,18)?,db.name(db.linked(id,&fields,b"INAM")?)?);
                for (_,b) in fields.iter().filter(|(t,_)|t==b"PKID") {
                    let pkg=db.link(id,num(b,0)?)?;
                    println!("ACTOR-PACKAGE {id:08X} {}",db.name(pkg)?);
                    examine(db,pkg,s,c)?;
                }
                examine(db,template,s,c)?;
                if word(flags,18)?&1==0 || template==0 {examine(db,race,s,c)?;}
                examine(db,db.linked(id,&fields,b"INAM")?,s,c)?;
            } else {c.containers.insert(id);println!("CONTAINER {}",db.name(id)?);}
            for (_,b) in fields.iter().filter(|(t,_)|t==b"CNTO") {
                let item=db.link(id,num(b,0)?)?;
                println!("INVENTORY {} {} x{}",db.name(id)?,db.name(item)?,num(b,4)? as i32);
                examine(db,item,s,c)?;
            }
        }
        b"RACE"=>{
            c.races.insert(id);
            let mut graph=false;let mut sex="";
            for (t,b) in fields {match &t {
                b"MNAM"=>sex="male",b"FNAM"=>sex="female",b"NAM3"=>graph=true,b"NAM4"=>graph=false,
                b"ANAM"|b"MODL" if t==*b"ANAM" || graph=>{
                    let (p,exists)=media(db,&latin1(b),"meshes")?;
                    println!("RIG {} {sex} {} {p} exists={exists}",db.name(id)?,if graph {"behavior"} else {"skeleton"});
                }
                _=>{}
            }}
        }
        b"SOUN"|b"ASPC"=>sound(db,id,c)?,
        _=>{}
    }
    Ok(())
}
fn places(db:&Db,s:&mut Slice)->R<()> {
    let mut content=Content::default();let c= &mut content;
    let mut residents:BTreeMap<u32,Vec<u32>>=BTreeMap::new();
    for &pc in db.ix.persistent_cells.values() {
        for &id in db.ix.children(pc) {
            if !matches!(&db.tag(id),b"REFR"|b"ACHR"|b"PHZD"|b"PGRE") {continue}
            if let Some(cell)=ref_cell(db,id)? {if s.cells.contains(&cell) {residents.entry(cell).or_default().push(id);}}
        }
    }
    let xy:HashMap<_,_>=db.ix.cells().map(|((_,x,y),c)|(c.form,(x,y))).collect();
    for cell in s.cells.clone() {
        let data=db.data(cell)?;let fields=subrecords(&data);let cell_name=db.name(cell)?;
        let mut counts=Counts::new();
        for (t,b) in &fields {if matches!(t,b"XCAS"|b"XCMO"|b"XCLR") {
            for raw in b.chunks(4) {
                let id=db.link(cell,num(raw,0)?)?;
                println!("CELL-SOUND {cell_name} {} {}",latin1(t),db.name(id)?);sound(db,id,c)?;
            }
        }}
        let mut ids=db.ix.children(cell).to_vec();
        ids.extend(residents.remove(&cell).unwrap_or_default());ids.sort_unstable();ids.dedup();
        for id in ids {
            let tag=db.tag(id);c.records.insert(tag);
            if !matches!(&tag,b"REFR"|b"ACHR"|b"PHZD"|b"PGRE"|b"PMIS"|b"PARW"|b"PBAR"|b"PBEA"|b"PCON"|b"PFLA") {continue}
            let data=db.data(id)?;let fields=subrecords(&data);let base=db.linked(id,&fields,b"NAME")?;
            let typ=latin1(&db.tag(base));inc(&mut counts,&typ);inc(&mut c.placements,&typ);
            inc(&mut s.counts,"placements");vmad(db,id,&fields,s)?;
            if matches!(&db.tag(base),b"ACTI"|b"CONT"|b"DOOR"|b"NPC_"|b"LVLN"|b"TACT"|b"KEYM"|b"SOUN") || field(&fields,b"VMAD").is_some() {
                println!("PLACED {cell_name} {} {} flags={:08X}",db.name(id)?,db.name(base)?,db.rec(id)?.header.flags);
            }
            for (t,b) in &fields {match t {
                b"XTEL"=>{
                    let door=db.link(id,num(b,0)?)?;
                    println!("DOOR {cell_name} {id:08X} {} -> {door:08X} {}",db.name(base)?,db.name(ref_cell(db,door)?.unwrap_or(0))?);
                    inc(&mut s.counts,"teleport-ends");
                }
                b"XLOC"=>{
                    println!("LOCK {cell_name} {id:08X} level={} key={} flags={}",b[0],db.name(db.link(id,num(b,4)?)?)?,b[8]);
                    inc(&mut s.counts,"locks");
                }
                b"XLKR" if b.len()>=4=>{
                    let linked=db.link(id,num(b,b.len()-4)?)?;
                    println!("LINKED-REF {id:08X} -> {}",db.name(linked)?);
                }
                _=>{}
            }}
            examine(db,base,s,c)?;
        }
        inc(&mut s.counts,if xy.contains_key(&cell) {"exteriors"} else {"interiors"});
        let region=xy.get(&cell).map_or("interior".into(),|(x,y)|format!("({x},{y})"));
        println!("CELL {cell_name} {region} refs={} {}",counts.values().sum::<usize>(),summary(&counts));
    }
    for id in s.rewards.clone() {examine(db,id,s,c)?;}
    for id in s.packages.clone() {c.records.insert(db.tag(id));}
    for tag in [*b"CELL",*b"WRLD",*b"QUST",*b"INFO",*b"DIAL",*b"SCEN",*b"DLBR"] {c.records.insert(tag);}
    println!("BASE-TOTAL {}",summary(&c.placements));
    println!("CONTENT-TYPES {}",c.records.iter().map(|t|latin1(t)).collect::<Vec<_>>().join(" "));
    println!("CONTENT actors-and-templates={} races={} containers={} LVLN={} LVLI={} sound-records={} audio-files={} present={}",c.npcs.len(),c.races.len(),c.containers.len(),c.lists.iter().filter(|&&id|db.tag(id)==*b"LVLN").count(),c.lists.iter().filter(|&&id|db.tag(id)==*b"LVLI").count(),c.sound.len(),c.sound_files.len(),c.sound_files.values().filter(|&&v|v).count());
    Ok(())
}

fn main()->R<()> {
    let args:Vec<_>=std::env::args().skip(1).collect();
    if args.len()!=2 {return Err("usage: quest_survey <Skyrim Data> <quest EDID>".into())}
    let order=LoadOrder::open(Path::new(&args[0]))?;
    let ix=MergedIndex::build(&order)?;
    let assets=Archives::from_load_order(&order)?;
    println!("PROFILE {} plugins; index issues={} archive issues={}",order.plugins().len(),ix.issues.len(),assets.issues.len());
    let mut db=Db{ix:&ix,assets,tables:HashMap::new()};
    let mut found=None;
    for id in db.ids(b"QUST") {if db.edid(id)?.eq_ignore_ascii_case(&args[1]) {found=Some(id);break;}}
    let id=found.ok_or_else(||format!("unknown quest {}",args[1]))?;
    let mut slice=Slice::default();
    quest(&mut db,id,&mut slice)?;
    route(&db,id,&mut slice)?;
    dialogue(&mut db,id,&mut slice)?;
    places(&db,&mut slice)?;
    // More survey sections run before totals.
    for (scope,counts) in &slice.conditions {println!("CONDITIONS {scope} {}",summary(counts));}
    println!("TOTAL {}",summary(&slice.counts));
    Ok(())
}
