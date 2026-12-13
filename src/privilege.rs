//! Privilege and dependency inventory for the permission center.

use std::path::PathBuf;

use crate::desktop;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrivStatus {
    Ready,
    NeedsRoot,
    Missing,
    Degraded,
}

impl PrivStatus {
    pub fn label(self, lang: crate::i18n::Lang) -> &'static str {
        match (self, lang) {
            (Self::Ready, crate::i18n::Lang::Zh) => "就绪",
            (Self::NeedsRoot, crate::i18n::Lang::Zh) => "需授权",
            (Self::Missing, crate::i18n::Lang::Zh) => "缺失",
            (Self::Degraded, crate::i18n::Lang::Zh) => "降级",
            (Self::Ready, crate::i18n::Lang::En) => "ready",
            (Self::NeedsRoot, crate::i18n::Lang::En) => "needs auth",
            (Self::Missing, crate::i18n::Lang::En) => "missing",
            (Self::Degraded, crate::i18n::Lang::En) => "degraded",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PrivilegeItem {
    pub key: &'static str,
    pub label: String,
    pub status: PrivStatus,
    pub detail: String,
    pub action: String,
}

#[derive(Debug, Clone)]
pub struct PrivilegeReport {
    pub items: Vec<PrivilegeItem>,
    pub sudo: bool,
    pub polkit: bool,
    pub root: bool,
}

impl PrivilegeReport {
    pub fn detect(lang: crate::i18n::Lang) -> Self {
        let zh = lang == crate::i18n::Lang::Zh;
        #[cfg(unix)]
        let root = unsafe { libc::geteuid() } == 0;
        #[cfg(not(unix))]
        let root = false;
        let sudo = which("sudo").is_some();
        let polkit = which("pkexec").is_some() || which("pkcheck").is_some();
        let mut items = Vec::new();

        items.push(PrivilegeItem {
            key: "auth",
            label: if zh {
                "授权通道".into()
            } else {
                "authorization".into()
            },
            status: if root || sudo || polkit {
                PrivStatus::Ready
            } else {
                PrivStatus::Missing
            },
            detail: format!(
                "euid={} · sudo={} · polkit={}",
                if root { "root" } else { "user" },
                yes_no(sudo, zh),
                yes_no(polkit, zh)
            ),
            action: if zh {
                "S 打开 sudo 授权终端；P 查看 polkit".into()
            } else {
                "S opens a sudo terminal; P shows polkit".into()
            },
        });

        let helper = crate::memory::helper_path();
        let cap = helper
            .as_ref()
            .and_then(|path| has_cap_sys_ptrace(path))
            .unwrap_or(false);
        items.push(PrivilegeItem {
            key: "memory",
            label: if zh {
                "内存编辑 helper".into()
            } else {
                "memory helper".into()
            },
            status: if helper.is_some() && cap {
                PrivStatus::Ready
            } else if helper.is_some() {
                PrivStatus::NeedsRoot
            } else {
                PrivStatus::Missing
            },
            detail: helper
                .as_ref()
                .map(|path| format!("{} · CAP_SYS_PTRACE={}", path.display(), yes_no(cap, zh)))
                .unwrap_or_else(|| "rtop-mem-helper 未找到".into()),
            action: if zh {
                "M 在新终端执行 setcap（需要密码）".into()
            } else {
                "M runs setcap in a terminal (password required)".into()
            },
        });

        for (key, label_zh, label_en, path, desc_zh, desc_en) in [
            (
                "audit",
                "深度文件审计",
                "deep file audit",
                desktop::audit_helper_path(),
                "rtop-audit-helper（fanotify，root）",
                "rtop-audit-helper (fanotify, root)",
            ),
            (
                "ebpf",
                "eBPF syscall 审计",
                "eBPF syscall audit",
                desktop::ebpf_helper_path(),
                "rtop-ebpf-helper（libbpf，root）",
                "rtop-ebpf-helper (libbpf, root)",
            ),
            (
                "netcap",
                "网络抓包审计",
                "network capture",
                desktop::netcap_helper_path(),
                "rtop-netcap-helper（raw socket，root）",
                "rtop-netcap-helper (raw socket, root)",
            ),
        ] {
            items.push(PrivilegeItem {
                key,
                label: if zh { label_zh.into() } else { label_en.into() },
                status: if path.is_some() {
                    PrivStatus::NeedsRoot
                } else {
                    PrivStatus::Missing
                },
                detail: format!(
                    "{} · {}",
                    path.map(|path| path.display().to_string())
                        .unwrap_or_else(|| "helper 未找到".into()),
                    if zh { desc_zh } else { desc_en }
                ),
                action: if zh {
                    "在活动面板按 D/N 启动；需要 sudo 密码".into()
                } else {
                    "start with D/N in activity; sudo password required".into()
                },
            });
        }

        let tools = [
            ("parted", "分区表编辑"),
            ("sfdisk", "分区表备份/类型"),
            ("partprobe", "重读分区表"),
            ("udisksctl", "挂载/卸载"),
            ("nmcli", "网络配置"),
            ("systemctl", "systemd 服务"),
            ("hyprctl", "Hyprland 窗口/最小化"),
            ("nvidia-smi", "NVIDIA GPU"),
            ("lsblk", "块设备枚举"),
            ("setcap", "helper capability"),
            ("dd", "镜像写入"),
        ];
        for (tool, purpose) in tools {
            let found = which(tool).is_some();
            items.push(PrivilegeItem {
                key: "tool",
                label: tool.into(),
                status: if found {
                    PrivStatus::Ready
                } else {
                    PrivStatus::Missing
                },
                detail: if zh {
                    format!(
                        "{purpose} · {}",
                        if found {
                            "可用"
                        } else {
                            "未安装，功能会降级"
                        }
                    )
                } else {
                    format!(
                        "{purpose} · {}",
                        if found {
                            "available"
                        } else {
                            "missing; feature degrades"
                        }
                    )
                },
                action: if zh {
                    "安装对应系统包；rtop 会在缺失时提示".into()
                } else {
                    "install the corresponding package; rtop reports degradation".into()
                },
            });
        }

        Self {
            items,
            sudo,
            polkit,
            root,
        }
    }

    pub fn setup_commands(&self) -> Vec<String> {
        let mut lines = vec![
            "# Install the Rust helpers next to rtop".into(),
            "install -Dm755 target/release/rtop-mem-helper ~/.local/bin/rtop-mem-helper".into(),
            "install -Dm755 target/release/rtop-audit-helper ~/.local/bin/rtop-audit-helper".into(),
            "install -Dm755 target/release/rtop-netcap-helper ~/.local/bin/rtop-netcap-helper"
                .into(),
            "sudo setcap cap_sys_ptrace=ep ~/.local/bin/rtop-mem-helper".into(),
            String::new(),
            "# Root helpers are run via sudo when D/N is pressed".into(),
            "sudo ~/.local/bin/rtop-audit-helper --pid <PID> --output /tmp/audit.jsonl".into(),
            "sudo ~/.local/bin/rtop-netcap-helper --pid <PID> --output /tmp/net.jsonl".into(),
        ];
        lines.push(String::new());
        lines.push("# Missing tools on this system".into());
        for item in &self.items {
            if item.key == "tool" && item.status == PrivStatus::Missing {
                lines.push(format!("# {}", item.label));
            }
        }
        lines
    }

    pub fn ready_count(&self) -> (usize, usize) {
        let ready = self
            .items
            .iter()
            .filter(|item| item.status == PrivStatus::Ready)
            .count();
        (ready, self.items.len())
    }
}

fn yes_no(value: bool, zh: bool) -> &'static str {
    match (value, zh) {
        (true, true) => "是",
        (false, true) => "否",
        (true, false) => "yes",
        (false, false) => "no",
    }
}

pub fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

#[cfg(target_os = "linux")]
fn has_cap_sys_ptrace(path: &std::path::Path) -> Option<bool> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let name = CString::new("security.capability").ok()?;
    let mut buffer = [0u8; 24];
    let size = unsafe {
        libc::getxattr(
            path.as_ptr(),
            name.as_ptr(),
            buffer.as_mut_ptr() as *mut libc::c_void,
            buffer.len(),
        )
    };
    if size < 8 {
        return Some(false);
    }
    // VFS_CAP_REVISION_2: magic_etc at 0, permitted low word at 4.
    let magic = u32::from_le_bytes(buffer[0..4].try_into().ok()?);
    if magic & 0xff00_0000 != 0x0200_0000 {
        return Some(false);
    }
    let permitted = u32::from_le_bytes(buffer[4..8].try_into().ok()?);
    Some(permitted & (1 << 19) != 0)
}

#[cfg(not(target_os = "linux"))]
fn has_cap_sys_ptrace(_path: &std::path::Path) -> Option<bool> {
    None
}
