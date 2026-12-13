//! Explicit, heavily validated disk operations: mount, unmount, format and
//! writing a boot image with dd.
//!
//! Destructive operations refuse mounted devices, system disks and (unless
//! forced) non-removable devices. Commands are built as data first so they can
//! be tested and shown to the user before anything runs.

use std::path::Path;

use crate::actions::{ActionMessage, CommandSpec};
use crate::error::{Error, Result};
use crate::i18n::Lang;
use crate::model::{BlockDevice, Snapshot};

/// Filesystems we know how to create.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filesystem {
    Ext4,
    ExFat,
    Vfat,
    Btrfs,
    Xfs,
    F2fs,
}

impl Filesystem {
    pub const ALL: [Filesystem; 6] = [
        Filesystem::Ext4,
        Filesystem::ExFat,
        Filesystem::Vfat,
        Filesystem::Btrfs,
        Filesystem::Xfs,
        Filesystem::F2fs,
    ];

    pub fn parse(input: &str) -> Option<Self> {
        match input.trim().to_lowercase().as_str() {
            "ext4" => Some(Self::Ext4),
            "exfat" => Some(Self::ExFat),
            "vfat" | "fat32" | "fat" => Some(Self::Vfat),
            "btrfs" => Some(Self::Btrfs),
            "xfs" => Some(Self::Xfs),
            "f2fs" => Some(Self::F2fs),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ext4 => "ext4",
            Self::ExFat => "exfat",
            Self::Vfat => "vfat",
            Self::Btrfs => "btrfs",
            Self::Xfs => "xfs",
            Self::F2fs => "f2fs",
        }
    }

    pub fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Ext4, _) => "ext4",
            (Self::ExFat, _) => "exFAT",
            (Self::Vfat, Lang::Zh) => "FAT32",
            (Self::Vfat, Lang::En) => "FAT32",
            (Self::Btrfs, _) => "Btrfs",
            (Self::Xfs, _) => "XFS",
            (Self::F2fs, _) => "F2FS",
        }
    }

    fn tool(self) -> &'static str {
        match self {
            Self::Ext4 => "mkfs.ext4",
            Self::ExFat => "mkfs.exfat",
            Self::Vfat => "mkfs.vfat",
            Self::Btrfs => "mkfs.btrfs",
            Self::Xfs => "mkfs.xfs",
            Self::F2fs => "mkfs.f2fs",
        }
    }

    fn label_arg(self) -> &'static str {
        match self {
            Self::ExFat | Self::Vfat => "-n",
            _ => "-L",
        }
    }

    fn max_label(self) -> usize {
        match self {
            Self::Vfat => 11,
            Self::Xfs => 12,
            Self::ExFat => 15,
            Self::Ext4 | Self::F2fs => 16,
            Self::Btrfs => 255,
        }
    }

    fn extra_args(self) -> &'static [&'static str] {
        match self {
            Self::Ext4 => &["-F"],
            Self::ExFat => &[],
            Self::Vfat => &["-F", "32"],
            Self::Btrfs => &["-f"],
            Self::Xfs => &["-f"],
            Self::F2fs => &["-f"],
        }
    }
}

fn validate_label(label: &str, fs: Filesystem) -> Result<()> {
    let label = label.trim();
    if label.is_empty() {
        return Err(Error::invalid("filesystem label cannot be empty"));
    }
    if label.chars().count() > fs.max_label() {
        return Err(Error::invalid(format!(
            "label is too long for {} (max {} characters)",
            fs.label(Lang::En),
            fs.max_label()
        )));
    }
    if !label
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.'))
    {
        return Err(Error::invalid(
            "label may contain letters, digits, spaces, '-', '_' and '.'",
        ));
    }
    Ok(())
}

/// Resolve a device by /dev path, kernel name or mountpoint.
pub fn find_device<'a>(snapshot: &'a Snapshot, needle: &str) -> Result<&'a BlockDevice> {
    let needle = needle.trim();
    if needle.is_empty() {
        return Err(Error::invalid("device is required"));
    }
    snapshot
        .hardware
        .block_devices
        .iter()
        .find(|device| {
            device.path == needle
                || device.name == needle
                || device.path == format!("/dev/{needle}")
                || device
                    .mountpoints
                    .iter()
                    .any(|mountpoint| mountpoint == needle)
        })
        .ok_or_else(|| Error::NotFound(format!("block device {needle}")))
}

fn validate_destructive(device: &BlockDevice, force: bool) -> Result<()> {
    if !device.mountpoints.is_empty() {
        return Err(Error::invalid(format!(
            "{} is mounted at {}; unmount it first",
            device.path,
            device.mountpoints.join(", ")
        )));
    }
    if device.is_system {
        return Err(Error::invalid(format!(
            "{} backs a system mount and will not be modified",
            device.path
        )));
    }
    if device.children_mounted {
        return Err(Error::invalid(format!(
            "a partition on {} is mounted; unmount it first",
            device.path
        )));
    }
    if !device.removable && !force {
        return Err(Error::invalid(format!(
            "{} is not removable; pass --force if you are sure",
            device.path
        )));
    }
    Ok(())
}

pub fn mount_plan(device: &BlockDevice) -> Result<CommandSpec> {
    if !device.mountpoints.is_empty() {
        return Err(Error::invalid(format!(
            "{} is already mounted at {}",
            device.path,
            device.mountpoints.join(", ")
        )));
    }
    Ok(CommandSpec {
        program: "udisksctl".to_string(),
        args: vec!["mount".into(), "-b".into(), device.path.clone()],
    })
}

pub fn unmount_plan(device: &BlockDevice) -> Result<CommandSpec> {
    if device.mountpoints.is_empty() {
        return Err(Error::invalid(format!("{} is not mounted", device.path)));
    }
    Ok(CommandSpec {
        program: "udisksctl".to_string(),
        args: vec!["unmount".into(), "-b".into(), device.path.clone()],
    })
}

pub fn format_plan(
    device: &BlockDevice,
    filesystem: Filesystem,
    label: Option<&str>,
    force: bool,
) -> Result<CommandSpec> {
    validate_destructive(device, force)?;
    let label = label.map(str::trim).filter(|label| !label.is_empty());
    if let Some(label) = label {
        validate_label(label, filesystem)?;
    }
    let mut args: Vec<String> = filesystem
        .extra_args()
        .iter()
        .map(|arg| (*arg).to_string())
        .collect();
    if let Some(label) = label {
        args.push(filesystem.label_arg().to_string());
        args.push(label.to_string());
    }
    args.push(device.path.clone());
    Ok(CommandSpec {
        program: filesystem.tool().to_string(),
        args,
    })
}

pub fn dd_plan(image: &Path, device: &BlockDevice, force: bool) -> Result<CommandSpec> {
    if !image.is_file() {
        return Err(Error::NotFound(format!("image {}", image.display())));
    }
    let image_size = std::fs::metadata(image)?.len();
    if image_size == 0 {
        return Err(Error::invalid("image is empty"));
    }
    validate_destructive(device, force)?;
    if device.size_bytes < image_size {
        return Err(Error::invalid(format!(
            "image is larger than {} ({} > {})",
            device.path, image_size, device.size_bytes
        )));
    }
    Ok(CommandSpec {
        program: "dd".to_string(),
        args: vec![
            format!("if={}", image.display()),
            format!("of={}", device.path),
            "bs=4M".to_string(),
            "status=progress".to_string(),
            "conv=fsync".to_string(),
        ],
    })
}

/// Run a plan (or just show it), returning a bilingual result message.
pub fn execute(plan: &CommandSpec, dry_run: bool, lang: Lang) -> Result<ActionMessage> {
    if dry_run {
        return Ok(ActionMessage::new(
            format!("将执行: {}", plan.display()),
            format!("Would run: {}", plan.display()),
        ));
    }
    if !crate::desktop::is_root() {
        return Err(Error::Command(format!(
            "{} requires root; run this command with sudo (e.g. sudo rtop ...)",
            plan.program
        )));
    }
    let output = plan.run()?;
    let detail = output.lines().last().unwrap_or("").trim().to_string();
    Ok(ActionMessage::new(
        format!("命令完成: {}", plan.display()),
        format!("Command completed: {}", plan.display()),
    )
    .with_detail(detail, lang))
}

impl ActionMessage {
    fn with_detail(mut self, detail: String, lang: Lang) -> Self {
        if !detail.is_empty() {
            match lang {
                Lang::Zh => self.zh = format!("{} — {detail}", self.zh),
                Lang::En => self.en = format!("{} - {detail}", self.en),
            }
        }
        self
    }
}

/// Mount/unmount run as the user through udisks (polkit may prompt).
pub fn execute_user(plan: &CommandSpec) -> Result<ActionMessage> {
    let output = plan.run()?;
    let detail = output.lines().last().unwrap_or("").trim().to_string();
    Ok(ActionMessage::new(
        if detail.is_empty() {
            format!("命令完成: {}", plan.display())
        } else {
            detail.clone()
        },
        if detail.is_empty() {
            format!("Command completed: {}", plan.display())
        } else {
            detail
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BlockDevice, Snapshot};

    fn device(path: &str, mounted: bool, removable: bool, system: bool) -> BlockDevice {
        BlockDevice {
            name: path.rsplit('/').next().unwrap_or(path).to_string(),
            path: path.to_string(),
            size_bytes: 8 * 1024 * 1024 * 1024,
            removable,
            mountpoints: if mounted {
                vec!["/media/usb".to_string()]
            } else {
                Vec::new()
            },
            is_system: system,
            ..Default::default()
        }
    }

    #[test]
    fn filesystem_parsing_and_commands() {
        assert_eq!(Filesystem::parse("fat32"), Some(Filesystem::Vfat));
        assert_eq!(Filesystem::parse("exfat"), Some(Filesystem::ExFat));
        assert!(Filesystem::parse("ntfs").is_none());
        let usb = device("/dev/sdb1", false, true, false);
        let plan = format_plan(&usb, Filesystem::Ext4, Some("USB"), false).unwrap();
        assert_eq!(plan.program, "mkfs.ext4");
        assert_eq!(plan.args, vec!["-F", "-L", "USB", "/dev/sdb1"]);
        let vfat = format_plan(&usb, Filesystem::Vfat, Some("BOOT"), false).unwrap();
        assert_eq!(vfat.args, vec!["-F", "32", "-n", "BOOT", "/dev/sdb1"]);
        assert!(format_plan(&usb, Filesystem::Ext4, Some("bad/label"), false).is_err());
        assert!(format_plan(&usb, Filesystem::Vfat, Some("TOO-LONG-LABEL"), false).is_err());
    }

    #[test]
    fn destructive_operations_refuse_dangerous_targets() {
        let mounted = device("/dev/sdb1", true, true, false);
        assert!(format_plan(&mounted, Filesystem::Ext4, None, false).is_err());
        let mut busy_disk = device("/dev/sdb", false, true, false);
        busy_disk.children_mounted = true;
        assert!(format_plan(&busy_disk, Filesystem::Ext4, None, false).is_err());
        let system = device("/dev/nvme0n1p2", false, false, true);
        assert!(format_plan(&system, Filesystem::Ext4, None, true).is_err());
        let internal = device("/dev/nvme1n1", false, false, false);
        assert!(format_plan(&internal, Filesystem::Ext4, None, false).is_err());
        assert!(format_plan(&internal, Filesystem::Ext4, None, true).is_ok());
        let usb = device("/dev/sdb1", false, true, false);
        let plan = mount_plan(&usb).unwrap();
        assert_eq!(plan.args, vec!["mount", "-b", "/dev/sdb1"]);
        assert!(unmount_plan(&usb).is_err());
        let mounted = device("/dev/sdb1", true, true, false);
        let plan = unmount_plan(&mounted).unwrap();
        assert_eq!(plan.args, vec!["unmount", "-b", "/dev/sdb1"]);
        assert!(mount_plan(&mounted).is_err());
    }

    #[test]
    fn dd_validates_image_and_target() {
        let path = std::env::temp_dir().join(format!("rtop-dd-{}", std::process::id()));
        std::fs::write(&path, vec![0u8; 1024]).unwrap();
        let usb = device("/dev/sdb", false, true, false);
        let plan = dd_plan(&path, &usb, false).unwrap();
        assert_eq!(plan.program, "dd");
        assert!(plan.args.iter().any(|arg| arg == "of=/dev/sdb"));
        assert!(plan.args.iter().any(|arg| arg == "bs=4M"));
        let missing = std::env::temp_dir().join("rtop-missing-image-xyz");
        assert!(dd_plan(&missing, &usb, false).is_err());
        let small = device("/dev/small", false, true, false);
        let mut small = small;
        small.size_bytes = 100;
        assert!(dd_plan(&path, &small, false).is_err());
        let system = device("/dev/nvme0n1", false, false, true);
        assert!(dd_plan(&path, &system, true).is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn devices_resolve_by_path_name_and_mountpoint() {
        let mut snapshot = Snapshot::new();
        let mut usb = device("/dev/sdb1", true, true, false);
        usb.name = "sdb1".into();
        snapshot.hardware.block_devices.push(usb);
        assert_eq!(find_device(&snapshot, "/dev/sdb1").unwrap().name, "sdb1");
        assert_eq!(find_device(&snapshot, "sdb1").unwrap().name, "sdb1");
        assert_eq!(find_device(&snapshot, "/media/usb").unwrap().name, "sdb1");
        assert!(find_device(&snapshot, "sdz").is_err());
    }

    #[test]
    fn dry_run_never_needs_root() {
        let plan = CommandSpec {
            program: "dd".into(),
            args: vec!["if=/tmp/x".into()],
        };
        let message = execute(&plan, true, Lang::Zh).unwrap();
        assert!(message.text(Lang::Zh).contains("将执行"));
    }
}
