//! Partition table inspection and guarded editing via parted/sfdisk.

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
    ["parted", "sfdisk", "partprobe", "lsblk"]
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

pub fn rows(device: &str) -> Result<Vec<PartitionRow>> {
    validate_device(device)?;
    let output = Command::new("lsblk")
        .args([
            "-J",
            "-b",
            "-o",
            "NAME,PATH,TYPE,SIZE,FSTYPE,PARTTYPENAME,PARTLABEL,MOUNTPOINTS",
            device,
        ])
        .output()
        .map_err(|error| Error::Command(format!("cannot run lsblk: {error}")))?;
    if !output.status.success() {
        return Err(Error::Command(
            String::from_utf8_lossy(&output.stderr).trim().to_string(),
        ));
    }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    let mut rows = Vec::new();
    if let Some(devices) = value.get("blockdevices").and_then(|value| value.as_array()) {
        for entry in devices {
            walk_lsblk(entry, None, &mut rows);
        }
    }
    Ok(rows)
}

fn walk_lsblk(value: &serde_json::Value, parent: Option<&str>, rows: &mut Vec<PartitionRow>) {
    let name = value
        .get("name")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let path = value
        .get("path")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string();
    let mountpoints = value
        .get("mountpoints")
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    rows.push(PartitionRow {
        path,
        name: name.clone(),
        kind: value
            .get("type")
            .and_then(|value| value.as_str())
            .unwrap_or("")
            .to_string(),
        size_bytes: value
            .get("size")
            .and_then(|value| value.as_u64())
            .unwrap_or(0),
        fstype: value
            .get("fstype")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        type_name: value
            .get("parttypename")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        label: value
            .get("partlabel")
            .and_then(|value| value.as_str())
            .map(str::to_string),
        mountpoints,
        parent: parent.map(str::to_string),
    });
    if let Some(children) = value.get("children").and_then(|value| value.as_array()) {
        for child in children {
            walk_lsblk(child, Some(&name), rows);
        }
    }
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
    let output = Command::new("lsblk")
        .args(["-dno", "PTTYPE", device])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if value.is_empty() { None } else { Some(value) }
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
    ["parted", "sfdisk", "partprobe", "lsblk"]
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
