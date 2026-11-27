//! Coverage of xEdit's Skyrim subrecords for the loot projection. XXXX framing
//! is consumed by subrecords(). Cardinality applies even to intentionally skipped data.
use crate::bin::latin1;
use std::{collections::HashMap, fmt};

type Tag = [u8; 4];

#[derive(Clone, Copy, Debug, Eq, Ord, PartialOrd, PartialEq)]
pub enum TagIssue {
    Unknown(Tag),
    Repeated(Tag),
}
impl fmt::Display for TagIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (why, t) = match self {
            Self::Unknown(t) => ("unclassified", t),
            Self::Repeated(t) => ("unexpected repeated", t),
        };
        write!(f, "{why} {}", latin1(t))
    }
}

#[derive(Clone, Copy)]
enum Cardinality {
    One,
    Many,
    Per(Tag),
}
use Cardinality::*;

fn item(k: &Tag) -> bool {
    matches!(
        k,
        b"WEAP"
            | b"ARMO"
            | b"AMMO"
            | b"KEYM"
            | b"MISC"
            | b"BOOK"
            | b"SLGM"
            | b"ALCH"
            | b"INGR"
            | b"SCRL"
    )
}

// These tags supply loot values, translated supporting links, or preserved raw fields.
fn consumed(k: &Tag, t: &Tag) -> Option<Cardinality> {
    Some(match (k, t) {
        (_, b"EDID" | b"FULL" | b"KSIZ" | b"KWDA" | b"VMAD" | b"CITC") => One,
        (_, b"CTDA") => Many,
        (_, b"CIS1" | b"CIS2") => Per(*b"CTDA"),
        (b"LVLI" | b"LVLN", b"LVLD" | b"LVLF" | b"LVLG" | b"LLCT") => One,
        (b"LVLI" | b"LVLN", b"LVLO") => Many,
        (b"LVLI" | b"LVLN", b"COED") => Per(*b"LVLO"),
        (b"CONT" | b"NPC_", b"CNTO") => Many,
        (b"CONT" | b"NPC_", b"COED") => Per(*b"CNTO"),
        (b"CONT" | b"NPC_", b"COCT") | (b"CONT", b"DATA" | b"SNAM" | b"QNAM") => One,
        (b"NPC_", b"ACBS" | b"TPLT") => One,
        (b"NPC_", b"SNAM") | (b"FLST", b"LNAM") | (b"FACT", b"XNAM" | b"RNAM") => Many,
        (b"FACT", b"MNAM" | b"FNAM" | b"INAM") => Per(*b"RNAM"),
        (
            b"FACT",
            b"DATA" | b"VEND" | b"VENC" | b"JAIL" | b"WAIT" | b"STOL" | b"PLCN" | b"CRGR" | b"JOUT"
            | b"PLVD" | b"VENV",
        )
        | (b"FACT", b"CRVA")
        | (b"ARMO", b"BODT" | b"BOD2" | b"EAMT")
        | (b"CELL", b"XOWN" | b"XRNK")
        | (b"GLOB", b"FNAM" | b"FLTV")
        | (b"KYWD", b"CNAM")
        | (b"REFR" | b"ACHR", b"XLOC" | b"XOWN" | b"XRNK") => One,
        (_, b"DATA" | b"YNAM" | b"ZNAM" | b"ETYP" | b"EITM") if item(k) => One,
        (
            b"WEAP",
            b"DNAM" | b"EAMT" | b"CRDT" | b"CNAM" | b"EFSD" | b"INAM" | b"WNAM" | b"SNAM" | b"XNAM"
            | b"NAM7" | b"TNAM" | b"UNAM" | b"NAM9" | b"NAM8" | b"MO3S",
        )
        | (b"WEAP" | b"ARMO", b"BAMT" | b"BIDS")
        | (b"ARMO", b"DNAM" | b"RNAM" | b"TNAM" | b"MO2S" | b"MO4S")
        | (b"SLGM", b"SOUL" | b"SLCP" | b"NAM0")
        | (b"SCRL", b"SPIT" | b"MDOB")
        | (b"BOOK", b"INAM" | b"DESC" | b"CNAM")
        | (b"ALCH" | b"INGR", b"ENIT") => One,
        (b"ARMO", b"MODL") | (b"ALCH" | b"INGR" | b"SCRL", b"EFID") => Many,
        (b"ALCH" | b"INGR" | b"SCRL", b"EFIT") => Per(*b"EFID"),
        (_, b"MODS") if item(k) || matches!(k, b"CONT" | b"LVLN") => One,
        (_, b"DSTD") if item(k) || k == b"CONT" => Many,
        (_, b"DMDS") if item(k) || k == b"CONT" => Per(*b"DSTD"),
        _ => return None,
    })
}

// Fields intentionally outside this projection, grouped by the system that uses them.
fn ignored(k: &Tag, t: &Tag) -> Option<Cardinality> {
    Some(match (k, t) {
        // Bounds, meshes, icons, editor art and destruction-stage presentation.
        (_, b"OBND") if item(k) || matches!(k, b"CONT" | b"NPC_" | b"LVLI" | b"LVLN") => One,
        (_, b"MODL" | b"MODT" | b"MODF") if item(k) || matches!(k, b"LVLN" | b"CONT") => One,
        (_, b"ICON" | b"MICO" | b"DEST") if item(k) || k == b"CONT" => One,
        (_, b"DMDL" | b"DMDT" | b"DSTF") if item(k) || matches!(k, b"CONT" | b"NPC_") => {
            Per(*b"DSTD")
        }
        (b"ARMO", b"MOD2" | b"MOD4" | b"MO2T" | b"MO4T" | b"ICO2" | b"MIC2" | b"BMCT")
        | (b"WEAP", b"MOD3" | b"MO3T" | b"NNAM" | b"VNAM") => One,
        // Display descriptions and short names; the book reader consumes its text.
        (b"ARMO" | b"WEAP" | b"AMMO" | b"SCRL" | b"ALCH", b"DESC") | (b"AMMO", b"ONAM") => One,
        // The cell reader only needs ownership. Grid, lighting, regions, water,
        // visibility, lock list, image space, encounters and acoustics belong to world readers.
        (
            b"CELL",
            b"DATA" | b"LNAM" | b"LTMP" | b"MHDT" | b"TVDT" | b"XCAS" | b"XCCM" | b"XCIM" | b"XCLC"
            | b"XCLL" | b"XCLR" | b"XCLW" | b"XCMO" | b"XCWT" | b"XEZN" | b"XILL" | b"XLCN"
            | b"XNAM" | b"XWCN" | b"XWCS" | b"XWCU" | b"XWEM",
        ) => One,
        // Actor appearance, packages, combat, spells, sounds, death items and outfits.
        (
            b"NPC_",
            b"AIDT" | b"ANAM" | b"ATKR" | b"CNAM" | b"CRIF" | b"CSCR" | b"DATA" | b"DEST" | b"DNAM"
            | b"DOFT" | b"DPLT" | b"ECOR" | b"FTST" | b"GNAM" | b"GWOR" | b"HCLF" | b"INAM"
            | b"NAM5" | b"NAM6" | b"NAM7" | b"NAM8" | b"NAM9" | b"NAMA" | b"OCOR" | b"PRKZ"
            | b"QNAM" | b"RNAM" | b"SHRT" | b"SOFT" | b"SPCT" | b"SPOR" | b"VTCK" | b"WNAM"
            | b"ZNAM",
        ) => One,
        (
            b"NPC_",
            b"ATKD" | b"CSDT" | b"CSDI" | b"DSTD" | b"PKID" | b"PNAM" | b"PRKR" | b"SPLO" | b"TINI",
        ) => Many,
        (b"NPC_", b"ATKE") => Per(*b"ATKD"),
        (b"NPC_", b"CSDC") => Per(*b"CSDI"),
        (b"NPC_", b"TIAS" | b"TINC" | b"TINV") => Per(*b"TINI"),
        // Placement, activation parents, links, patrol packages and world/render data.
        (b"REFR" | b"ACHR", b"XAPR" | b"XLKR" | b"XLRM" | b"XPWR" | b"PDTO") => Many,
        (
            b"REFR" | b"ACHR",
            b"DATA" | b"INAM" | b"NAME" | b"XAPD" | b"XESP" | b"XEZN" | b"XIS2" | b"XLCM" | b"XLCN"
            | b"XLRL" | b"XLRT" | b"XPPA" | b"XPRD" | b"XRGB" | b"XRGD" | b"XSCL",
        ) => One,
        (b"ACHR", b"XHOR") => One,
        (
            b"REFR",
            b"FNAM" | b"LNAM" | b"ONAM" | b"SCHR" | b"SCTX" | b"TNAM" | b"XACT" | b"XALP" | b"XATR"
            | b"XCNT" | b"XCVL" | b"XCZA" | b"XCZC" | b"XEMI" | b"XFVC" | b"XHTW" | b"XLIB"
            | b"XLIG" | b"XLTW" | b"XMBO" | b"XMBP" | b"XMBR" | b"XMRK" | b"XNDP" | b"XOCP"
            | b"XPOD" | b"XPRM" | b"XRDS" | b"XRMR" | b"XSPC" | b"XTEL" | b"XTNM" | b"XTRI"
            | b"XWCN" | b"XWCU",
        ) => One,
        _ => return None,
    })
}

pub(super) fn inspect(k: &Tag, fields: &[(Tag, &[u8])], report: &mut impl FnMut(TagIssue)) {
    let mut last = HashMap::new();
    for (i, (t, _)) in fields.iter().enumerate() {
        let previous = last.insert(*t, i);
        match consumed(k, t).or_else(|| ignored(k, t)) {
            None => report(TagIssue::Unknown(*t)),
            Some(One) if previous.is_some() => report(TagIssue::Repeated(*t)),
            Some(Per(parent)) if previous.is_some() && previous >= last.get(&parent).copied() => {
                report(TagIssue::Repeated(*t))
            }
            _ => {}
        }
    }
}
