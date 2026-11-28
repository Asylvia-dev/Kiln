#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use fixture::{group, record};
use kiln_formats::esm::{actor, MergedIndex, G_TOP};
use profile::{field, Profile};

#[test]
fn actor_zone_resolves_override_links_and_preserves_absent_level_limits() {
    let p = Profile::new();
    let zone = 0x900;
    let loc: u32 = 0x901;
    let top = |tag: &[u8; 4], records: &[u8]| group(u32::from_le_bytes(*tag), G_TOP, records);
    let original_zones = [
        record(b"ECZN", 0, zone, &[]),
        record(b"ECZN", 0, 0x902, &field(b"DATA", &[0; 8])),
    ]
    .concat();
    let original = [
        top(b"ECZN", &original_zones),
        top(
            b"LCTN",
            &record(b"LCTN", 0, loc, &field(b"EDID", b"Home\0")),
        ),
    ]
    .concat();
    p.plugin("Skyrim.esm", 1, &[], &original);
    let data = [
        0x0100_0800u32.to_le_bytes(),
        loc.to_le_bytes(),
        [0xfe, 3, 5, 80],
    ]
    .concat();
    let fields = [field(b"EDID", b"Town\0"), field(b"DATA", &data)].concat();
    let patch = [
        top(b"ECZN", &record(b"ECZN", 0, zone, &fields)),
        top(b"FACT", &record(b"FACT", 0, 0x0100_0800, &[])),
    ]
    .concat();
    p.plugin("Patch.esl", 0x201, &["Skyrim.esm"], &patch);
    let ix = MergedIndex::build(&p.order("*Patch.esl")).unwrap();
    let result = actor::zone(&ix, zone).unwrap();
    assert!(result.audit.issues.is_empty(), "{:?}", result.audit.issues);
    let value = result.value;
    assert_eq!(value.editor_id.as_deref(), Some("Town"));
    assert_eq!(
        (value.owner, value.location),
        (Some(0xfe00_0800), Some(loc))
    );
    assert_eq!(
        (value.rank, value.min_level, value.max_level),
        (Some(-2), Some(3), Some(80))
    );
    let flags = value.flags.unwrap();
    assert!(flags.never_resets() && flags.disable_combat_boundary());
    assert!(!flags.match_pc_below_minimum_level());

    let short = actor::zone(&ix, 0x902).unwrap();
    assert!(short.audit.issues.is_empty());
    let value = short.value;
    assert_eq!((value.owner, value.location), (None, None));
    assert_eq!(
        (value.rank, value.min_level, value.flags, value.max_level),
        (None, None, None, None)
    );
}
