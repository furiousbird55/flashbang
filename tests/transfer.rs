use flashbang::flash::{Stage, copy_to_file};
use flashbang::images::inspect_image;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::Command;

struct Sandbox(PathBuf);

impl Sandbox {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("flashbang-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sync_precedes_verification_and_success() {
    let tmp = Sandbox::new("copy");
    let path = tmp.0.join("source");
    let dest = tmp.0.join("output");
    fs::write(&path, vec![42; 1_048_579]).unwrap();
    let mut stages = Vec::new();
    copy_to_file(&inspect_image(&path).unwrap(), &dest, true, |event| {
        assert_eq!(event.percent() == 100, event.stage == Stage::Finished);
        stages.push(event.stage);
    })
    .unwrap();
    stages.dedup();
    assert_eq!(
        stages,
        [
            Stage::Writing,
            Stage::Syncing,
            Stage::Verifying,
            Stage::Finished
        ]
    );
    assert_eq!(fs::read(path).unwrap(), fs::read(dest).unwrap());
}

#[test]
fn copy_refuses_existing_paths_and_changed_images() {
    let tmp = Sandbox::new("changed");
    let path = tmp.0.join("source");
    let dest = tmp.0.join("output");
    fs::write(&path, b"").unwrap();
    assert!(inspect_image(&path).is_err());
    fs::write(&path, b"original").unwrap();
    let image = inspect_image(&path).unwrap();
    assert!(copy_to_file(&image, &path, false, |_| {}).is_err());
    symlink(&path, &dest).unwrap();
    assert!(copy_to_file(&image, &dest, false, |_| {}).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
    fs::remove_file(&dest).unwrap();
    fs::rename(&path, tmp.0.join("old")).unwrap();
    fs::write(&path, b"replaced").unwrap();
    assert!(copy_to_file(&image, &dest, false, |_| {}).is_err());
    assert!(!dest.exists());
}

#[test]
fn corruption_during_sync_is_detected() {
    let tmp = Sandbox::new("verify");
    let path = tmp.0.join("source");
    let dest = tmp.0.join("output");
    fs::write(&path, b"original").unwrap();
    let err = copy_to_file(&inspect_image(&path).unwrap(), &dest, true, |event| {
        if event.stage == Stage::Verifying {
            fs::write(&dest, b"originaL").unwrap();
        }
        assert_ne!(event.stage, Stage::Finished);
    })
    .unwrap_err();
    assert!(err.contains("byte 7"));
}

#[test]
fn cli_refuses_unconfirmed_or_ambiguous_writes() {
    let tmp = Sandbox::new("args");
    let path = tmp.0.join("image");
    fs::write(&path, b"original").unwrap();
    for flags in [
        &["--write-device", "/dev/nonexistent"][..],
        &[
            "--write-device",
            "/dev/nonexistent",
            "--yes",
            "--copy-to",
            "other",
        ],
        &["--verify"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_flashbang"))
            .current_dir(&tmp.0)
            .arg(&path)
            .args(flags)
            .output()
            .unwrap();
        assert!(!result.status.success());
        assert!(!tmp.0.join("other").exists());
    }
}

#[test]
fn helper_rechecks_the_image_after_authentication() {
    let tmp = Sandbox::new("auth");
    let path = tmp.0.join("image");
    fs::write(&path, b"before").unwrap();
    let stamp = inspect_image(&path).unwrap().stamp();
    fs::rename(&path, tmp.0.join("old")).unwrap();
    fs::write(&path, b"after!").unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_flashbang"))
        .args(["--gui", "1", "4096", &stamp])
        .args(["--write-device", "/dev/nonexistent", "--yes"])
        .stdin(fs::File::open(&path).unwrap())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("Image changed"));
}
