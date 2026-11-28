mod support;

use std::{fs, process::Command};
use support::{group, record, Profile};

fn launch(profile: &Profile, active: &str, args: &[&str]) -> (Option<i32>, String) {
    let local = profile.0.join("Skyrim Special Edition");
    fs::create_dir_all(&local).unwrap();
    fs::write(local.join("plugins.txt"), active).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_kiln-app"))
        .env("LOCALAPPDATA", &profile.0)
        .arg("--data").arg(profile.0.join("Data")).args(args).output().unwrap();
    (output.status.code(), String::from_utf8(output.stderr).unwrap())
}

#[test]
fn unusable_plugin_orders_exit_cleanly_with_a_remedy() {
    let install = Profile::new();
    install.plugin("Skyrim.esm", 1, &[], &[]);
    install.plugin("Needs.esp", 0, &["Master.esp"], &[]);
    install.plugin("Master.esp", 0, &[], &[]);
    fs::write(install.0.join("Data/Short.esp"), [0; 24]).unwrap();
    for (list, plugin, cause) in [
        ("*Needs.esp", "Needs.esp", "missing or inactive Master.esp"),
        ("*Needs.esp\n*Master.esp", "Needs.esp", "later plugin Master.esp"),
        ("*Short.esp", "Short.esp", "invalid TES4"),
    ] {
        let (status, error) = launch(&install, list, &[]);
        assert_eq!(status, Some(1), "{error}");
        assert!(error.contains(plugin) && error.contains(cause) && error.contains("disable"), "{error}");
        assert!(!error.contains("panicked"), "{error}");
    }
}

#[test]
fn bad_install_exits_with_repair_instructions_in_early_and_static_modes() {
    let p = Profile::new();
    p.plugin("Skyrim.esm", 1, &[], &[]);
    p.plugin("Broken.esp", 0, &["Gone.esm"], &[]);
    for args in [["--road-trip-views"].as_slice(), &["--sound"], &["--whiterun-view"]] {
        let (status, error) = launch(&p, "*Broken.esp", args);
        assert_eq!(status, Some(1), "{error}");
        assert!(error.contains("Gone.esm") && error.contains("repair"), "{error}");
    }
    for args in [vec![], vec!["--walk"]] {
        let (status, error) = launch(&p, "", &args);
        assert_eq!(status, Some(1), "{error}");
        assert!(error.contains("no Tamriel") && error.contains("repair"), "{error}");
    }
}

#[test]
fn combat_checks_report_the_missing_content_in_a_minimal_install() {
    let install = Profile::new();
    let world = record(b"WRLD", 0, 0x3c, &support::field(b"EDID", b"Tamriel\0"));
    install.plugin("Skyrim.esm", 1, &[], &group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    for (mode, content) in [("--fight", "skeleton"), ("--player", "skeleton"),
        ("--cast", "skeleton"), ("--magic", "Fireball")] {
        let (status, error) = launch(&install, "", &[mode]);
        assert_eq!(status, Some(1), "{mode}: {error}");
        assert!(error.contains(content) && error.contains("repair"), "{mode}: {error}");
        assert!(!error.contains("panicked"), "{mode}: {error}");
    }
}

#[test]
fn region_check_failure_names_the_check_and_its_finding() {
    let install = Profile::new();
    let world = record(b"WRLD", 0, 0x3c, &support::field(b"EDID", b"Tamriel\0"));
    install.plugin("Skyrim.esm", 1, &[], &group(u32::from_le_bytes(*b"WRLD"), 0, &world));
    let (status, error) = launch(&install, "", &["--region-check", "0", "0"]);
    assert_eq!(status, Some(1), "{error}");
    assert!(error.lines().any(|line| line.starts_with("FAIL exterior region check: no authored Tamriel LAND")), "{error}");
    assert!(!error.contains("repair"), "{error}");
}

#[test]
fn startup_warns_once_for_a_missing_active_plugin() {
    let install = Profile::new();
    install.plugin("Skyrim.esm", 1, &[], &[]);
    let (_, error) = launch(&install, "*Absent.esp\n*ABSENT.ESP\nInactive.esp", &[]);
    assert_eq!(error.matches("listed plugins missing from Data (skipped): Absent.esp").count(), 1);
    assert!(!error.contains("Inactive.esp"));
    assert!(error.contains("no Tamriel")); // The missing optional plugin did not stop startup.
}

#[test]
fn startup_reports_the_number_and_source_of_index_issues() {
    let install = Profile::new();
    install.plugin("Skyrim.esm", 1, &[], &[]);
    let records: Vec<_> = (0x800..0x806).flat_map(|id| record(b"STAT", 0, 0x01000000 | id, b"?")).collect();
    install.plugin("Broken.esp", 0, &["Skyrim.esm"], &group(u32::from_le_bytes(*b"STAT"), 0, &records));
    let index = kiln_formats::esm::MergedIndex::build(&install.order("*Broken.esp")).unwrap();
    let (status, error) = launch(&install, "*Broken.esp", &[]);
    assert_eq!(status, Some(1), "{error}"); // The miniature profile has no Tamriel.
    let total = index.issues.len();
    assert!(total > 3 && error.contains(&format!("{total} record issues")), "{error}");
    assert!(index.issues[..3].iter().all(|issue| error.contains(issue)), "{error}");
    assert!(error.contains(&format!("{} more record issues", total - 3)), "{error}");
    assert_eq!(error.matches("Broken.esp STAT").count(), 3, "{error}");
}
