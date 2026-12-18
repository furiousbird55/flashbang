use flashbang::devices::discover_disks;
use flashbang::flash::{Progress, Target, copy_to_file, flash_device};
use flashbang::format::format_size;
use flashbang::images::{ImageFile, inspect_image};
use std::env;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "flashbang [IMAGE]
flashbang IMAGE --copy-to NEW_FILE [--verify]
flashbang IMAGE --write-device /dev/DEVICE --yes [--verify]

With no output option, only list drives and check readiness.
Writing to a device destroys its contents.";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let mut image = None;
    let mut output = None;
    let mut device = None;
    let mut yes = false;
    let mut verify = false;
    let mut expected = None;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("-h" | "--help") => {
                println!("{USAGE}");
                return Ok(());
            }
            Some("--yes" | "-y") => yes = true,
            Some("--verify") => verify = true,
            Some("--copy-to") if output.is_none() => {
                output = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            Some("--write-device") if device.is_none() => {
                device = Some(args.next().ok_or(USAGE)?.into_string().map_err(|_| USAGE)?);
            }
            Some("--gui") if expected.is_none() => {
                let mut number = || args.next()?.to_str()?.parse::<u64>().ok();
                expected = Some((
                    number().ok_or(USAGE)?,
                    number().ok_or(USAGE)?,
                    args.next().ok_or(USAGE)?.into_string().map_err(|_| USAGE)?,
                ));
            }
            _ if image.is_none() && !arg.to_string_lossy().starts_with('-') => {
                image = Some(inspect_image(arg)?);
            }
            _ => return Err(USAGE.into()),
        }
    }

    if let Some((seq, size, stamp)) = expected {
        if image.is_some() || output.is_some() || !yes {
            return Err(USAGE.into());
        }
        // The unprivileged GUI opened this file. Never resolve a user-supplied
        // image path as root or require a second password prompt for verification.
        let source = File::from(
            io::stdin()
                .as_fd()
                .try_clone_to_owned()
                .map_err(|e| e.to_string())?,
        );
        let image = ImageFile::from_handle(Path::new("image"), &source)?;
        if image.stamp() != stamp {
            return Err("Image changed before authentication completed.".into());
        }
        let target = Target {
            path: device.as_deref().ok_or(USAGE)?,
            sequence: Some(seq),
            size: Some(size),
        };
        return flash_device(&image, source, target, verify, |event| {
            let _ = writeln!(
                io::stdout().lock(),
                "{}",
                serde_json::to_string(&event).unwrap()
            );
        });
    }

    match (output, device) {
        (Some(path), None) if !yes => copy_to_file(&image.ok_or(USAGE)?, &path, verify, report),
        (None, Some(path)) => {
            if !yes {
                return Err("Refusing to overwrite a drive without --yes.".into());
            }
            let image = image.ok_or(USAGE)?;
            let target = Target {
                path: &path,
                sequence: None,
                size: None,
            };
            flash_device(&image, image.open_checked()?, target, verify, report)
        }
        (None, None) if !verify && !yes => {
            if let Some(image) = &image {
                println!(
                    "{}  {}",
                    image.path.display(),
                    format_size(image.size_bytes)
                );
            }
            for disk in discover_disks()? {
                println!(
                    "{}  {}  {}  {}",
                    disk.path,
                    disk.label(),
                    format_size(disk.size),
                    disk.decision(image.as_ref().map(|i| i.size_bytes)).label()
                );
                for (device, path) in disk.mounts() {
                    println!("  {device} at {path}");
                }
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn report(event: Progress) {
    if event.bytes_per_second == 0 {
        let _ = writeln!(io::stdout().lock(), "{}", event.stage.label());
        return;
    }
    let _ = writeln!(
        io::stdout().lock(),
        "{}  {}%  {}/{}  {}/s",
        event.stage.label(),
        event.percent(),
        format_size(event.done),
        format_size(event.total),
        format_size(event.bytes_per_second)
    );
}
