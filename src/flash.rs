use crate::devices::{Disk, FlashDecision, discover_disks};
use crate::images::ImageFile;
use crate::writer;
use serde::{Deserialize, Serialize};
use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Preparing,
    Writing,
    Syncing,
    Verifying,
    Finished,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Preparing => "Unmounting volumes",
            Self::Writing => "Writing image",
            Self::Syncing => "Syncing to disk",
            Self::Verifying => "Verifying image",
            Self::Finished => "Finished",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Progress {
    pub stage: Stage,
    pub done: u64,
    pub total: u64,
    pub bytes_per_second: u64,
}

impl Progress {
    pub fn percent(self) -> u64 {
        match self.stage {
            Stage::Finished => 100,
            Stage::Syncing => 99,
            _ => ((self.done as u128 * 100 / self.total.max(1) as u128) as u64).min(99),
        }
    }
}

struct Reporter<F> {
    emit: F,
    total: u64,
    started: Instant,
    last: Instant,
}

impl<F: FnMut(Progress)> Reporter<F> {
    fn new(total: u64, emit: F) -> Self {
        let now = Instant::now();
        Self {
            total,
            emit,
            started: now,
            last: now,
        }
    }

    fn stage(&mut self, stage: Stage) {
        self.started = Instant::now();
        self.last = self.started;
        (self.emit)(Progress {
            stage,
            done: if matches!(stage, Stage::Syncing | Stage::Finished) {
                self.total
            } else {
                0
            },
            total: self.total,
            bytes_per_second: 0,
        });
    }

    fn update(&mut self, stage: Stage, done: u64) {
        let now = Instant::now();
        if now.duration_since(self.last) >= Duration::from_millis(125) {
            self.last = now;
            (self.emit)(Progress {
                stage,
                done,
                total: self.total,
                bytes_per_second: (done as f64 / now.duration_since(self.started).as_secs_f64())
                    as u64,
            });
        }
    }
}

pub fn copy_to_file(
    image: &ImageFile,
    path: &Path,
    verify: bool,
    emit: impl FnMut(Progress),
) -> Result<(), String> {
    let source = image.open_checked()?;
    // Even when invoked via sudo, never truncate a device, symlink or existing file.
    let target = OpenOptions::new()
        .create_new(true)
        .mode(0o600)
        .write(true)
        .read(verify)
        .open(path)
        .map_err(|e| format!("Choose a new output file: {e}"))?;
    transfer(
        image,
        source,
        target,
        verify,
        Reporter::new(image.size_bytes, emit),
    )
}

pub struct Target<'a> {
    pub path: &'a str,
    pub sequence: Option<u64>,
    pub size: Option<u64>,
}

pub fn flash_device(
    image: &ImageFile,
    source: File,
    target: Target<'_>,
    verify: bool,
    emit: impl FnMut(Progress),
) -> Result<(), String> {
    image.check(&source)?;
    let disk = find_disk(target.path)?;
    let decision = disk.decision(Some(image.size_bytes));
    if !decision.allowed() {
        return Err(decision.label().into());
    }
    let seq = target
        .sequence
        .or(disk.sequence)
        .ok_or("Missing disk sequence")?;
    disk.check_sequence(seq)?;
    if target.size.is_some_and(|size| size != disk.size) {
        return Err("The drive capacity changed. Refresh and try again.".into());
    }
    let mut reporter = Reporter::new(image.size_bytes, emit);
    if decision == FlashDecision::Unmount {
        reporter.stage(Stage::Preparing);
        // Keep the source open throughout. A normal unmount must succeed even
        // when the user selected an image stored on the target itself.
        for (device, _) in disk.mounts() {
            disk.check_sequence(seq)?;
            let output = Command::new("/usr/bin/umount")
                .args(["--internal-only", "--", device])
                .output()
                .map_err(|e| format!("Cannot run umount: {e}"))?;
            if !output.status.success() {
                return Err(format!(
                    "Close files on {device} and retry. {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ));
            }
        }
        let refreshed = find_disk(target.path)?;
        refreshed.check_sequence(seq)?;
        if refreshed.decision(Some(image.size_bytes)) != FlashDecision::Ready
            || refreshed.number != disk.number
            || refreshed.size != disk.size
        {
            return Err("Drive changed or is still in use. Refresh and try again.".into());
        }
    }
    let device = open_device(&disk, seq, verify)?;
    transfer(image, source, device, verify, reporter)
}

fn find_disk(path: &str) -> Result<Disk, String> {
    discover_disks()?
        .into_iter()
        .find(|disk| disk.path == path)
        .ok_or_else(|| format!("{path} was not found. Refresh the drive list."))
}

fn open_device(disk: &Disk, expected: u64, verify: bool) -> Result<File, String> {
    let mut file = OpenOptions::new()
        .read(verify)
        .write(true)
        .custom_flags(libc::O_EXCL | libc::O_NOFOLLOW)
        .open(&disk.path)
        .map_err(|e| format!("Cannot exclusively open {}: {e}", disk.path))?;
    let metadata = file.metadata().map_err(|e| e.to_string())?;
    let dev = metadata.rdev();
    let number = format!("{}:{}", libc::major(dev), libc::minor(dev));
    if !metadata.file_type().is_block_device() || number != disk.number {
        return Err("Target is not the selected block device.".into());
    }
    let mut seq = 0u64;
    // SAFETY: Linux BLKGETDISKSEQ writes one u64 to our live output pointer.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), libc::_IOR::<u64>(0x12, 128), &mut seq) };
    if result < 0 {
        return Err(format!(
            "Cannot confirm drive identity: {}",
            io::Error::last_os_error()
        ));
    }
    if seq != expected || file.seek(SeekFrom::End(0)).map_err(|e| e.to_string())? != disk.size {
        return Err("Drive changed before writing. Refresh and try again.".into());
    }
    file.rewind().map_err(|e| e.to_string())?;
    Ok(file)
}

fn transfer(
    image: &ImageFile,
    mut source: File,
    mut target: File,
    verify: bool,
    mut reporter: Reporter<impl FnMut(Progress)>,
) -> Result<(), String> {
    source.rewind().map_err(|e| e.to_string())?;
    image.check(&source)?;
    let mut buffer = vec![0; writer::CHUNK];
    reporter.stage(Stage::Writing);
    writer::copy(&source, &target, image.size_bytes, &mut buffer, |done| {
        reporter.update(Stage::Writing, done)
    })?;
    reporter.stage(Stage::Syncing);
    target
        .sync_all()
        .map_err(|e| format!("Cannot sync target: {e}"))?;
    image.check(&source)?;

    if verify {
        reporter.stage(Stage::Verifying);
        if target
            .metadata()
            .map_err(|e| e.to_string())?
            .file_type()
            .is_block_device()
        {
            // SAFETY: Linux BLKFLSBUF takes no pointer. Invalidate the block
            // cache after fsync so the comparison reads back from the device.
            if unsafe { libc::ioctl(target.as_raw_fd(), libc::_IO(0x12, 97), 0) } < 0 {
                return Err(format!(
                    "Cannot clear drive cache for verification: {}",
                    io::Error::last_os_error()
                ));
            }
        }
        source.rewind().map_err(|e| e.to_string())?;
        target.rewind().map_err(|e| e.to_string())?;
        // Reuse the write allocation for two smaller readback buffers.
        let scratch = &mut buffer[..2 * writer::VERIFY_CHUNK];
        writer::compare(&source, &target, image.size_bytes, scratch, |done| {
            reporter.update(Stage::Verifying, done)
        })?;
        image.check(&source)?;
    }
    reporter.stage(Stage::Finished);
    Ok(())
}
