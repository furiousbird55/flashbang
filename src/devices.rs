use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Deserialize)]
pub struct Disk {
    pub name: String,
    pub path: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "maj:min")]
    pub number: String,
    pub size: u64,
    pub model: Option<String>,
    pub tran: Option<String>,
    pub rm: bool,
    pub ro: bool,
    mountpoints: Vec<Option<String>>,
    #[serde(default)]
    children: Vec<Disk>,
    #[serde(skip)]
    pub sequence: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlashDecision {
    Ready,
    Unmount,
    NoImage,
    TooLarge,
    ReadOnly,
    Internal,
    InUse,
    UnknownIdentity,
    NoMedia,
}

impl FlashDecision {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready to flash",
            Self::Unmount => "Mounted volumes will be unmounted before writing",
            Self::NoImage => "Choose an image to continue",
            Self::TooLarge => "The image is larger than this drive",
            Self::ReadOnly => "This drive is read-only",
            Self::Internal => "Only removable drives are supported",
            Self::InUse => "System mount, swap, mapped volume or non-standard mount in use",
            Self::UnknownIdentity => "Cannot confirm drive identity. Check Linux diskseq support",
            Self::NoMedia => "No media in this drive",
        }
    }

    pub fn allowed(self) -> bool {
        matches!(self, Self::Ready | Self::Unmount)
    }
}

impl Disk {
    pub fn label(&self) -> String {
        let model = self.model.as_deref().unwrap_or("").trim();
        if model.is_empty() {
            self.name.clone()
        } else {
            model.to_owned()
        }
    }

    pub fn decision(&self, image_size: Option<u64>) -> FlashDecision {
        if self.kind != "disk" || !self.rm {
            return FlashDecision::Internal;
        }
        if self.ro {
            return FlashDecision::ReadOnly;
        }
        if self.size == 0 {
            return FlashDecision::NoMedia;
        }
        if self.sequence.is_none() {
            return FlashDecision::UnknownIdentity;
        }
        // Never try to dismantle a storage stack or unmount system filesystems.
        if self
            .children
            .iter()
            .any(|c| c.kind != "part" || !c.children.is_empty())
            || self.mounts().any(|(_, path)| !user_mount(path))
        {
            return FlashDecision::InUse;
        }
        match image_size {
            None | Some(0) => FlashDecision::NoImage,
            Some(size) if size > self.size => FlashDecision::TooLarge,
            _ if self.mounts().next().is_some() => FlashDecision::Unmount,
            _ => FlashDecision::Ready,
        }
    }

    pub fn mounts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.children.iter().chain([self]).flat_map(|node| {
            node.mountpoints
                .iter()
                .flatten()
                .map(move |path| (node.path.as_str(), path.as_str()))
        })
    }

    pub(crate) fn check_sequence(&self, expected: u64) -> Result<(), String> {
        if self.sequence != Some(expected) || disk_sequence(&self.name) != Some(expected) {
            return Err("The selected drive changed. Refresh and select it again.".into());
        }
        Ok(())
    }
}

fn user_mount(path: &str) -> bool {
    let path = Path::new(path);
    ["/media", "/run/media", "/mnt"]
        .iter()
        .any(|base| path.starts_with(base) && path != Path::new(base))
}

fn disk_sequence(name: &str) -> Option<u64> {
    fs::read_to_string(format!("/sys/block/{name}/diskseq"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

#[derive(Deserialize)]
struct Output {
    blockdevices: Vec<Disk>,
}

pub fn discover_disks() -> Result<Vec<Disk>, String> {
    // Bracket lsblk with sequence reads. A new disk at a recycled path must
    // never inherit the old disk's model, capacity or removable flag.
    let before: HashMap<_, _> = fs::read_dir("/sys/block")
        .map_err(|e| format!("Cannot inspect block devices: {e}"))?
        .filter_map(Result::ok)
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with("loop"))
        .filter_map(|name| disk_sequence(&name).map(|seq| (name, seq)))
        .collect();
    let output = Command::new("/usr/bin/lsblk")
        .args([
            "--json",
            "--bytes",
            "--tree",
            "--output",
            "NAME,PATH,MAJ:MIN,SIZE,RM,RO,TYPE,MODEL,TRAN,MOUNTPOINTS",
        ])
        .output()
        .map_err(|e| format!("Cannot start lsblk: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "Device scan failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let mut parsed: Output = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Cannot read lsblk output: {e}"))?;
    parsed.blockdevices.retain(|d| d.kind == "disk");
    for disk in &mut parsed.blockdevices {
        if disk.rm {
            disk.sequence =
                disk_sequence(&disk.name).filter(|seq| before.get(&disk.name) == Some(seq));
        }
    }
    Ok(parsed.blockdevices)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive() -> Disk {
        let mut disk: Disk = serde_json::from_str(
            r#"{
            "name":"sdb","path":"/dev/sdb","maj:min":"8:16","type":"disk",
            "size":4096,"rm":true,"ro":false,"mountpoints":[null],
            "children":[{"name":"sdb1","path":"/dev/sdb1","maj:min":"8:17",
            "type":"part","size":2048,"rm":true,"ro":false,"mountpoints":[null]}]
        }"#,
        )
        .unwrap();
        disk.sequence = Some(5);
        disk
    }

    #[test]
    fn checks_capacity_and_target_flags() {
        let mut disk = drive();
        assert_eq!(disk.decision(None), FlashDecision::NoImage);
        assert_eq!(disk.decision(Some(4096)), FlashDecision::Ready);
        assert_eq!(disk.decision(Some(4097)), FlashDecision::TooLarge);
        disk.ro = true;
        assert_eq!(disk.decision(Some(1)), FlashDecision::ReadOnly);
        disk.rm = false;
        assert_eq!(disk.decision(Some(1)), FlashDecision::Internal);
    }

    #[test]
    fn refuses_ambiguous_or_replaced_drives() {
        let mut disk = drive();
        assert!(disk.check_sequence(6).is_err());
        disk.sequence = None;
        assert_eq!(disk.decision(Some(1)), FlashDecision::UnknownIdentity);
    }

    #[test]
    fn protects_system_mounts_and_stacked_devices() {
        let mut disk = drive();
        for path in ["/", "/boot/efi", "/home", "[SWAP]", "/media-other/disk"] {
            disk.children[0].mountpoints = vec![Some(path.into())];
            assert_eq!(disk.decision(Some(2)), FlashDecision::InUse);
        }
        disk.children[0].mountpoints = vec![Some("/run/media/user/USB".into())];
        assert_eq!(disk.decision(Some(2)), FlashDecision::Unmount);
        disk.children[0].children.push(drive());
        assert_eq!(disk.decision(Some(2)), FlashDecision::InUse);
    }
}
