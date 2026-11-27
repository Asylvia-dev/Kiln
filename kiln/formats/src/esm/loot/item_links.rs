//! Other form-bearing fields of the loot bases in wbDefinitionsTES5.pas:
//! wbGenericModel/wbTexturedModel, wbDEST, and WEAP/ARMO/SCRL art and sound links.
//! Sound definitions themselves belong to the sound reader.
use super::*;

impl Fields<'_> {
    pub(super) fn supporting_links(&self) -> R<Vec<SupportingLink>> {
        let mut links = Vec::new();
        let kind = &self.rec.header.tag;
        if matches!(kind, b"NPC_" | b"REFR" | b"ACHR") {
            return Ok(links);
        }
        for (subrecord, (tag, b)) in self.all.iter().enumerate() {
            let mut push = |offset| -> R<()> {
                let form = self.link(num(b, offset))?;
                links.push(SupportingLink {
                    tag: *tag,
                    subrecord,
                    offset,
                    form,
                });
                Ok(())
            };
            match (kind, tag) {
                (
                    b"WEAP",
                    b"BIDS" | b"BAMT" | b"EFSD" | b"INAM" | b"WNAM" | b"SNAM" | b"XNAM" | b"NAM7"
                    | b"TNAM" | b"UNAM" | b"NAM9" | b"NAM8",
                )
                | (b"ARMO", b"BIDS" | b"BAMT")
                | (b"SCRL", b"MDOB") => {
                    size(tag, b, &[4])?;
                    push(0)?;
                }
                (_, b"DSTD") => {
                    size(tag, b, &[20])?;
                    push(8)?;
                    push(12)?;
                }
                (_, b"MODS" | b"MO2S" | b"MO3S" | b"MO4S" | b"DMDS") => {
                    // Count, then repeated length-prefixed 3D name, TXST form and shape index.
                    let mut cur = crate::bin::Cur::new(b);
                    let eof = |e: crate::bin::Eof| EsmError(format!("{}: {e}", latin1(tag)));
                    let count = cur.u32_count(12).map_err(eof)?;
                    for _ in 0..count {
                        let length = cur.u32().map_err(eof)? as usize;
                        cur.skip(length).map_err(eof)?;
                        let offset = cur.p;
                        cur.skip(8).map_err(eof)?;
                        push(offset)?;
                    }
                    if cur.left() != 0 {
                        return Err(EsmError(format!(
                            "{} has trailing alternate texture bytes",
                            latin1(tag)
                        )));
                    }
                }
                _ => {}
            }
        }
        Ok(links)
    }
}
