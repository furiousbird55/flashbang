use flashbang::devices::Disk;
use flashbang::flash::{Progress, Stage};
use flashbang::images::ImageFile;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::{env, fs, thread};

struct Helper {
    path: PathBuf,
    temporary: Option<PathBuf>,
}

impl Helper {
    fn locate() -> Result<Self, String> {
        let path = env::current_exe()
            .map_err(|e| e.to_string())?
            .with_file_name("flashbang");
        if !path.is_file() {
            return Err("Missing flashbang helper. Build or install both binaries.".into());
        }
        let mut helper = Self {
            path,
            temporary: None,
        };
        // A root process cannot normally traverse the AppImage FUSE mount.
        // Only stage the helper for that case, in a fresh private directory.
        if env::var_os("APPDIR").is_some_and(|dir| helper.path.starts_with(dir)) {
            let dir =
                env::temp_dir().join(format!("flashbang-{}", gtk::glib::uuid_string_random()));
            fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .map_err(|e| format!("Cannot stage AppImage helper: {e}"))?;
            let staged = dir.join("flashbang");
            helper.temporary = Some(dir);
            let bundled = std::mem::replace(&mut helper.path, staged);
            fs::copy(bundled, &helper.path).map_err(|e| format!("Cannot stage helper: {e}"))?;
        }
        Ok(helper)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(dir) = &self.temporary {
            let _ = fs::remove_file(&self.path);
            let _ = fs::remove_dir(dir);
        }
    }
}

pub fn run(
    image: ImageFile,
    disk: Disk,
    verify: bool,
    mut progress: impl FnMut(Progress),
) -> Result<(), String> {
    let source = image.open_checked()?;
    let helper = Helper::locate()?;
    let mut command = Command::new("/usr/bin/pkexec");
    command
        .arg("--disable-internal-agent")
        .arg(&helper.path)
        .arg("--gui")
        .arg(disk.sequence.ok_or("Missing disk identity")?.to_string())
        .arg(disk.size.to_string())
        .arg(image.stamp())
        .arg("--write-device")
        .arg(&disk.path)
        .arg("--yes")
        .stdin(source)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if verify {
        command.arg("--verify");
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Cannot start pkexec: {e}"))?;
    let stderr = child.stderr.take().unwrap();
    let errors = thread::spawn(move || {
        let mut message = String::new();
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if message.len() < 4096 {
                message.push_str(&line);
                message.push('\n');
            }
        }
        message
    });
    let mut finished = false;
    for line in BufReader::new(child.stdout.take().unwrap())
        .lines()
        .map_while(Result::ok)
    {
        if let Ok(event) = serde_json::from_str::<Progress>(&line) {
            if event.stage == Stage::Finished {
                finished = true;
            } else {
                progress(event);
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let message = errors.join().unwrap_or_default();
    match status.code() {
        Some(0) if finished => Ok(()),
        Some(0) => Err("Missing completion message. Check the helper version.".into()),
        Some(126) => Err("Authentication cancelled.".into()),
        _ if !message.trim().is_empty() => Err(message.trim().to_owned()),
        _ => Err(format!("Flash helper stopped ({status}).")),
    }
}
