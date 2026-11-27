#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use kiln_formats::esm::MergedIndex;
use profile::Profile;

#[test]
fn session_ids_round_trip_through_their_owners() {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &[]);
    profile.plugin("Light.esl", 0x201, &["Skyrim.esm"], &[]);
    profile.plugin("Patch.esp", 0, &["Light.esl", "Skyrim.esm"], &[]);
    let order = profile.order("*Light.esl\n*Patch.esp");
    for (name, local) in [("Skyrim.esm", 0x3c), ("Patch.esp", 0xff_ffff), ("Light.esl", 0xfff)] {
        let form = order.form(name, local).unwrap();
        let saved = order.identity(form.global).unwrap();
        assert_eq!(saved, form.identity());
        assert_eq!(saved.global(&order).unwrap(), form.global);
    }
    assert_eq!(order.identity(0xfe00_0fff), order.identity(order.resolve(2, 0xfff).unwrap().unwrap().global));
    for unknown in [0, 0x0200_0800, 0xfe00_1800, 0xff00_0800] {
        assert!(order.identity(unknown).is_none());
    }
}

#[test]
fn streaming_thread_owns_its_snapshot() {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &fixture::group(0, 0, &[]));
    let index = std::sync::Arc::new(MergedIndex::build(&profile.order("")).unwrap());
    let worker = index.clone();
    assert_eq!(std::thread::spawn(move || worker.order().plugins().len()).join().unwrap(), 1);
    assert!(index.issues.is_empty());
}
