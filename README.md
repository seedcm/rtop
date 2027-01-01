# rtop — 系统信息查看、监视与修改工具

> 以 top 为基准、用 Rust 重写的、面向人的系统面板。
> A human-friendly, top-style system monitor and modifier written in Rust.

**中文** | [English](#english)

~~~text
 rtop 0.1.0 workstation  ·  Linux  ·  已运行 2天16小时            11:26:48  中文
 1 概览 │ 2 进程 │ 3 磁盘 │ 4 网络 │ 5 传感器 │ 6 服务 │ 7 硬件
CPU ██░░░░░░░░  18.4%   RAM ███░░░░░░░  32.9%   SWAP ░░░░░░  6%   LOAD 0.58 0.66 0.67   52°C   488 进程
╭ CPU ─────────────────────────────╮╭ 内存 ──────────────────────────╮╭ 系统 ────────────────────────╮
│Example CPU    ││10.1 GiB / 30.8 GiB              ││workstation                │
│16 物理 / 22 逻辑 · 739 MHz        ││RAM ████░░░░░░░░  32.9%          ││Linux Omarchy (7.3.6)         │
│CPU ██░░░░░░░░░░░░  18.4%         ││可用 20.7 GiB                    ││x86_64 · 2天16小时            │
│ 0 1%  1 19%  2 0%  3 2%  4 6%    ││缓存 17.5 GiB                    ││seedcm · /usr/bin/bash        │
│governor powersave · 400–4500 MHz ││SWP █░░░░░░░ 2.50/38.8 GiB       ││Hyprland · UTC+08:00          │
╰──────────────────────────────────╯╰─────────────────────────────────╯╰──────────────────────────────╯
 1-7 分区 · ↑↓ 选择 · Enter 详情 · x 操作 · / 搜索 · e 导出 · ? 帮助 · q 退出
进程：↑↓ 选择 · Enter 详情 · x 操作 · / 搜索 · s 排序 · w 监视 · e 导出            中文 · 488 进程 · 212 服务 · 33ms
~~~

网页面板（<code>rtop gui</code> 打开，支持中英双语、深浅主题、进程/服务操作）：

![rtop 网页面板 / web dashboard](docs/dashboard.png)

## 特性

- **七个分区**：概览、进程、磁盘、网络、传感器、服务、硬件，全部按人类阅读习惯排版。
- **引导式操作**：顶部分区是主入口；底部始终显示当前分区可用的下一步命令和一句说明；进入分区会弹出该区提示；操作菜单和命令面板每一项都带解释。
- **顶层快捷键 + 命令面板 + 鼠标**：常用操作一键完成，复杂操作通过 <code>:</code> 命令面板完成，鼠标可切换分区/选择行/滚动。
- **监视进程上下文**：开启监视后切换到磁盘/网络/服务/硬件，会自动在底部显示该进程/应用树的上下文：磁盘当前打开文件的 R/RW 路径和文件事件、真实 TCP/UDP 本地/远端地址、cgroup 服务/作用域单元、进程 CPU/RSS/线程/GPU/挂载点/网络接口。概览系统卡显示主网络的 IPv4 地址与实时 ↓/↑ 速率。
- **文件操作详情**：监视进程后按 <code>i</code> 打开文件操作列表，显示操作时间、动作、路径、大小、八进制权限、用户/用户组、inode、链接数、只读属性、访问/修改时间；<code>Enter</code> 显示相对于“首次观察到的可写内容”的行级 diff（无基线时显示当前内容），<code>O</code> 在新终端文件浏览器中打开该路径并选中目标文件。
- **应用/窗口名称与按应用显示**：进程表新增“应用/窗口”列（宽度 ≥90 时显示），显示 Hyprland 窗口类名与标题；<code>/</code> 搜索同时匹配进程名、命令、应用类名和窗口标题。选中带窗口的进程按 <code>a</code>，或按 <code>w</code> 监视后会进入该应用视图，列出窗口所属进程及其全部子孙进程；可对任一关联进程执行 <code>x</code> 操作，<code>Esc</code> 返回完整进程列表。
- **进程监视与焦点跟随**：选中进程按 <code>w</code> 开始监视，再按一次取消；监视后无论光标在哪个分区，按 <code>W</code> 都会打开/聚焦锁定该监视 PID 的悬浮面板。取消监视时弹窗最小化（失去焦点），重新监视时恢复并聚焦。
- **悬浮锁定面板与单一全局快捷键**：<code>rtop hotkey install</code> 只安装 <code>SUPER+ALT+R</code>。同一目标进程只保留一个面板；第一次打开，第二次最小化，第三次恢复。不同焦点进程可各有一个面板。面板内 <code>←/→</code> 在七个模块之间切换；详情打开时改为调整详情宽度。
- **所有 rtop 实例可见**：每个 TUI、弹窗和 watch 窗口注册到 per-user runtime 目录；任意界面按 <code>o</code> 可实时列出所有 rtop 交互进程、目标、状态（运行/暂停/最小化）、运行时长，并可暂停/恢复、最小化/恢复、关闭其他实例，避免无感知地堆积进程。
- **焦点监视独立窗口**：开启焦点跟随后自动创建 <code>rtop watch</code> 小窗口，只显示用户选择的进程/系统/硬件/GPU/电池字段；默认新增“进程绝对路径（EXE/CWD）”和“网络信息（当前连接、远端、上下行、状态）”，旧配置加载时也会自动补齐这两个字段。
- **锁定进程家族**：锁定面板的进程页显示主进程及其全部后代，主进程用 ★ 高亮；网络、磁盘、服务仍按主 PID 收敛。
- **进程级 GPU 可见性**：只有锁定进程实际打开了 DRM 渲染节点时才显示 GPU；不使用的进程不占用界面。
- **Rust 内存编辑器**：锁定面板按 <code>m</code> 打开映射、十六进制读写、精确/未知/再次扫描、结果表、冻结、保存/加载；独立 helper 提供窄权限 CAP_SYS_PTRACE。
- **GPU 实时信息**：概览新增 GPU 卡片，显示利用率、显存与温度（Linux 通过 libnvidia-ml（动态加载）或 sysfs；暂无数据时显示 —）。
- **后台采样**：/proc、hwmon、NVML 和网络/磁盘刷新在独立线程完成；传感器/GPU/块设备使用短 TTL 缓存，TUI 事件循环不再被采样阻塞。
- **模块详情**：磁盘、网络、传感器、硬件（以及进程/服务）按 <code>Enter</code> 打开详情；详情顶部列出该对象可用动作，<code>↑↓</code> 选择、<code>Enter</code> 执行、<code>Esc</code> 返回；磁盘详情实时显示读写速率、IOPS、温度、容量与挂载信息，窄终端会整屏显示详情。
- **文件浏览器与文件对照**：磁盘/硬件分区按 <code>F</code>（或 <code>:files [目录]</code>）打开全屏文件浏览器；默认显示隐藏文件，并为子目录计算/缓存大小（约 30 秒缓存，超时/超限显示 <code>≥</code> 估算值）。支持进入目录、创建文件/目录、重命名、删除、编辑、递归查找、修改八进制权限；进程/文件列表支持视口滚动，选中项移出屏幕时自动上滚。文件对照除新增/删除/修改摘要外，选中变化项按 <code>Enter</code> 可查看逐行内容差异（+/- 行、二进制/过大提示）。按 <code>Tab</code> 建立当前目录的对照基线，实时显示新增/删除/修改文件和路径；可添加多个对照点、手动停止/继续、设置变化数量或时长上限。权限不足会自动弹出 sudo 文件操作确认。
- **未监视时的实时文件变化**：主程序磁盘模块在未设置监视进程时，底部默认显示全局文件变化表：时间、创建/修改/读取/写入标识、应用名、PID、进程名、文件名/目录名、大小、完整路径；文件/文件夹列优先按实际名称分配宽度，大小与路径列在其右侧顺延；进入侧边详情后左侧使用紧凑列，完整名称和路径仍在详情中展示；基于 1 秒 /proc fd 采样，不需要 root，权限不足的进程自动略过。Tab 切到该窗格后可用 ↑↓ 移动光标，光标尽量保持在列表中间，仅在顶部/底部无更多项目时贴边；Enter 在右侧打开文件变化详情，完整显示时间、操作、应用、PID、进程、名称、类型、大小和路径，并列出“查看内容 / 新窗口打开 / 编辑 / 删除 / 执行”动作，Tab 在左侧文件列表与右侧详情之间切换；左侧 ↑↓ 选择文件并同步详情，右侧 ↑↓ 选择动作、Enter 执行；← 加宽、→ 缩窄、Esc 退出详情。查看和编辑会优先使用系统默认应用，并列出该 MIME 类型的已注册应用供选择。<code>s</code> 保存到默认记录目录，<code>S</code> 编辑保存路径。
- **网络模块上下分层与应用网络活动**：网络模块上半部分按接口项数实时占用内容高度（无多余空白），下半部分网络活动层紧随最后一项并随窗口缩放自动改变高度与列宽；未设置监视进程时默认显示“全系统网络活动”，尽量列出当前系统所有正在使用网络的进程（有 sudo 权限时包含所有用户，否则仅当前用户；x 菜单提供“获取 sudo 权限（全系统）”入口）。活动层支持 <code>/</code> 关键字过滤（应用/进程/PID/端口/远端/协议/状态），<code>s</code> 切换排序字段（时间/应用/PID/进程/本地端口/远端/上行/下行/持续/协议/状态）、<code>v</code> 反向、<code>c</code> 清空；活动记录包含：发生时间、应用、PID、进程、协议、状态、本地端口、远端 IP:端口、上下行速率、持续时间。Tab 切到活动窗格后 ↑↓ 选择，Enter 在右侧打开网络活动详情（完整字段 + 同 PID 网络历史），x 打开操作菜单：查看进程详情、加入监听、终止网络访问、网络抓包、编辑网络配置；<code>[</code>/<code>]</code> 调整活动层高度，配置项 <code>[ui] network_rows</code> 作为网络活动层最小保留行数（默认 12）。
- **可调信息面板高度**：<code>[</code>/<code>]</code> 减少/增加当前磁盘/网络/服务/硬件底部实时信息面板行数，并自动写入配置；也可手动设置 <code>[ui] context_rows</code>（4–30，默认 10）、<code>file_changes_rows</code>（4–30，默认 12）、<code>detail_width</code>（30–90，默认 52）和 <code>network_rows</code>（4–30，默认 12）。详情打开时 <code>←/→</code> 只调整详情宽度并保存，不再切模块（<code>←</code> 加宽、<code>→</code> 缩窄）。减少面板后，对应列表自动获得更多行。
- **自适应列宽**：表格文本列不再固定截断，按当前窗口宽度分配剩余空间；进程无窗口数据时隐藏“应用/窗口”列，把空间让给命令；磁盘优先扩展设备/挂载点，实时文件变化优先扩展路径列。固定数值列保持紧凑，详情页仍可通过 Enter 查看完整内容。
- **详情动作页**：列表放不下时使用省略号；选中对象按 <code>Enter</code> 打开详情，顶部列出可用动作，<code>↑↓</code> 选择、<code>Enter</code> 执行、<code>Esc</code> 返回；详情信息自动换行，<code>PgUp/PgDn</code> 滚动长信息。
- **磁盘操作与分区编辑**：硬件/磁盘分区可挂载/卸载、格式化、用 dd 制作启动 U 盘；分区表支持查看/备份/新建、创建/删除/调整/合并分区、设置类型/ESP 标志，以及修复 Windows NTFS/ESP 类型。所有破坏性操作在新终端中通过 sudo 确认，并自动备份分区表。
- **网络配置**：查看连接/网关/DNS/地址、重启/启停接口、修改 DNS/MTU、DHCP/静态 IPv4、VPN/WireGuard 启停、连接级代理以及软件源镜像提示；CLI 为 <code>rtop net</code>。
- **真实可用的修改能力**：信号、nice、CPU 亲和性、systemd 启停/自启、sysctl 读写；默认全部二次确认。
- **四类导出**：JSON、CSV、Markdown、纯文本，可导出当前完整快照。
- **HTTP API + 网页面板 + 守护进程 + systemd 用户服务**：<code>rtop gui</code> 一条命令打开面板。
- **中英双语**：界面、帮助、命令说明、报告、操作结果均可切换；<code>L</code> 或 <code>--lang en</code>。
- **核心零外部依赖**：监控/进程/传感器/页面为单二进制；分区编辑、格式化和网络配置按需调用系统的 parted/sfdisk、mkfs/udisksctl、nmcli，缺少工具时会给出错误提示。Linux 直接读取 /proc 与 /sys，跨平台基础信息由 sysinfo 提供。

## 安装

### 从源码

需要 Rust 1.89+（edition 2024）。Linux 为优先平台；macOS/Windows 可构建。

~~~bash
cd /home/user/src/rtop
cargo build --release
install -Dm755 target/release/rtop ~/.local/bin/rtop
install -Dm755 target/release/rtop-mem-helper ~/.local/bin/rtop-mem-helper
install -Dm755 target/release/rtop-audit-helper ~/.local/bin/rtop-audit-helper
install -Dm755 target/release/rtop-netcap-helper ~/.local/bin/rtop-netcap-helper
install -Dm755 target/release/rtop-ebpf-helper ~/.local/bin/rtop-ebpf-helper
# 或安装到 Cargo 的 bin 目录
cargo install --path . --locked
~~~

make release、make install、make test、make check 也提供了快捷入口。

### 平台依赖

- **Linux**：无强制额外依赖。systemd 只读列表与 NetworkManager 只读详情使用 libdbus（系统通常自带），服务/网络写操作仍需 systemctl/nmcli；hwmon 传感器、DMI、sysctl 为可选增强；GPU 名称走 sysfs + <code>pci.ids</code>，缺失时显示 PCI ID；焦点跟随优先使用 Hyprland 原生 IPC，X11 回退需要 <code>xdotool</code>。
- **macOS / Windows**：CPU、内存、进程、磁盘、网络、温度等基础信息通过 sysinfo 回退；systemd 服务、hwmon、sysctl、焦点跟随为 Linux 专属，界面会显示不支持提示。
- 终端建议至少 **80x24**；TUI 支持鼠标和大部分 xterm 兼容终端。

## 快速开始

~~~bash
rtop                       # 启动 TUI
rtop --lang en             # 英文界面
rtop -s processes          # 直接进入进程分区
rtop info                  # 一次性文本报告（管道/脚本友好）
rtop info -f json | jq     # JSON 快照
rtop processes -s mem -l 20
rtop export -f md -o ~/rtop.md
rtop gui                   # 启动守护进程并打开网页面板
rtop service install       # 安装 systemd 用户服务
rtop doctor                # 环境自检
rtop popup                 # 打开悬浮面板
rtop watch --follow-focus  # 打开焦点监视窗口
rtop hotkey install        # 安装 Omarchy/Hyprland 全局快捷键
rtop disk list             # 查看磁盘与分区
rtop disk table /dev/nvme0n1        # 分区表（只读）
rtop disk repair-windows /dev/nvme0n1 --dry-run  # 预览 Windows/ESP 修复
rtop net show wlan0    # 网络/VPN/代理详情
:files /var/log            # TUI 内打开文件浏览器（Tab 切文件对照）
~~~

当标准输出不是终端时，直接执行 <code>rtop</code> 会自动输出文本报告，方便 <code>rtop | less</code> 或脚本调用；显式 <code>rtop tui</code> 在非交互终端会报错。

## TUI 使用

### 全局

| 键 | 作用 |
| --- | --- |
| <code>1</code>–<code>7</code> | 直达分区 |
| <code>←</code> / <code>→</code> | 上一 / 下一分区（面板内同样适用） |
| <code>Tab</code> / <code>Shift+Tab</code> | 当前模块内列表/详情/上下文窗格切换；文件对照页仍用 Tab 切文件/对照 |
| <code>:</code> | 命令面板（带说明、补全、示例） |
| <code>?</code> / <code>F1</code> | 完整帮助（按键 + 全部命令说明） |
| <code>L</code> | 中英文切换 |
| <code>T</code> | 深色/浅色主题切换 |
| <code>p</code> / <code>r</code> | 暂停 / 立即刷新 |
| <code>+</code> / <code>-</code> | 加快 / 放慢刷新（200–60000 ms） |
| <code>m</code> | 锁定面板内存编辑（映射/扫描/冻结/Hex） |
| <code>e</code> | 导出对话框（JSON/CSV/Markdown/文本） |
| <code>q</code> / <code>Ctrl+C</code> | 退出 |

### 列表与分区

| 键 | 作用 |
| --- | --- |
| <code>↑↓</code> / <code>j k</code> | 移动选择 |
| <code>g</code> / <code>G</code> | 跳到开头 / 结尾 |
| <code>PgUp</code> / <code>PgDn</code> | 翻页 |
| <code>/</code> | 搜索（进程、服务） |
| <code>c</code> / <code>Esc</code> | 清除搜索 / 关闭详情 |
| <code>s</code> / <code>v</code> | 切换排序字段 / 方向（进程） |
| <code>Enter</code> | 所有模块打开动作详情；↑↓ 选择动作，Enter 执行，Esc 返回；PgUp/PgDn 滚动详情信息 |
| <code>a</code> | 进程区进入窗口所属应用视图 |
| <code>x</code> | 打开当前模块带说明的操作菜单 |
| <code>o</code> | 打开 rtop 实例管理：所有 TUI/弹窗/watch、状态、暂停/最小化/关闭 |
| <code>F</code> | 在磁盘/硬件分区打开选中挂载点的文件浏览器 |
| <code>A</code> | 锁定/监视进程的活动记录；<code>D</code> 启动深度文件审计 |
| <code>i</code> | 监视进程的文件操作详情；<code>O</code> 新窗口打开选中路径 |
| <code>:files [目录]</code> | 从任意分区打开文件浏览器；<code>Tab</code> 切到文件对照 |
| <code>w</code> | 开关选中进程的监视；再次按下取消（常驻监视条 + 行 <code>◉</code>/高亮） |
| <code>W</code> | 只要存在监视对象，任意分区/光标位置都打开或聚焦锁定该对象的弹窗；取消监视时最小化弹窗 |
| <code>f</code> | 跟随焦点窗口 |
| <code>e</code> | 导出当前快照 |

鼠标：单击顶部分区切换；单击表格行选择，再次单击同一行打开详情；滚轮移动选择。

### 悬浮面板、全局快捷键与监视窗口

- 在别的窗口工作时按 <code>SUPER + ALT + R</code>：
  - 当前焦点进程没有面板：打开一个锁定该进程的新面板；
  - 已有运行中的面板：最小化它（进程、设置、暂停状态和几何位置保留）；
  - 已最小化：恢复它；
  - 当前焦点进程没有面板、但存在最近最小化的面板：先恢复最近最小化的面板（避免无感知堆积）。
- 同一目标 PID 只允许一个弹窗；再次呼出只会切换该弹窗。不同焦点进程可各有一个。
- 面板内用 <code>← / →</code> 或 <code>1-7</code> 在七个模块之间切换，详情打开时 <code>←</code> 加宽、<code>→</code> 缩窄；<code>Tab</code> 不再切模块，而是在当前模块的列表、详情、上下文窗格之间切换。
- 锁定后：进程页显示主进程及其全部后代，<code>★</code> 高亮主进程；磁盘只显示主进程 cwd/exe 所在挂载点；网络只显示主进程持有的 TCP/UDP socket；服务只显示其 cgroup 所属 systemd unit。概览显示该进程与环境；传感器/硬件提供只读主机上下文。
- 锁定弹窗的**可执行操作**严格限制在该进程：进程信号/nice/affinity 只接受主进程家族，服务只接受其所属 unit；文件浏览器只允许主进程 cwd 与可执行目录范围（符号链接越界也会被拒绝），文件对照同样受限；主机磁盘/分区、网络配置、VPN/代理、sysctl、全系统导出在锁定弹窗中被禁用。独立运行的 TUI 和 CLI 不受此限制，面向全系统/全硬件。
- GPU 只有在锁定进程实际打开 DRM 渲染节点时才显示；不使用 GPU 的进程不会出现 GPU 条带。
- 按 <code>m</code> 打开内存编辑器：映射 / 扫描 / 结果 / 修改表 / Hex 五页；支持 u8..u64、i8..i64、f32/f64、UTF-8，精确/未知/变化/未变化/增减过滤，冻结与 JSON 表保存。
- 内存编辑只针对锁定进程；写入立即生效。首次使用若提示权限受限，按 <code>P</code> 在新终端执行一次 <code>sudo setcap cap_sys_ptrace=ep ~/.local/bin/rtop-mem-helper</code>；面板会在 60 秒内自动检测并重试，也可按 <code>R</code> 立即重试。helper 以你的用户身份运行，只接受同 UID 的单一目标进程。
- 手动 <code>rtop popup --toggle</code> 仍用于切换一个普通（未锁定）面板；热键使用 <code>rtop popup --toggle-focus</code>。
- 彻底关闭不再依赖“主程序”：任意 rtop 交互界面按 <code>o</code> 打开实例管理，选中其他实例按 <code>x</code> 确认关闭；当前实例不能从自身管理器关闭，按 <code>q</code> 退出。
- 实例管理只列出 TUI、锁定弹窗和 watch 窗口；一次性 CLI 报告命令执行完即退出，不登记。
- 修改 <code>rtop.toml</code> 的 <code>[hotkeys]</code>（只有 <code>popup</code> 一项）后执行 <code>rtop hotkey install</code>；<code>rtop hotkey check</code> 检查冲突，<code>rtop hotkey print</code> 打印生成的配置，<code>rtop hotkey uninstall</code> 移除。
- Omarchy/Hyprland 安装会写入 <code>~/.config/hypr/rtop.lua</code>，在 <code>hyprland.lua</code> 中添加一行 <code>require("hypr.rtop")</code>，备份后执行 <code>hyprctl reload</code> 与 <code>hyprctl configerrors</code>；若校验失败会自动恢复备份。
- 其他桌面可用 <code>rtop hotkey print --backend hyprland|sway|sxhkd</code> 生成配置片段。
- TUI 中按 <code>f</code> 开启焦点跟随时，会自动打开一个独立的 <code>rtop watch</code> 浮动窗口；再次按 <code>f</code> 关闭。小窗口只显示 <code>[watch] fields</code> 中列出的字段。按 <code>f</code> 时不会把 rtop 所在终端误当成目标：如果之前用 <code>x → 监视</code> 选过进程，新窗口以该 PID 为初始目标，之后焦点变化再更新。
- <code>rtop watch --list-fields</code> 列出全部字段（含 <code>process.path</code>、<code>process.network</code>）；<code>rtop watch --fields process.cpu,gpu,battery</code> 可临时覆盖；窗口内 <code>p</code> 暂停、<code>r</code> 刷新、<code>f</code> 切换跟随/固定、<code>L</code> 语言、<code>T</code> 主题、<code>q</code> 退出。

### 内存编辑（仅锁定面板）

- 锁定面板按 <code>m</code> 进入五页内存工作区：映射、扫描、结果、修改表、Hex。<code>1-5</code> 切页，<code>j/k</code> 选择，<code>Esc</code>/<code>m</code> 返回。
- 扫描：<code>i</code> 输入数值，<code>Enter</code> 首次精确扫描，<code>u</code> 未知值扫描，<code>n</code> 再次扫描；<code>t</code> 类型、<code>g</code> 范围、<code>a</code> 对齐、<code>p</code> 变化过滤、<code>/</code> 路径过滤。
- 结果：<code>a</code> 加入修改表，<code>e</code> 改值，<code>n</code> 再次扫描，<code>p</code> 过滤，<code>v</code> Hex。
- 修改表：<code>f</code> 冻结，<code>e</code> 改值，<code>d</code> 说明，<code>x</code> 删除，<code>s</code>/<code>l</code> 保存/加载，<code>c</code> 清空。
- Hex：<code>g</code> 跳转地址，<code>w</code> 写入十六进制字节，<code>r</code> 刷新，<code>PgUp/PgDn</code> 翻页。
- 首次使用若显示“权限受限”，按 <code>P</code> 在新终端执行一次 <code>sudo setcap cap_sys_ptrace=ep ~/.local/bin/rtop-mem-helper</code>；设置完成后面板会自动重试（最多等待 60 秒），也可按 <code>R</code> 立即重试。helper 是独立 Rust 二进制，以当前用户运行，只接受同 UID 的单一目标进程。

### 硬件、磁盘与分区编辑

- 进入硬件分区，选中设备后按 <code>x</code>：可挂载/卸载；可移动、未挂载、非系统盘还可以格式化为 ext4/exFAT/FAT32/Btrfs，或输入 ISO/IMG 用 dd 写入 U 盘。
- 同一菜单下的“分区表/创建/删除/调整/标志/类型/修复 Windows/合并/备份/重读”会预填命令面板；输入参数后按 Enter，再在确认框按 <code>y</code> 执行。命令会在新终端中通过 sudo 请求密码。
- 分区命令示例：

~~~bash
rtop disk table /dev/nvme0n1
rtop disk backup /dev/nvme0n1
rtop disk add /dev/nvme0n1 50% 60% --fs-type ext4 --yes
rtop disk resize /dev/nvme0n1 2 100% --yes
rtop disk delete /dev/nvme0n1 5 --yes
rtop disk flag /dev/nvme0n1 1 esp --yes
rtop disk type /dev/nvme0n1 2 EBD0A0A2-B9E5-4433-87C0-68B6B72699C7 --yes
rtop disk repair-windows /dev/nvme0n1 --esp 1 --windows 2 --yes
~~~

- 修复 Windows 会修正 NTFS/ESP 的分区类型和 ESP 标志并 <code>partprobe</code>；它不会替你改写 GRUB/systemd-boot 配置。若分区能识别但仍无法启动，仍需要 <code>update-grub</code> / <code>bootctl</code> / <code>os-prober</code> 等引导器操作。
- 格式化和 dd 会在新的终端窗口中通过 sudo 执行，便于输入密码、查看 dd 进度；完成后 TUI 会自动刷新。已挂载设备、系统盘、以及仍有分区挂载的整盘会被拒绝格式化；非可移动设备只能通过 CLI 的 <code>--force</code> 显式放行。
- 分区编辑会修改真实分区表；请先备份并确认目标盘。合并只支持“前一个分区 + 紧跟其后的分区”，且会删除后一个分区中的数据。系统盘也可被显式指定，风险由操作者承担。
- 文件浏览器：默认显示隐藏文件，目录大小按 30 秒缓存估算（超时/超限前缀 <code>≥</code>）；<code>Enter</code> 进入目录，普通文件则打开系统默认应用/应用选择菜单；<code>Backspace</code> 返回上级，<code>n</code>/<code>N</code> 新建文件/目录，<code>r</code> 重命名，<code>d</code> 删除，<code>c</code> 改权限，<code>e</code> 打开系统编辑器/应用选择菜单，<code>/</code> 过滤，<code>F</code> 递归查找，<code>a</code> 将选中文件/目录设为对照点，<code>S</code> 切换 ROOT 模式。直接操作遇到权限不足会自动请求 sudo 文件操作。
- 文件对照：文件浏览器内按 <code>Tab</code>；<code>s</code> 停止/继续，<code>a</code> 把当前目录追加为对照点，<code>c</code> 重置基线，<code>m</code> 设置变化数量上限，<code>t</code> 设置记录时长上限，<code>r</code> 立即重扫；选中变化项按 <code>Enter</code> 查看具体内容差异（+/- 行）。基线文本最多 512 KiB/文件、32 MiB 总量；二进制或超限文件只提示类型/大小。对照的“是否修改”仍基于路径、大小、mtime、权限等元数据，不读取文件内容哈希，目录扫描上限为 20,000 项。
- 锁定弹窗内文件浏览器、文件对照及 root 文件操作都限制在主进程 cwd/可执行目录内；不能通过 <code>:files /other</code>、符号链接、重命名或 sudo 绕过。

### 权限与依赖中心

- 任意界面按 <code>Y</code> 打开权限中心：检测 root/sudo/polkit、四个 Rust helper、capability 以及 parted/sfdisk/nmcli/systemctl/hyprctl 等外部能力。
- 原生移植：接口 TCP 连接统计使用 Rust netlink <code>sock_diag</code>；应用级网络活动需要 <code>ss -tinup</code> 的进程/字节计数（缺失时活动层为空），仅显示当前用户可见进程；Hyprland 窗口/焦点查询、关闭、reload/configerrors 走原生 Unix socket，<code>hyprctl</code> 仅保留兼容回退；NVIDIA 指标通过动态加载 libnvidia-ml 获取，不再启动 <code>nvidia-smi</code>；GPU 名称走 sysfs + <code>pci.ids</code>，不再依赖 <code>lspci</code>；分区枚举走 sysfs + udev + mountinfo，不再依赖 <code>lsblk</code>；分区表的 parted/sfdisk 仍只用于写入操作；systemd 服务列表改为只读 libdbus（ListUnits/ListUnitFiles），NetworkManager 设备/连接/IP/DNS 只读详情改为 D-Bus（GetDevices/GetDeviceByIpIface/GetAll）；服务与网络写操作仍走 <code>systemctl</code>/<code>nmcli</code> 并保留回退。
- <code>S</code> 打开 sudo 授权终端，<code>P</code> 查看 polkit 通道，<code>M</code> 为内存 helper 执行 setcap，<code>I</code> 查看安装 helper/依赖的命令，<code>R</code> 刷新。
- 遇到权限不足时，磁盘/网络/文件/审计等功能都会打开授权终端或保留可重试操作；sysctl 写入在非 root 时自动回退到 sudo 终端。权限中心不会让功能静默失败。
- 深度文件审计/网络抓包/eBPF 的 sudo 窗口会明确显示“请求权限 → 获取成功/密码错误 → 重试”，helper 就绪后写入 ready 状态；审计运行期间窗口保持打开是必要的，关闭会停止审计。密码错误/取消时按 Enter 重试，Ctrl+C 退出。
- 活动记录/文件操作页按 <code>s</code> 保存到默认目录 <code>$XDG_DATA_HOME/rtop/records</code>（通常 <code>~/.local/share/rtop/records</code>），按 <code>S</code> 编辑保存路径；JSON 包含事件、路径、连接和文件元数据/当前文本。
- 退出活动记录（Esc/A/q）会自动向审计 helper 终端发送终止，并用非交互 sudo pkill 兜底结束残留的 audit/netcap/eBPF helper。
- 底部快捷键会按窗口宽度自动换成多行；活动/文件操作页的 footer 也使用同一换行策略。

### 进程活动记录

- 锁定或监视一个进程后按 <code>A</code> 打开活动面板；1 秒采样。
- 记录：当前打开的文件及读/写标志、写打开文件的 size/mtime 变化、新/关闭 TCP/UDP 连接、子进程启动/退出、目标家族执行 <code>systemctl stop/start/restart</code> 等命令。
- 这是**尽力而为**：瞬时 open/read/write、极短子进程可能漏记；连接只显示本地/远端地址，不显示完整 HTTPS URL。
- 按 <code>D</code> 可启动**深度文件审计**：需要 sudo 密码和已安装的 <code>rtop-audit-helper</code>（fanotify，root）。它会补充文件 open/access/read/write/close 事件及 PID/路径；关闭该 sudo 终端即可停止。深度审计仍不解析 HTTPS 内容，也不替代完整 syscall/audit。
- 按 <code>N</code> 可启动**网络地址审计**：需要 sudo 密码和已安装的 <code>rtop-netcap-helper</code>（原始套接字，CAP_NET_RAW）。它补充目标家族的 DNS 查询名、TLS SNI、明文 HTTP Host 及远端地址；不解析 HTTPS 正文/完整路径。
- 按 <code>E</code> 可启动 **eBPF syscall 审计**：需要 sudo 密码和 <code>rtop-ebpf-helper</code>（libbpf；openat/execve/connect）。它补充事件级文件打开、进程执行和 connect，但仅主 PID、需要 Linux 内核 BTF/BPF 权限；加载失败时在活动面板提示并回退到 fanotify/netcap。
- 面板内 <code>p</code> 暂停/继续，<code>c</code> 清空，<code>r</code> 立即采样，<code>↑↓</code> 滚动。

### 网络配置

- 网络分区按 <code>Enter</code> 查看连接、网关、DNS、地址、速率、VPN/WireGuard 和代理；<code>Tab</code> 切到下方应用网络活动层，<code>Enter</code> 在右侧打开活动详情和历史，<code>x</code> 打开活动操作菜单（查看进程详情、加入监听、终止网络访问、网络抓包、编辑网络配置）；接口列表焦点下 <code>x</code> 仍打开接口操作菜单。
- 支持：重启/启用/关闭接口、修改 DNS、修改 MTU、切回 DHCP、设置静态 IPv4、启动/停止/编辑 VPN、设置/关闭连接代理、启停 NetworkManager，以及查看/编辑软件源镜像。
- 所有写操作都会二次确认并在 sudo 终端中执行；完成后 TUI 会自动刷新网络与 VPN/代理信息。
- 软件源镜像：<code>rtop net mirror</code> 显示 <code>sudoedit /etc/pacman.d/mirrorlist</code> 与 <code>pacman -Syy</code> 提示；<code>rtop net mirror-edit</code>（或网络操作菜单中的“编辑软件源镜像…”）会在 sudo 终端中用 <code>vi</code> 打开 mirrorlist，关闭后可运行 <code>sudo pacman -Syy</code>。
- 建议先把 rtop 安装到固定路径（如 <code>~/.local/bin/rtop</code>）再执行 <code>rtop hotkey install</code>，因为绑定记录的是当前可执行文件路径。

### 命令面板

输入 <code>:</code> 后，面板会列出匹配命令的用法与中英文说明，<code>Tab</code> 补全命令名，<code>Enter</code> 执行，<code>Esc</code> 关闭。常用：

~~~text
:section services        切换分区（也接受 6 或服务）
:sort mem desc           进程按内存降序
:filter firefox          过滤进程（服务分区过滤服务）
:clear                   清除过滤
:export md ~/rtop.md     导出 Markdown
:signal 1234 TERM        发送信号（等同 :kill 1234 TERM）
:nice 1234 5             调整 nice
:affinity 1234 0-3,6     绑定 CPU（Linux）
:service nginx restart --user   管理 user 级服务
:watch 1234              监视进程；:watch off 取消
:follow on               跟随焦点窗口
:sysctl get vm.swappiness
:sysctl set vm.swappiness 10
:disk list
:disk mount /dev/sdb1
:disk format /dev/sdb1 exfat --label USB
:disk dd ~/boot.iso /dev/sdb
:lang en / :theme light / :refresh 1000 / :pause / :save
~~~

### 引导设计

- 顶部分区栏是主要命令入口。
- 底部提示栏随分区变化，只显示当前真正可用的下一层命令。
- 切换分区会短暂显示该分区说明（例如“进程：Enter 详情 · x 操作 · / 搜索 · s 排序”）。
- <code>x</code> 操作菜单中每一项都有作用说明；<code>?</code> 帮助列出全部按键/命令及说明。
- 所有修改都先展示目标与后果，再要求确认。

## CLI 参考

~~~text
rtop [--lang auto|zh|en] [COMMAND]
~~~

| 命令 | 说明 |
| --- | --- |
| <code>rtop</code> / <code>rtop tui</code> | 启动 TUI（<code>-s</code> 分区、<code>--refresh</code> 毫秒、<code>-w</code> 监视 PID） |
| <code>rtop info</code> | 文本/JSON/Markdown/CSV 快照（<code>-f</code>、<code>-n</code>、<code>--no-services</code>、<code>--no-hardware</code>） |
| <code>rtop processes</code> | 进程表（<code>-s</code> 排序、<code>-l</code> 条数、<code>-f</code> 过滤、<code>-o table/json/csv</code>） |
| <code>rtop export</code> | 导出快照（<code>-f json/csv/md/text</code>、<code>-o PATH</code>，<code>-</code> 表示 stdout） |
| <code>rtop popup</code> | 锁定当前焦点并打开新面板（<code>--lock-focus</code>、<code>-s 分区</code>）；<code>--toggle-focus</code> 为热键使用的去重/最小化/恢复；<code>--toggle</code> 用于单个普通面板 |
| <code>rtop watch</code> | 焦点监视窗口（<code>-p PID</code>、<code>--follow-focus</code>、<code>-f 字段</code>、<code>--list-fields</code>） |
| <code>rtop hotkey</code> | 全局快捷键：<code>print</code> / <code>install [--force]</code> / <code>uninstall</code> / <code>check</code> |
| <code>rtop disk</code> | 磁盘/分区：<code>list</code> / <code>table</code> / <code>backup</code> / <code>mount</code> / <code>unmount</code> / <code>format --fs ... --yes</code> / <code>add</code> / <code>delete</code> / <code>resize</code> / <code>flag</code> / <code>type</code> / <code>merge</code> / <code>repair-windows</code> / <code>probe</code> / <code>dd</code> |
| <code>rtop net</code> | 网络：<code>show</code> / <code>up</code> / <code>down</code> / <code>restart</code> / <code>dns</code> / <code>mtu</code> / <code>dhcp</code> / <code>static</code> / <code>vpn-list</code> / <code>vpn-up</code> / <code>vpn-down</code> / <code>vpn-edit</code> / <code>proxy-show</code> / <code>proxy-set</code> / <code>proxy-off</code> / <code>networking-on</code> / <code>networking-off</code> / <code>mirror</code> / <code>mirror-edit</code> |
| <code>rtop file</code> | root 文件操作：<code>mkdir</code> / <code>touch</code> / <code>rm --yes</code> / <code>mv</code> / <code>chmod</code>；供文件浏览器 sudo 流程调用 |
| <code>rtop daemon</code> | 后台采样 + HTTP API（<code>-b ADDR</code>、<code>--token</code>、<code>--open</code>） |
| <code>rtop gui</code> | 守护进程 + 打开网页面板 |
| <code>rtop service</code> | systemd 用户服务：<code>install [--print] [--bind]</code> / <code>uninstall</code> / <code>status</code> |
| <code>rtop doctor</code> | 环境/数据源/API/导出目录自检 |
| <code>rtop config</code> | <code>path</code> / <code>show</code> / <code>init [--force]</code> / <code>check</code> |

所有子命令的帮助都是中英文并列，例如 <code>rtop info --help</code>、<code>rtop --help</code>。

## 配置

配置路径按顺序解析：<code>RTOP_CONFIG</code> → <code>$XDG_CONFIG_HOME/rtop/rtop.toml</code> → <code>~/.config/rtop/rtop.toml</code>（Windows 使用 <code>%APPDATA%</code>）。

~~~toml
refresh_ms = 1500          # 200–60000
theme = "auto"             # auto / dark / light
language = "auto"          # auto / zh / en
api_bind = "127.0.0.1:8642"
api_token = ""             # 远程访问时务必设置
confirm_actions = true
show_kernel_threads = true
history_points = 60
process_limit = 2000
export_dir = "/home/you/rtop-exports"   # 支持 ~/ 前缀
watch_pid = 1234
follow_focus = false

[hotkeys]
enabled = true
popup = "SUPER + ALT + R"   # 唯一全局快捷键；切换当前焦点进程的弹窗

[watch]
fields = ["focus.title", "process.name", "process.cpu", "process.mem", "process.rss", "process.threads", "process.io", "process.path", "process.network", "system.cpu", "system.mem", "system.load", "system.temp", "gpu", "battery"]
interval_ms = 1000
auto_window = true

[desktop]
terminal = "foot"      # 留空自动检测 foot/kitty/alacritty/ghostty/wezterm/xterm
popup_width = 1100
popup_height = 760
watch_width = 760
watch_height = 620
~~~

<code>rtop config init</code> 写入默认配置；<code>rtop config check</code> 校验；TUI 中 <code>:save</code> 保存当前会话设置。

## HTTP API

默认只监听 <code>127.0.0.1:8642</code>。

~~~bash
rtop daemon                       # 无令牌（仅回环）
rtop daemon --bind 0.0.0.0:8642   # 自动生成令牌并打印
rtop daemon --token my-secret     # 显式令牌
~~~

认证：只要配置了 <code>api_token</code>，或绑定非回环地址（自动生成令牌），所有 API 请求都需要：

~~~http
Authorization: Bearer <token>
~~~

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | <code>/</code> | 内置网页面板（公开） |
| GET | <code>/api/v1/health</code> | 健康检查/版本/主机名 |
| GET | <code>/api/v1/snapshot</code> | 完整快照（schema_version=1） |
| GET | <code>/api/v1/processes?sort=cpu&amp;order=desc&amp;limit=100&amp;filter=fire</code> | 过滤/排序后的进程 |
| GET | <code>/api/v1/process/PID</code> | 单进程 |
| GET | <code>/api/v1/services?scope=all&amp;filter=ssh</code> | 服务列表 |
| GET | <code>/api/v1/sysctl?prefix=vm.</code> | 内核参数（Linux） |
| GET | <code>/api/v1/focus</code> | 焦点窗口 |
| GET | <code>/metrics</code> | Prometheus 文本指标（受令牌保护） |
| POST | <code>/api/v1/process/PID/signal</code> | body <code>{"signal":"TERM"}</code> |
| POST | <code>/api/v1/process/PID/nice</code> | body <code>{"nice":5}</code> |
| POST | <code>/api/v1/service/NAME/ACTION?scope=system</code> | start/stop/restart/enable/disable；scope 可为 system 或 user |
| POST | <code>/api/v1/sysctl</code> | body <code>{"key":"vm.swappiness","value":"10"}</code> |

示例：

~~~bash
curl -s localhost:8642/api/v1/snapshot | jq '.cpu.usage_percent'
curl -s 'localhost:8642/api/v1/processes?sort=mem&limit=5'
curl -s -X POST localhost:8642/api/v1/process/1234/signal -H 'Content-Type: application/json' -d '{"signal":"TERM"}'
curl -s -X POST 'localhost:8642/api/v1/service/sshd/restart?scope=system'
curl -s localhost:8642/metrics | grep rtop_cpu
~~~

快照中的 GPU 字段：<code>utilization_percent</code>、<code>memory_used_bytes</code>、<code>memory_total_bytes</code>、<code>temperature_c</code>、<code>power_w</code>；块设备新增 <code>path</code>、<code>parent</code>、<code>mountpoints</code>、<code>fstype</code>、<code>is_system</code>。磁盘格式化/dd 属于高风险写操作，只通过本地 CLI/TUI 提供，不开放 HTTP API。

网页面板：<code>rtop gui</code> 或在浏览器打开 <code>http://127.0.0.1:8642/</code>。面板支持中英切换、深浅主题、实时图表、GPU 卡片、进程/服务操作、令牌设置与 JSON 导出。

## 修改能力与安全

- **进程**：SIGTERM/SIGKILL/SIGINT/SIGHUP/SIGQUIT/SIGUSR1/SIGUSR2/SIGSTOP/SIGCONT；nice（-20..19）；CPU 亲和性（仅 Linux）。
- **服务**：systemd system/user 服务的 start/stop/restart/enable/disable。
- **系统**：sysctl 读取/写入（写入通常需要 root）。
- **磁盘**：挂载/卸载；格式化与 dd 只接受未挂载、非系统、可移动设备（CLI <code>--force</code> 可放行非可移动设备），必须加 <code>--yes</code>，需要 root；TUI 会在新终端中以 sudo 执行并显示进度。
- **分区表**：查看/备份；新建表、创建/删除/调整/合并分区、设置类型/标志、修复 Windows NTFS/ESP。破坏性操作必须 <code>--yes</code>，需要 root，执行前自动用 <code>sfdisk --dump</code> 备份；合并会删除后一个分区。不会自动修改 GRUB/systemd-boot。
- **网络**：接口启停/重启、DNS/MTU/DHCP/静态 IPv4、VPN/WireGuard 启停与 nmcli 编辑、连接代理、NetworkManager 启停；需要 root，TUI 通过 sudo 终端二次确认。软件源镜像可在 sudo 终端中编辑，但不会自动选择最快源。
- **实例关闭**：任意实例管理浮层可关闭其他 TUI/弹窗/watch；当前实例用 <code>q</code> 退出。关闭通过命令文件请求，2 秒未退出才回退 SIGTERM；不提供“停止刷新”以外的进程暂停，也不提供重启。
- **选择显示内容**：<code>[watch] fields</code> 决定焦点监视窗口显示哪些信息；<code>rtop watch --fields</code> 可临时覆盖。
- **确认**：默认所有修改都弹出确认框；<code>confirm_actions = false</code> 可关闭（不建议）。内存写入通过显式地址/值输入执行，不经过通用确认框，错误地址可能使目标进程崩溃。
- **内存 helper**：只在需要读取非子进程时使用；helper 是独立二进制，带 <code>cap_sys_ptrace=ep</code>，以当前用户运行、只服务同 UID 的单目标，不修改 ptrace_scope，也不以 root 运行。
- **拒绝危险目标**：PID 0、PID 1（init/systemd）、rtop 自身。
- **权限边界**：只做调用者权限允许的事，不主动提权；失败会显示权限提示，不会静默。
- **API 暴露**：绑定非回环地址会自动生成令牌；请勿在无令牌情况下把守护进程暴露到网络。
- **不做的事**：不直接写硬件寄存器、不改内核模块、不执行任意 shell 字符串；服务名、sysctl key、磁盘设备路径与文件系统类型都经过校验。
- **磁盘保护**：系统盘及其所有分区标记为 system，拒绝格式化/dd；已挂载设备先卸载；设备分辨率与镜像大小会校验。

## 平台支持

| 能力 | Linux | macOS | Windows |
| --- | --- | --- | --- |
| CPU/内存/进程/磁盘/网络 | 支持；分区编辑、网络配置/VPN/代理为 Linux 专用 | sysinfo + /proc/sys + parted/nmcli | sysinfo |
| hwmon 传感器/温度 | 支持 | 部分 | 部分 |
| systemd 服务 | 支持 | — | — |
| DMI/GPU/电池/块设备 | 支持 | 部分 | 部分 |
| sysctl | 支持 | — | — |
| 信号/nice | 支持 | 支持 | 终止进程 |
| CPU 亲和性 | 支持 | — | — |
| 焦点窗口跟随 | Hyprland/X11 | — | — |
| GPU 实时指标 | NVML（libnvidia-ml）/ sysfs | — | — |
| 磁盘挂载/格式化/dd | udisks/mkfs/dd | — | — |
| 内存编辑 | /proc + 可选 CAP_SYS_PTRACE helper | — | — |
| 全局快捷键安装 | Omarchy/Hyprland Lua | 打印片段 | 打印片段 |

macOS/Windows 代码路径与 Linux 专属功能通过条件编译隔离；模块通过 sysinfo 提供跨平台回退。Linux 是当前主要测试平台，Windows（x86_64-pc-windows-gnu）与 macOS（x86_64-apple-darwin）已完成 cargo check 交叉编译验证。

## 设计

~~~text
src/
  model.rs        快照数据模型（可 serde 序列化）
  collect/        sysinfo + Linux /proc、/sys、DMI、hwmon、systemd、sysctl
  focus.rs        Hyprland / X11 焦点窗口检测
  actions.rs      信号、nice、亲和性、systemd、sysctl（双语结果，可测试命令构造）
  commands.rs     命令面板解析 + 双语命令说明
  app.rs          TUI 状态机、键鼠、确认、导出、监视/跟随
  ui/             ratatui 界面：概览、进程、资源、服务、硬件、弹窗
  report.rs       中英文文本/Markdown 报告
  export.rs       JSON/CSV/Markdown/文本导出
  api/            无依赖 HTTP/JSON 服务、路由、令牌、Prometheus
  daemon.rs       采样线程 + API 守护
  service.rs      systemd 用户服务 unit 生成与安装
  cli.rs          clap 命令行（中英帮助）
  tui.rs          终端初始化/事件循环/恢复
~~~

数据流：收集器按配置间隔生成 Snapshot，TUI/CLI/API/面板只读快照；修改动作独立于采集，执行后强制刷新。HTTP 服务使用手写 HTTP/1.1 解析与线程，不引入异步运行时；TUI 使用 ratatui/crossterm；系统信息使用 sysinfo 与 Linux 官方文件接口。

## 测试与验证

~~~bash
cargo test
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build --release
~~~

核心逻辑（解析、排序、过滤、命令解析、令牌/HTTP、导出、报告、动作校验、磁盘/分区命令构造、网络命令构造、实例注册/状态、文件浏览/对照/快照、磁盘 I/O 解析、内存访问/扫描、TUI 状态与渲染）覆盖 204 个库单元测试 + 2 个 helper 单元测试 + 2 个端到端 CLI 冒烟测试；systemd 与 NetworkManager 只读 D-Bus 已实测；权限中心、Rust netlink、Hyprland IPC、sysfs+pci.ids 已做界面/命令验证；eBPF helper 已构建，实际加载需要 sudo/root 验证。本轮在 Omarchy/Hyprland 实机验证了 TUI、后台采样不阻塞输入、按 PID 去重的热键面板、第二次最小化/第三次恢复、实例注册与跨进程暂停/关闭、实例管理浮层、关联进程树与主进程高亮、锁定进程的进程/磁盘/TCP-UDP 连接/服务收敛、GPU 仅在使用时显示、左右方向键切换模块、内存映射与权限设置/自动重试、面板浮动规则、全局热键安装与 configerrors 校验、焦点监视窗口自动创建/关闭与注册、进程活动面板/文件写入与连接记录/深度 fanotify 文件审计、磁盘列表/安全校验/命令预览、磁盘实时读写/IOPS/温度、文件浏览/创建/重命名/权限/删除/查找、文件对照新增/删除/修改与自动停止规则、锁定弹窗命令/导出/文件范围拦截、磁盘/网络/传感器/硬件 Enter 详情、窄终端详情、模块化命令提示、网络状态/VPN/代理详情、分区命令 dry-run、root 确认框、7 个分区、搜索/排序/操作菜单/确认框/中英切换、JSON/Markdown/CSV 导出、HTTP API、令牌认证与网页面板，并完成 Windows/macOS 交叉编译检查。

## 已知限制 / Roadmap

- 托盘图标尚未实现（README 形态清单中列为后续工作）；当前用悬浮面板 + 网页面板 + systemd 守护覆盖常驻形态。
- 全局快捷键自动安装面向 Omarchy/Hyprland Lua；Sway/sxhkd 只打印片段，其他桌面需手动绑定。
- GPU 利用率优先 NVML（NVIDIA），其次 AMD/Intel sysfs；部分 Intel 核显没有通用利用率接口，会显示 —；libnvidia-ml 不存在时自动回退 sysfs。
- 磁盘格式化/dd 依赖 Linux 的 udisksctl、mkfs.* 与 dd；分区编辑依赖 parted/sfdisk/partprobe，需要 root。TUI 只对可移动设备开放格式化和 dd；分区编辑允许显式选择任意盘，请先备份。
- 分区编辑只修正分区类型/ESP 标志，不自动改写 GRUB/systemd-boot；Windows 仍无法启动时需运行 <code>update-grub</code>、<code>bootctl</code> 或 <code>os-prober</code>。
- 网络配置/VPN/代理依赖 NetworkManager（<code>nmcli</code>）与 Linux；软件源镜像只给出编辑命令，不自动替换。
- 磁盘温度来自 sysfs/hwmon，部分 USB/SATA 硬盘没有可用温度节点会显示 —；读写速率来自 /proc/diskstats。
- 文件对照基于路径、大小、mtime 和权限等元数据，不做内容哈希；目录扫描上限 20,000 项，超出会标记“扫描已截断”。文件浏览器在 Linux 上通过 sudo 终端处理权限不足；其他平台的文件操作/权限能力有限。
- 活动面板是 1 秒 /proc 轮询，无法保证记录瞬时 syscall；深度文件审计使用 fanotify，仅补充文件事件，且需要 root/helper。完整网络 URL、HTTPS 内容和全部服务调用归因仍需 eBPF/audit/ptrace，当前未内置。
- 没有原生 GUI 窗口；<code>rtop gui</code> 打开的是内置网页面板。
- 焦点跟随目前支持 Hyprland（hyprctl）与 X11（xdotool）；其他 Wayland 合成器可用 <code>RTOP_FOCUS_PID</code> 指定。
- 实例管理的窗口最小化/恢复依赖 Hyprland 的特殊工作区；其他桌面仍可暂停/关闭实例，但最小化会提示失败。热键去重与最小化切换在 Hyprland 上完整可用。
- 实例管理只登记交互式 TUI、弹窗和 watch；一次性 CLI 命令（info/export/disk 等）执行完立即退出，不登记。
- macOS/Windows 的传感器、服务、焦点检测为部分支持；欢迎按平台补充。
- 只保留内存中的短历史（Sparkline），不做持久化历史数据库。
- 修改系统参数需要相应权限，未集成 polkit 提权。

## License

MIT。见 [LICENSE](LICENSE)。

## English

rtop is a top-style, human-friendly system monitor and modifier written in Rust. It runs as a TUI, a one-shot CLI, a JSON HTTP API with a built-in web dashboard, and a systemd user service.

### Build and run

~~~bash
cargo build --release
./target/release/rtop            # TUI (interactive terminal)
./target/release/rtop --lang en  # English UI
./target/release/rtop info -f json
./target/release/rtop processes -s mem -l 20
./target/release/rtop gui        # daemon + web dashboard
./target/release/rtop doctor
~~~

### Keys

<code>1</code>–<code>7</code> sections · <code>←/→</code> section; when detail is open <code>←</code> widens and <code>→</code> narrows · <code>m</code> memory editor · <code>Tab</code> pane · <code>↑↓/jk</code> move · <code>Enter</code> action details · <code>x</code> action menu · <code>o</code> rtop instances · <code>/</code> search · <code>s/v</code> sort · <code>w</code> watch · <code>f</code> follow focus · <code>e</code> export · <code>:</code> command palette · <code>?</code> help · <code>p</code> pause · <code>L</code> language · <code>T</code> theme · <code>q</code> quit. Mouse: click tabs/rows, wheel to scroll.

### CLI

Command help is bilingual: <code>rtop --help</code>. Main commands: <code>tui</code>, <code>info</code>, <code>processes</code>, <code>export</code>, <code>daemon</code>, <code>gui</code>, <code>popup</code>, <code>watch</code>, <code>hotkey</code>, <code>disk</code>, <code>net</code>, <code>file</code>, <code>service</code>, <code>doctor</code>, <code>config</code>. Global <code>--lang auto|zh|en</code>. Every section supports <code>Enter</code> details; disk/partition edits and network changes require root and are confirmed in a sudo terminal. Press <code>F</code> in Disks/Hardware (or run <code>:files [path]</code>) for the file browser; <code>Tab</code> opens live change comparison. Disk details show live read/write throughput, IOPS and temperature.

### Memory editor

In a locked panel press <code>m</code>. The workspace has five pages: memory maps, scan, results, edit table and hex. It supports u8–u64, i8–i64, f32/f64 and UTF-8, first scans (exact/unknown), next scans (exact/changed/unchanged/increased/decreased), alignment and map-path filters, writes, freeze, and JSON table save/load.

Direct access works for a child/descendant process. For an already-running process, press <code>P</code> once to run the narrow helper setup in a terminal:

<code>sudo setcap cap_sys_ptrace=ep ~/.local/bin/rtop-mem-helper</code>

The helper is a separate binary, runs as your user, accepts one peer with the same UID and opens exactly one target PID. After setup the panel retries automatically for up to 60 seconds; <code>R</code> forces an immediate retry. Writes are immediate; a wrong address can crash the target.

### File comparison content

In the comparison page, press <code>Enter</code> on a changed file to open a line-by-line diff (<code>+</code>/<code>-</code>). Baseline text up to 512 KiB per file and 32 MiB total is kept in memory; binary or oversized files show a notice instead. Modified detection still uses path, size, mtime and mode metadata, not content hashes.

### Privilege center

Press <code>Y</code> in any TUI to inspect root/sudo/polkit, the Rust helpers, capabilities and external tool availability. <code>S</code> opens a sudo authorization terminal, <code>P</code> shows the polkit channel, <code>M</code> runs the memory-helper setcap flow, <code>I</code> prints install commands. Privileged actions open an authorization terminal or remain retryable; sysctl writes without root fall back to a sudo terminal.

### Process activity

Press <code>A</code> while a process is locked or watched for a 1-second /proc activity stream: open regular files and read/write flags, metadata changes on writable files, new/closed TCP/UDP connections, child process starts/exits, and <code>systemctl stop/start/restart</code> command lines. It is explicitly best-effort: transient syscalls may be missed and connections show endpoints, not full HTTPS URLs.

Press <code>D</code> to start the optional deep file audit (<code>rtop-audit-helper</code>, fanotify, sudo). It adds file open/access/read/write/close events with PID and path. Press <code>N</code> for the optional network capture audit (<code>rtop-netcap-helper</code>, raw sockets, sudo), which resolves DNS queries, TLS SNI and plaintext HTTP Host plus remote endpoints for the target family. Press <code>E</code> for the optional eBPF syscall audit (<code>rtop-ebpf-helper</code>, libbpf, sudo): openat/execve/connect events for the main PID; requires kernel BTF/BPF permissions and falls back to fanotify/netcap on load failure. Both need a privileged terminal; close it to stop. They do not decrypt HTTPS or replace full syscall/audit tracing.

### Popup, hotkeys and watch window

<code>rtop hotkey install</code> installs one global shortcut, <code>SUPER+ALT+R</code>. One panel exists per target PID: the first press opens it, the next minimizes it (process and state kept), the next restores it. Different focused processes get separate panels; a minimized panel is restored before creating another. <code>←/→</code> switches sections; with a detail page open, <code>←</code> widens and <code>→</code> narrows the detail pane instead. Press <code>o</code> in any TUI/popup to list every interactive rtop instance (TUI, popup, watch), its target, state (running/paused/minimized), uptime, and to pause/resume, minimize/restore, or close other instances. The current instance exits with <code>q</code>; one-shot CLI commands are not registered. The installer writes Omarchy/Hyprland Lua bindings and window rules, validates them with <code>hyprctl configerrors</code>, and restores backups on failure. A locked popup scopes executable operations to its PID: only the target process family, its systemd unit, its TCP/UDP sockets, its disk mounts, and files under its cwd/exe scope. Host disk/network/sysctl commands and full-system export are blocked; standalone TUI/CLI remains system-wide.

<code>rtop watch --follow-focus</code> opens a small always-current window with only the fields selected by <code>[watch] fields</code> (or <code>--fields</code>). New default fields include <code>process.path</code> (absolute EXE/CWD) and <code>process.network</code> (current focus process connections with remote endpoint, rates and state). The TUI opens/closes it automatically when focus following (<code>f</code>) is toggled.

### API

Run <code>rtop daemon</code> on <code>127.0.0.1:8642</code>. When <code>api_token</code> is configured, or the bind address is not loopback (a token is generated automatically), send <code>Authorization: Bearer TOKEN</code>. Read <code>/api/v1/snapshot</code>, <code>/api/v1/processes</code>, <code>/api/v1/services</code>, <code>/metrics</code>; mutate with <code>POST /api/v1/process/PID/signal</code>, <code>/nice</code>, <code>/api/v1/service/NAME/ACTION</code>, <code>/api/v1/sysctl</code>. The dashboard is served at <code>/</code>.

### Safety

All mutations are confirmed by default. PID 0, PID 1 and rtop itself are refused. Operations never escalate privileges; run as a user with the required rights (mostly root for service/sysctl changes). Disk format/dd additionally require <code>--yes</code>, an unmounted device, a non-system disk, and (unless <code>--force</code>) removable media. Never expose the daemon off loopback without a token. Linux is the primary platform; macOS/Windows provide a sysinfo-based subset (no systemd/sysctl/hwmon-specific services/focus detection or disk formatting helpers).

MIT licensed.
