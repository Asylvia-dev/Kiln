use super::*;

#[derive(Debug)]
pub struct Item {
    /// Stored value, before any game-side valuation or enchantment calculation.
    pub value: i64,
    pub weight: Option<f32>,
    pub pickup_sound: Link,
    pub drop_sound: Link,
    pub details: ItemDetails,
}

#[derive(Debug)]
pub enum ItemDetails {
    Key,
}

impl Fields<'_> {
    // wbDefinitionsTES5.pas: RegisterRecordDef(KEYM), DATA is signed value + float weight.
    pub(super) fn item(&self) -> R<Item> {
        let b = self.required(b"DATA")?;
        size(b"DATA", b, &[8])?;
        Ok(Item {
            value: num(b, 0) as i32 as i64,
            weight: Some(float(b, 4)),
            pickup_sound: self.form(b"YNAM")?,
            drop_sound: self.form(b"ZNAM")?,
            details: ItemDetails::Key,
        })
    }
}
