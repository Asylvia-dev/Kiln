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
    if version!=5 {return Err(format!("{context} unsupported VMAD {version}").into())}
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
        79=>"GetQuestVariable", 99=>"GetHeadingAngle", 180=>"GetDetectionLevel", 230=>"GetInCellParam",
        247=>"GetIsUsedItemType", 365=>"GetIsCurrentPackage", 448=>"GetInCurrentLoc", 566=>"GetIsAliasRef",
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
    // More survey sections run before totals.
    for (scope,counts) in &slice.conditions {println!("CONDITIONS {scope} {}",summary(counts));}
    println!("TOTAL {}",summary(&slice.counts));
    Ok(())
}
