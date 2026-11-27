#[path = "support/order_records.rs"]
mod fixture;
#[path = "support/order_profile.rs"]
mod profile;

use kiln_formats::esm::MergedIndex;
use profile::Profile;

#[test]
fn streaming_thread_owns_its_snapshot() {
    let profile = Profile::new();
    profile.plugin("Skyrim.esm", 1, &[], &fixture::group(0, 0, &[]));
    let index = std::sync::Arc::new(MergedIndex::build(&profile.order("")).unwrap());
    let worker = index.clone();
    assert_eq!(std::thread::spawn(move || worker.order().plugins().len()).join().unwrap(), 1);
    assert!(index.issues.is_empty());
}
