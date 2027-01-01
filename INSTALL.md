# rtop 安装、验证与审计说明

- 版本：0.1.0
- 目标平台：Linux x86_64（优先）；macOS/Windows 基础功能可交叉编译，Linux 专属功能会显示不支持
- 默认安装目录：`$HOME/.local/bin`
- 项目仓库：https://github.com/seedcm/rtop

## 1. 安装包目录内容

```text
rtop-0.1.0-linux-x86_64/
├── bin/
│   ├── rtop
│   ├── rtop-mem-helper
│   ├── rtop-audit-helper
│   ├── rtop-netcap-helper
│   └── rtop-ebpf-helper
├── INSTALL.md
├── LICENSE
├── install.sh
├── uninstall.sh
└── SHA256SUMS
```

安装包只保留运行与安装必需文件：eBPF 程序已内嵌进 `rtop-ebpf-helper`，不需要额外的 `.bpf.o`；配置示例可通过 `rtop config init` 生成；项目源码、README、截图与开发文档请见仓库页面。

## 2. 依赖

- Linux x86_64，glibc 系统
- 主程序动态库：`libdbus-1.so.3`、`libsystemd.so.0`（主流桌面发行版自带）
- 可选：
  - `ss`（iproute2）：网络活动窗口的应用级连接/速率采集；缺失时活动层为空
  - `libbpf.so.1`、`libelf.so.1`：eBPF helper 所需
  - `systemctl` / `nmcli`：systemd 与 NetworkManager 的写操作
  - `parted` / `sfdisk` / `mkfs.*` / `udisksctl`：磁盘与分区写入操作
  - `sudo` 和/或 `polkit`：需要特权的操作
  - `foot` / `kitty` / `alacritty` / `ghostty` / `wezterm` / `xterm`：新终端窗口
- 推荐终端大小至少 80×24

## 3. 安装

### 一键安装

```bash
cd rtop-0.1.0-linux-x86_64
./install.sh
export PATH="$HOME/.local/bin:$PATH"
rtop --version
rtop doctor
```

自定义前缀：

```bash
PREFIX=/usr/local ./install.sh
```

也可以手工复制 5 个二进制到同一个 PATH 目录：

```bash
install -Dm755 bin/rtop ~/.local/bin/rtop
install -Dm755 bin/rtop-mem-helper ~/.local/bin/rtop-mem-helper
install -Dm755 bin/rtop-audit-helper ~/.local/bin/rtop-audit-helper
install -Dm755 bin/rtop-netcap-helper ~/.local/bin/rtop-netcap-helper
install -Dm755 bin/rtop-ebpf-helper ~/.local/bin/rtop-ebpf-helper
```

> 全局快捷键和新终端启动的 helper 会记录/查找当前可执行文件路径。请先安装到最终路径，再运行 `rtop hotkey install`，不要从临时目录直接安装热键。

### 卸载

```bash
./uninstall.sh
# 或自定义前缀：PREFIX=/usr/local ./uninstall.sh
```

也可在源码目录执行 `make install` / `make uninstall`。

## 4. 首次运行

```bash
rtop                 # 启动 TUI
rtop --lang en       # 英文界面
rtop info            # 一次性文本快照
rtop info -f json    # JSON 快照
rtop doctor          # 环境自检
rtop processes -s mem -l 20
rtop export -f markdown -o ~/rtop.md
rtop gui             # 启动守护进程并打开网页面板
rtop service install # 安装 systemd 用户服务
rtop watch --follow-focus
rtop hotkey install  # 安装 Omarchy/Hyprland 全局快捷键（SUPER+ALT+R）
```

TUI 帮助：按 `?` 或 `F1`；命令面板：`:`；退出：`q`。

## 5. 权限与敏感信息机制

### 配置文件

- 路径：`$RTOP_CONFIG`、`$XDG_CONFIG_HOME/rtop/rtop.toml` 或 `~/.config/rtop/rtop.toml`
- 写入权限自动设为 `0600`
- `rtop config show` 对已配置的 `api_token` 输出 `***redacted***`，不会打印明文令牌
- `rtop config check` / `rtop doctor` 只显示令牌是否已配置

### HTTP API / 网页守护

- 默认只监听 `127.0.0.1:8642`
- 非回环地址且未配置令牌时自动生成随机令牌并只在启动终端显示
- API 与 `/metrics` 使用 Bearer 令牌认证；比较使用恒定时间实现
- 回环地址无令牌模式的写操作仍应只在可信本机使用

### 进程命令行与导出

- 采集到的进程命令行会在快照、TUI、API、导出和监视窗口中脱敏：
  - `--token VALUE` / `--password VALUE` / `--api-token=VALUE` 等参数值替换为 `***`
  - 常见 URL 中的 `user:password@host` 变为 `user:***@host`
  - 包含上述参数的 shell 包装命令行（如 `bash -c ... --token ...`）也进行脱敏
- 这是一层尽力而为的脱敏，不替代不要在命令行明文传递密码的习惯

### 特权操作

- 磁盘格式化/dd/分区写、网络写、服务写等破坏性操作默认二次确认
- 需要 root 的操作在新终端通过 `sudo` 密码授权，不把 sudo 密码读入 TUI
- `rtop-mem-helper` 只接受同 UID 的单一目标进程；通过一次性 `setcap cap_sys_ptrace=ep` 授权，不使用 setuid
- `rtop-audit-helper` / `rtop-netcap-helper` / `rtop-ebpf-helper` 由 sudo 启动
- 锁定弹窗中的文件操作限制在目标进程 cwd/exe 范围内
- 权限中心（`Y`）提供 sudo/polkit/helper 能力检查与授权入口

### 帮助与提示

- 应用内 `?` 帮助、README、INSTALL、命令面板均提供中英文说明
- 已清理重复的 `e` 快捷键条目和过时的左右键说明
- 底部快捷键提示按窗口宽度自动换行

## 6. 系统级审计结果

审计日期：2027-01-01

已执行：

- `cargo fmt --all -- --check`
- `cargo clippy --all-targets -- -D warnings`
- `cargo test`：205 个库单元测试 + 2 个 helper 单元测试 + 4 个端到端 CLI 冒烟测试通过
- Windows/macOS 交叉编译检查通过
- TUI 实机冒烟：1–7 分区、帮助、命令面板、网络过滤、实例管理、权限中心、暂停/刷新、语言/主题切换、退出
- CLI 冒烟：`info`（json/markdown）、`processes`、`export`、`config`、`doctor`、`disk list`、`net show`、`watch --list-fields`、`hotkey print/check`、`service install --print`、错误输入退出码
- API 实测：无令牌/错误令牌 401，正确 Bearer 令牌 200；`/` 静态页面可访问，`/metrics` 需要认证
- 隐藏配置令牌测试：`rtop config show` 输出 `***redacted***`
- 命令行敏感参数脱敏实测：`--token` / `--password` 在导出快照中不再出现明文
- `make install DESTDIR=... PREFIX=...` 与 `make uninstall` 实测只安装/移除 5 个二进制

审计发现并修复的问题：

1. `rtop config show` 之前会输出明文 `api_token` → 已改为脱敏输出，并增加端到端测试
2. 进程命令行在快照/API/导出中可能暴露 `--token` / `--password` → 已加入通用命令行脱敏（含 shell 包装命令）
3. `Makefile install` 同时调用 `cargo install` 和手工安装，可能产生两份 PATH 冲突；`uninstall` 未删除 `~/.local/bin` → 已改为单一 `install -Dm755` 安装和完整卸载
4. README 中硬编码仓库路径、`cargo install` 说明与当前安装方式不一致 → 已更新
5. README/内置帮助存在过时的 `W`、`←/→`、搜索范围、重复 `e` 行，以及缺少网络活动/活动审计/文件快捷键 → 已补齐整理
6. 裸进程/包装 shell 内的敏感参数仅按 argv 边界判断会漏掉 → 增加整行 token 化脱敏

未在自动化中实际以 root 执行的部分（需要交互式 sudo 或系统特权，代码路径与权限中心入口已审查）：

- fanotify 深度审计、原始套接字抓包、eBPF 加载的实际 root 运行
- 磁盘格式化/dd/分区写、网络配置写入
- `rtop-audit-helper` / `rtop-netcap-helper` / `rtop-ebpf-helper` 的 root 输出
- 全局热键实际按键触发（只验证了生成、冲突检查与 Hyprland configerrors）
- 非 root 的 `rtop file` CLI 操作会明确拒绝（这是设计行为，TUI 通过 ROOT 模式/sudo 终端执行）

## 7. 功能与快捷键

完整功能列表、CLI 参数、快捷键和故障排查见项目仓库 README：https://github.com/seedcm/rtop ，或运行 `rtop --help` / TUI 内按 `?`。重点入口：

- `1`–`7`：概览/进程/磁盘/网络/传感器/服务/硬件
- `Enter`：打开详情动作页；`Tab`：模块内窗格切换
- `/`：进程/服务/网络活动搜索过滤
- `s` / `v`：排序字段 / 方向
- `x`：当前模块操作菜单
- `w` / `W`：监视开关 / 锁定监视弹窗
- `A`：活动记录（内部 `D` 深度审计、`N` 网络抓取、`E` eBPF）
- `i` / `O`：文件操作详情 / 新窗口打开
- `F`：文件浏览器
- `f`：跟随焦点窗口（浮动 `rtop watch` 默认显示进程绝对路径与网络信息）
- `Y`：权限中心
- `?` / `F1`：完整帮助

## 8. 已知限制

- 网络活动依赖 `ss`；未授权 sudo 时 root/其他用户进程不可见
- eBPF helper 需要内核 BTF/BPF 权限与 libbpf；失败时回退 fanotify/netcap
- 深度审计/抓包不解析 HTTPS 正文
- 文件对照和文件操作基于元数据/有限内存基线，不替代完整 syscall 审计
- macOS/Windows 仅基础指标；Linux 专属能力会提示不支持
- 磁盘/网络/服务写入依赖系统工具（parted/sfdisk/mkfs/nmcli/systemctl）
- 全局快捷键通过 Omarchy/Hyprland Lua 配置安装；重新安装到不同路径后需重新运行 `rtop hotkey install`
