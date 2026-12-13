//! Partition table inspection and guarded editing via parted/sfdisk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::actions::{ActionMessage, CommandSpec};
use crate::desktop;
use crate::error::{Error, Result};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PartitionRow {
    pub path: String,
    pub name: String,
    pub kind: String,
    pub size_bytes: u64,
    pub fstype: Option<String>,
    pub type_name: Option<String>,
    pub label: Option<String>,
    pub mountpoints: Vec<String>,
    pub parent: Option<String>,
}

pub fn available() -> bool {
    ["parted", "sfdisk", "partprobe"]
        .iter()
        .all(|tool| which(tool).is_some())
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn validate_device(device: &str) -> Result<()> {
    if !device.starts_with("/dev/") || device.contains(char::is_whitespace) {
        return Err(Error::invalid(format!("invalid block device: {device:?}")));
    }
    Ok(())
}

fn validate_position(value: &str) -> Result<()> {
    if value.is_empty()
        || !value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '%' | '+' | '.' | '-' | '~'))
    {
        return Err(Error::invalid(format!(
            "invalid partition position: {value:?}"
        )));
    }
    Ok(())
}

fn validate_number(number: u32) -> Result<()> {
    if number == 0 {
        return Err(Error::invalid("partition number must be greater than zero"));
    }
    Ok(())
}

fn sysfs_rows(device: &str) -> Result<Vec<PartitionRow>> {
    let name = std::path::Path::new(device)
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::invalid("invalid block device path"))?;
    let base = std::path::Path::new("/sys/class/block").join(name);
    if !base.exists() {
        return Err(Error::invalid(format!("block device not found: {device}")));
    }
    let mounts = mount_map();
    let mut rows = Vec::new();
    rows.push(read_sysfs_row(&base, None, &mounts)?);
    if let Ok(entries) = std::fs::read_dir(&base) {
        let mut children = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join("partition").exists() {
                children.push(path);
            }
        }
        children.sort_by_key(|path| {
            std::fs::read_to_string(path.join("partition"))
                .ok()
                .and_then(|value| value.trim().parse::<u32>().ok())
                .unwrap_or(u32::MAX)
        });
        for path in children {
            if let Ok(row) = read_sysfs_row(&path, Some(name), &mounts) {
                rows.push(row);
            }
        }
    }
    Ok(rows)
}

fn read_sysfs_row(
    path: &std::path::Path,
    parent: Option<&str>,
    mounts: &HashMap<(u32, u32), Vec<String>>,
) -> Result<PartitionRow> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_string();
    let sectors = std::fs::read_to_string(path.join("size"))
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let dev = std::fs::read_to_string(path.join("dev"))
        .ok()
        .and_then(|value| {
            let (major, minor) = value.trim().split_once(':')?;
            Some((major.parse::<u32>().ok()?, minor.parse::<u32>().ok()?))
        });
    let udev = dev
        .map(|(major, minor)| read_udev(&format!("/run/udev/data/b{major}:{minor}")))
        .unwrap_or_default();
    let kind = if path.join("partition").exists() {
        "part"
    } else {
        "disk"
    };
    let type_guid = udev.get("ID_PART_ENTRY_TYPE").map(String::as_str);
    let type_name = type_guid
        .and_then(gpt_type_name)
        .map(str::to_string)
        .or_else(|| udev.get("ID_PART_ENTRY_TYPE").cloned());
    let label = udev
        .get("ID_FS_LABEL")
        .or_else(|| udev.get("ID_PART_ENTRY_NAME"))
        .cloned();
    Ok(PartitionRow {
        path: format!("/dev/{name}"),
        name,
        kind: kind.to_string(),
        size_bytes: sectors.saturating_mul(512),
        fstype: udev.get("ID_FS_TYPE").cloned(),
        type_name,
        label,
        mountpoints: dev
            .and_then(|key| mounts.get(&key).cloned())
            .unwrap_or_default(),
        parent: parent.map(str::to_string),
    })
}

fn read_udev(path: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(text) = std::fs::read_to_string(path) {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("E:")
                && let Some((key, value)) = rest.split_once('=')
            {
                map.insert(key.to_string(), value.to_string());
            }
        }
    }
    map
}

fn mount_map() -> HashMap<(u32, u32), Vec<String>> {
    let mut map: HashMap<(u32, u32), Vec<String>> = HashMap::new();
    if let Ok(text) = std::fs::read_to_string("/proc/self/mountinfo") {
        for line in text.lines() {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 6 {
                continue;
            }
            let Some((major, minor)) = fields[2].split_once(':') else {
                continue;
            };
            let (Ok(major), Ok(minor)) = (major.parse(), minor.parse()) else {
                continue;
            };
            map.entry((major, minor))
                .or_default()
                .push(unescape_mount(fields[4]));
        }
    }
    map
}

fn unescape_mount(value: &str) -> String {
    value
        .replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\134", "\\")
}

fn gpt_type_name(guid: &str) -> Option<&'static str> {
    match guid.to_ascii_lowercase().as_str() {
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b" => Some("EFI System"),
        "0fc63daf-8483-4772-8e79-3d69d8477de4" => Some("Linux filesystem"),
        "4f68bce3-e8cd-4db1-96e7-fbcaf984b709" => Some("Linux root (x86-64)"),
        "933ac7e1-2eb4-4f13-b844-0e14e2aef915" => Some("Linux home"),
        "bc13c2ff-59e6-4262-a352-b275fd6f7172" => Some("Linux /boot"),
        "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f" => Some("Linux swap"),
        "ca7d7ccb-63ed-4c53-861c-1742536059cc" => Some("Linux LUKS"),
        "e6d6d379-f507-44c2-a23c-238f2a3df928" => Some("Linux LVM"),
        "21686148-6449-6e6f-744e-656564454649" => Some("BIOS boot"),
        "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7" => Some("Microsoft basic data"),
        "e3c9e316-0b5c-4db8-817d-f92df00215ae" => Some("Microsoft reserved"),
        "de94bba4-06d1-4d40-a16a-bfd50179d6ac" => Some("Microsoft recovery"),
        _ => None,
    }
}
pub fn rows(device: &str) -> Result<Vec<PartitionRow>> {
    validate_device(device)?;
    let rows = sysfs_rows(device)?;
    if rows.is_empty() {
        return Err(Error::invalid(format!("no block device data for {device}")));
    }
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartitionAction {
    NewTable {
        device: String,
        label: String,
    },
    Add {
        device: String,
        start: String,
        end: String,
        fs_type: Option<String>,
    },
    Delete {
        device: String,
        number: u32,
    },
    Resize {
        device: String,
        number: u32,
        end: String,
    },
    SetFlag {
        device: String,
        number: u32,
        flag: String,
    },
    SetType {
        device: String,
        number: u32,
        code: String,
    },
    RepairWindows {
        device: String,
        esp: u32,
        windows: u32,
        table: String,
    },
    Merge {
        device: String,
        keep: u32,
        remove: u32,
        end: String,
    },
    Probe {
        device: String,
    },
}

fn parted(device: &str, args: &[&str]) -> CommandSpec {
    let mut full = vec!["--script".to_string(), device.to_string()];
    full.extend(args.iter().map(|arg| (*arg).to_string()));
    CommandSpec {
        program: "parted".to_string(),
        args: full,
    }
}

impl PartitionAction {
    pub fn describe(&self) -> String {
        match self {
            Self::NewTable { device, label } => format!("new {label} partition table on {device}"),
            Self::Add {
                device, start, end, ..
            } => {
                format!("create partition on {device} ({start} → {end})")
            }
            Self::Delete { device, number } => format!("delete partition {number} on {device}"),
            Self::Resize {
                device,
                number,
                end,
            } => {
                format!("resize partition {number} on {device} to {end}")
            }
            Self::SetFlag {
                device,
                number,
                flag,
            } => {
                format!("set {flag} flag on {device} partition {number}")
            }
            Self::SetType {
                device,
                number,
                code,
            } => {
                format!("set type {code} on {device} partition {number}")
            }
            Self::RepairWindows {
                device,
                esp,
                windows,
                ..
            } => {
                format!("repair Windows/ESP types on {device} (ESP {esp}, Windows {windows})")
            }
            Self::Merge {
                device,
                keep,
                remove,
                ..
            } => {
                format!("merge {device} partition {remove} into {keep}")
            }
            Self::Probe { device } => format!("reload partition table for {device}"),
        }
    }
}

impl PartitionAction {
    pub fn device(&self) -> &str {
        match self {
            Self::NewTable { device, .. }
            | Self::Add { device, .. }
            | Self::Delete { device, .. }
            | Self::Resize { device, .. }
            | Self::SetFlag { device, .. }
            | Self::SetType { device, .. }
            | Self::RepairWindows { device, .. }
            | Self::Merge { device, .. }
            | Self::Probe { device } => device,
        }
    }
}

pub fn commands(action: &PartitionAction) -> Result<Vec<CommandSpec>> {
    match action.clone() {
        PartitionAction::NewTable { device, label } => {
            validate_device(&device)?;
            let label = label.to_lowercase();
            if !matches!(label.as_str(), "gpt" | "msdos" | "dos") {
                return Err(Error::invalid("partition table must be gpt or msdos"));
            }
            let label = if label == "dos" { "msdos" } else { &label };
            Ok(vec![parted(&device, &["mklabel", label])])
        }
        PartitionAction::Add {
            device,
            start,
            end,
            fs_type,
        } => {
            validate_device(&device)?;
            validate_position(&start)?;
            validate_position(&end)?;
            if let Some(fs) = &fs_type
                && !matches!(fs.as_str(), "ext4" | "fat32" | "ntfs" | "btrfs" | "xfs")
            {
                return Err(Error::invalid(format!("unsupported filesystem type: {fs}")));
            }
            let mut args = vec!["mkpart", "primary"];
            if let Some(fs) = fs_type.as_deref() {
                args.push(fs);
            }
            args.push(&start);
            args.push(&end);
            Ok(vec![parted(&device, &args)])
        }
        PartitionAction::Delete { device, number } => {
            validate_device(&device)?;
            validate_number(number)?;
            Ok(vec![parted(&device, &["rm", &number.to_string()])])
        }
        PartitionAction::Resize {
            device,
            number,
            end,
        } => {
            validate_device(&device)?;
            validate_number(number)?;
            validate_position(&end)?;
            Ok(vec![parted(
                &device,
                &["resizepart", &number.to_string(), &end],
            )])
        }
        PartitionAction::SetFlag {
            device,
            number,
            flag,
        } => {
            validate_device(&device)?;
            validate_number(number)?;
            if ![
                "esp",
                "boot",
                "msftdata",
                "legacy_boot",
                "hidden",
                "raid",
                "lvm",
                "swap",
            ]
            .contains(&flag.as_str())
            {
                return Err(Error::invalid(format!(
                    "unsupported partition flag: {flag}"
                )));
            }
            Ok(vec![parted(
                &device,
                &["set", &number.to_string(), &flag, "on"],
            )])
        }
        PartitionAction::SetType {
            device,
            number,
            code,
        } => {
            validate_device(&device)?;
            validate_number(number)?;
            if code.is_empty()
                || !code
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | ':' | '-' | '_'))
            {
                return Err(Error::invalid("invalid partition type code"));
            }
            Ok(vec![parted(&device, &["type", &number.to_string(), &code])])
        }
        PartitionAction::RepairWindows {
            device,
            esp,
            windows,
            table,
        } => {
            validate_device(&device)?;
            validate_number(esp)?;
            validate_number(windows)?;
            let mut commands = Vec::new();
            if table.to_lowercase().contains("dos") || table.to_lowercase().contains("msdos") {
                commands.push(CommandSpec {
                    program: "sfdisk".into(),
                    args: vec![
                        "--part-type".into(),
                        device.clone(),
                        esp.to_string(),
                        "ef".into(),
                    ],
                });
                commands.push(CommandSpec {
                    program: "sfdisk".into(),
                    args: vec![
                        "--part-type".into(),
                        device.clone(),
                        windows.to_string(),
                        "7".into(),
                    ],
                });
                commands.push(CommandSpec {
                    program: "sfdisk".into(),
                    args: vec!["--activate".into(), device.clone(), windows.to_string()],
                });
            } else {
                commands.push(CommandSpec {
                    program: "sfdisk".into(),
                    args: vec![
                        "--part-type".into(),
                        device.clone(),
                        esp.to_string(),
                        "C12A7328-F81F-11D2-BA4B-00A0C93EC93B".into(),
                    ],
                });
                commands.push(CommandSpec {
                    program: "sfdisk".into(),
                    args: vec![
                        "--part-type".into(),
                        device.clone(),
                        windows.to_string(),
                        "EBD0A0A2-B9E5-4433-87C0-68B6B72699C7".into(),
                    ],
                });
            }
            if !(table.to_lowercase().contains("dos") || table.to_lowercase().contains("msdos")) {
                commands.push(parted(&device, &["set", &esp.to_string(), "esp", "on"]));
            }
            commands.push(CommandSpec {
                program: "partprobe".into(),
                args: vec![device.clone()],
            });
            Ok(commands)
        }
        PartitionAction::Merge {
            device,
            keep,
            remove,
            end,
        } => {
            validate_device(&device)?;
            validate_number(keep)?;
            validate_number(remove)?;
            if keep == remove {
                return Err(Error::invalid("keep and remove partitions must differ"));
            }
            if remove != keep + 1 {
                return Err(Error::invalid(
                    "only an immediately following partition can be merged",
                ));
            }
            validate_position(&end)?;
            Ok(vec![
                parted(&device, &["rm", &remove.to_string()]),
                parted(&device, &["resizepart", &keep.to_string(), &end]),
                CommandSpec {
                    program: "partprobe".into(),
                    args: vec![device],
                },
            ])
        }
        PartitionAction::Probe { device } => {
            validate_device(&device)?;
            Ok(vec![CommandSpec {
                program: "partprobe".into(),
                args: vec![device],
            }])
        }
    }
}

pub fn execute(action: &PartitionAction, dry_run: bool) -> Result<ActionMessage> {
    let commands = commands(action)?;
    let display = commands
        .iter()
        .map(CommandSpec::display)
        .collect::<Vec<_>>()
        .join("\n");
    if dry_run {
        return Ok(ActionMessage::new(
            format!("将执行:\n{display}"),
            format!("Would run:\n{display}"),
        ));
    }
    if !desktop::is_root() {
        return Err(Error::Command(
            "partition editing requires root; run with sudo or use the TUI root prompt".into(),
        ));
    }
    let backup_path = if matches!(action, PartitionAction::Probe { .. }) {
        None
    } else {
        match backup(action.device()) {
            Ok(path) => Some(path),
            Err(_) if matches!(action, PartitionAction::NewTable { .. }) => None,
            Err(error) => return Err(error),
        }
    };
    for command in commands {
        command.run()?;
    }
    let backup_note = backup_path
        .map(|path| format!("\n{}: {}", "分区表备份 / backup", path.display()))
        .unwrap_or_default();
    Ok(ActionMessage::new(
        format!("分区操作完成:\n{display}{backup_note}"),
        format!("Partition operation completed:\n{display}{backup_note}"),
    ))
}

pub fn backup(device: &str) -> Result<PathBuf> {
    validate_device(device)?;
    let output = Command::new("sfdisk")
        .args(["--dump", device])
        .output()
        .map_err(|error| Error::Command(format!("cannot run sfdisk: {error}")))?;
    if !output.status.success() {
        return Err(Error::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let home = std::env::var_os("SUDO_USER")
        .map(|user| PathBuf::from("/home").join(user))
        .filter(|path| path.is_dir())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(std::env::temp_dir);
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|_| std::env::var_os("SUDO_USER").is_none())
        .unwrap_or_else(|| home.join(".local/state"))
        .join("rtop")
        .join("partitions");
    std::fs::create_dir_all(&dir)
        .map_err(|error| Error::Command(format!("create {}: {error}", dir.display())))?;
    let name = Path::new(device)
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let path = dir.join(format!("{name}-{}.sfdisk", crate::timefmt::now()));
    std::fs::write(&path, output.stdout)
        .map_err(|error| Error::Command(format!("write {}: {error}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    }
    Ok(path)
}

pub fn detect_table(device: &str) -> Option<String> {
    let name = std::path::Path::new(device).file_name()?.to_str()?;
    let base = std::path::Path::new("/sys/class/block").join(name);
    let dev = std::fs::read_to_string(base.join("dev")).ok()?;
    let udev = read_udev(&format!("/run/udev/data/b{}", dev.trim()));
    udev.get("ID_PART_TABLE_TYPE").cloned()
}

fn partition_number(row: &PartitionRow) -> Option<u32> {
    if row.kind != "part" {
        return None;
    }
    let digits: String = row
        .name
        .chars()
        .rev()
        .take_while(|ch| ch.is_ascii_digit())
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    digits.parse().ok()
}

pub fn detect_windows(rows: &[PartitionRow]) -> (Option<u32>, Option<u32>) {
    let mut windows = None;
    let mut esp = None;
    let mut fallback = 0;
    for row in rows.iter().filter(|row| row.kind == "part") {
        fallback += 1;
        let number = partition_number(row).unwrap_or(fallback);
        let type_name = row.type_name.as_deref().unwrap_or("").to_lowercase();
        let fstype = row.fstype.as_deref().unwrap_or("").to_lowercase();
        if windows.is_none() && fstype == "ntfs" {
            windows = Some(number);
        }
        if esp.is_none()
            && (type_name.contains("efi system")
                || row
                    .mountpoints
                    .iter()
                    .any(|mount| mount == "/boot" || mount == "/efi" || mount == "/boot/efi"))
        {
            esp = Some(number);
        }
    }
    (windows, esp)
}

pub fn tool_summary() -> String {
    ["parted", "sfdisk", "partprobe"]
        .iter()
        .map(|tool| match which(tool) {
            Some(_) => format!("{tool}: ok"),
            None => format!("{tool}: missing"),
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Convert a partition action to rtop disk arguments for the TUI's root-terminal flow.
pub fn cli_args(action: &PartitionAction) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match action {
        PartitionAction::NewTable { device, label } => {
            args.extend(["disk".into(), "new-table".into(), device.clone()]);
            args.extend(["--label".into(), label.clone(), "--yes".into()]);
        }
        PartitionAction::Add {
            device,
            start,
            end,
            fs_type,
        } => {
            args.extend([
                "disk".into(),
                "add".into(),
                device.clone(),
                start.clone(),
                end.clone(),
                "--yes".into(),
            ]);
            if let Some(fs) = fs_type {
                args.extend(["--fs-type".into(), fs.clone()]);
            }
        }
        PartitionAction::Delete { device, number } => {
            args.extend([
                "disk".into(),
                "delete".into(),
                device.clone(),
                number.to_string(),
                "--yes".into(),
            ]);
        }
        PartitionAction::Resize {
            device,
            number,
            end,
        } => {
            args.extend([
                "disk".into(),
                "resize".into(),
                device.clone(),
                number.to_string(),
                end.clone(),
                "--yes".into(),
            ]);
        }
        PartitionAction::SetFlag {
            device,
            number,
            flag,
        } => {
            args.extend([
                "disk".into(),
                "flag".into(),
                device.clone(),
                number.to_string(),
                flag.clone(),
                "--yes".into(),
            ]);
        }
        PartitionAction::SetType {
            device,
            number,
            code,
        } => {
            args.extend([
                "disk".into(),
                "type".into(),
                device.clone(),
                number.to_string(),
                code.clone(),
                "--yes".into(),
            ]);
        }
        PartitionAction::RepairWindows {
            device,
            esp,
            windows,
            table,
        } => {
            args.extend([
                "disk".into(),
                "repair-windows".into(),
                device.clone(),
                "--esp".into(),
                esp.to_string(),
                "--windows".into(),
                windows.to_string(),
                "--table".into(),
                table.clone(),
                "--yes".into(),
            ]);
        }
        PartitionAction::Merge {
            device,
            keep,
            remove,
            end,
        } => {
            args.extend([
                "disk".into(),
                "merge".into(),
                device.clone(),
                keep.to_string(),
                remove.to_string(),
                end.clone(),
                "--yes".into(),
            ]);
        }
        PartitionAction::Probe { device } => {
            args.extend(["disk".into(), "probe".into(), device.clone()]);
        }
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_commands_are_constructed_and_validated() {
        let delete = commands(&PartitionAction::Delete {
            device: "/dev/sdz".into(),
            number: 2,
        })
        .unwrap();
        assert_eq!(delete[0].program, "parted");
        assert_eq!(delete[0].args, vec!["--script", "/dev/sdz", "rm", "2"]);

        let resize = commands(&PartitionAction::Resize {
            device: "/dev/sdz".into(),
            number: 1,
            end: "50%".into(),
        })
        .unwrap();
        assert!(resize[0].args.iter().any(|arg| arg == "resizepart"));

        assert!(
            commands(&PartitionAction::Delete {
                device: "sdz".into(),
                number: 0
            })
            .is_err()
        );
        assert!(
            commands(&PartitionAction::SetFlag {
                device: "/dev/sdz".into(),
                number: 1,
                flag: "arbitrary".into()
            })
            .is_err()
        );
        assert!(
            commands(&PartitionAction::Merge {
                device: "/dev/sdz".into(),
                keep: 1,
                remove: 3,
                end: "100%".into()
            })
            .is_err()
        );
    }

    #[test]
    fn gpt_type_guids_get_human_names() {
        assert_eq!(
            gpt_type_name("c12a7328-f81f-11d2-ba4b-00a0c93ec93b"),
            Some("EFI System")
        );
        assert_eq!(
            gpt_type_name("4f68bce3-e8cd-4db1-96e7-fbcaf984b709"),
            Some("Linux root (x86-64)")
        );
        assert_eq!(gpt_type_name("not-a-guid"), None);
        assert_eq!(unescape_mount("/mnt/with\\040space"), "/mnt/with space");
    }

    #[test]
    fn detects_windows_and_esp_from_lsblk_rows() {
        let rows = vec![
            PartitionRow {
                path: "/dev/sdb".into(),
                name: "sdb".into(),
                kind: "disk".into(),
                ..Default::default()
            },
            PartitionRow {
                path: "/dev/sdb1".into(),
                name: "sdb1".into(),
                kind: "part".into(),
                type_name: Some("EFI System".into()),
                fstype: Some("vfat".into()),
                ..Default::default()
            },
            PartitionRow {
                path: "/dev/sdb2".into(),
                name: "sdb2".into(),
                kind: "part".into(),
                type_name: Some("Microsoft basic data".into()),
                fstype: Some("ntfs".into()),
                ..Default::default()
            },
        ];
        assert_eq!(detect_windows(&rows), (Some(2), Some(1)));
    }
}
