<div align="center">

<img src="assets/daozai-logo.png" width="112" alt="星芒之岛" />

# 星芒之岛

**一抹微光，一座更安静、也更轻巧的桌面小岛。**

基于 [原版 岛仔 · Daozai](https://github.com/Renly1994/xiaotang-daozai) 二次开发，聚焦动效打磨、免打扰、性能面板完善与低功耗优化。

[![基于原版](https://img.shields.io/badge/Based%20on-xiaotang--daozai-7955b8?style=flat-square)](https://github.com/Renly1994/xiaotang-daozai)
[![Windows](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D4?style=flat-square)](#构建与-github-releases)
[![开源许可](https://img.shields.io/badge/License-MIT-3cbf91?style=flat-square)](LICENSE)
[![Rust 与 egui](https://img.shields.io/badge/Rust-egui-8b6ca8?style=flat-square)](#本地编译与测试)

**[打包与 Release 说明](#-构建与-github-releases)** · [上游原版仓库](https://github.com/Renly1994/xiaotang-daozai) · [原版使用指南](docs/USAGE.md) · [开源协议](LICENSE)

</div>

> **关于原版功能**：**星芒之岛**完整保留了原版「岛仔 · Daozai」的媒体灵动胶囊、全局剪贴板、邮件验证码、番茄专注、饮水记录与侧边停靠等全部基础能力。为避免重复说明，原版已有功能请参阅上游仓库 [Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai) 或本地 [使用指南](docs/USAGE.md)，本页仅重点介绍**星芒之岛**的新增改造点与关键修复。

---

## 改动一览

| 模块 | 本分支改造内容 | 主要位置 |
| --- | --- | --- |
| **流光动画** | 一体化连续流光波澜脉冲 + **10 秒** 消息保持期 | `src/app.rs` · `src/extras.rs` |
| **免打扰模式** | 屏蔽微信 / QQ / 常规提醒，仅放行喝水与久坐提醒 + 月牙联动徽标 | `src/model.rs` · `src/paint.rs` · `src/side_dock.rs` |
| **视觉与画布** | 经典皮肤质感渐变底色，画布高度增至 `420` 修复性能页底部裁切 | `src/app.rs` · `src/performance_ui.rs` |
| **系统性能监测** | 总览页 + CPU / 显卡 / 内存 / 磁盘 / 网络 5 个详情页 + 6 种常驻样式 | `src/performance.rs` · `src/performance/` |
| **智能纯色避让** | 沿胶囊外缘采样桌面背景，支持空闲恢复与亚克力 / QQ 切窗防抖 | `src/solid_avoid.rs` · `src/avoidance.rs` |
| **额度与断网修复** | 接入官方只读 Antigravity CLI 额度；修复离线时循环打开 Edge 登录页 | `src/antigravity_quota/` · `src/quota.rs` · `src/main.rs` |
| **待办与多屏适配** | vivo 原子待办本地快照桥接与独立待办窗口，改进跨屏拖放定位 | `src/vivo_todo.rs` · `src/todo_manager.rs` · `src/display_layout.rs` |
| **低功耗瘦身** | 网格共享、`FrameCache`、按需硬件采样、低帧率节流与可复用 `DIBSection` | `src/shape.rs` · `src/performance/` · `src/main.rs` |
| **自动 Release** | 新增 Tag 触发工作流，自动编译安装包、便携包与 `SHA256SUMS.txt` | `.github/workflows/release.yml` |

---

## 一束流光掠过小岛，消息多停十秒

![一体化流光脉冲动画与消息保持演示](docs/images/custom/atomic-pulse.gif)

将原先分阶段拼接的亮起与消退重做为**一条连续的解析波澜动画**——图标先绽放柔和的径向高光与微幅缩放呼应，光浪随平滑 S 曲线自然扫过整座胶囊后优雅收敛，不再有阶段切换时的卡顿或割裂感。

- **无缝扫光包络**：通知来信、插拔电源等事件共用统一流光驱动，色彩随事件主题自然晕染（如琥珀色通知、翠绿色充电提醒）。
- **10 秒保持阅读期**：流光波澜结束后不再立刻缩回，自动进入约 **10 秒** 的稳定展示保持阶段（`NOTICE_HOLD_DUR`），发件人与通知正文清晰停留、从容阅读。

---

## 专注的时候，只留重要的提醒

![免打扰模式过滤微信和 QQ 通知并放行喝水提醒](docs/images/custom/dnd-mode.gif)

开启免打扰后，微信、QQ 及外部系统弹窗会被安静拦截，不再反复打断当前工作；同时**保留「喝水提醒」与「久坐提醒」正常弹出**，兼顾沉浸专注与日常健康节奏。

- **常驻月牙快捷联动**：开启状态下，收起胶囊右侧、展开面板顶栏与侧边快捷坞会同步亮起紫色月牙徽标。
- **一步切回日常状态**：悬停提示卡与点击快捷切换支持一键关闭免打扰，日常通知随即恢复。

---

## 质感渐变底色，完整看清系统性能

![经典皮肤质感渐变背景与完整系统性能总览页面](docs/images/custom/performance-gradient.png)

告别平铺纯黑带来的单调感，为经典皮肤加入了细腻的**多点径向暗调渐变**与微高光边缘描线（`classic_surface_color`）；同时将展开画布的最大高度由 `270` 提升至 `420` 逻辑像素，彻底解决性能总览页面底部进程榜与指示点被裁切的问题。

- **总览 + 5 个硬件专页**：总览卡聚合 CPU（主频、逻辑核心条）、显卡（温度、专用显存）、内存（已用/可用分格）、磁盘读写与活动率、网络速率，以及「CPU 最高 / 内存最多」Top 进程；左右翻页可进入 CPU、显卡、内存、磁盘、网络独立详情视图。
- **6 种常驻性能胶囊样式**：支持在 `Custom`、`Gauges`、`Cores`、`Pulse`、`Dashboard`、`Network` 六种形态之间按习惯切换。

---

## 还有这些顺手的改造与修复

| 项目 | 解决的痛点与新增能力 |
| --- | --- |
| **智能纯色避让** | 新增边缘背景采样（`solid_avoid.rs`）与空闲恢复计时、防乒乓滞回机制，在打开 QQ 等带有 Mica / 亚克力透明噪点的窗口时稳定判断，不再频繁来回闪烁避让。 |
| **Antigravity 额度 & 断网修复** | 接入官方签名的只读 Antigravity CLI 额度数据；在发起 OAuth 登录前加入 **3 秒**网络连通性预检，登录失败、取消或超时后自动暂停重试并等待网络恢复，**根治断网状态下不断弹出 Edge 登录标签页的死循环**。 |
| **vivo 原子待办与多屏定位** | 支持读取本地 vivo 原子待办快照并在原生独立窗口中管理（`vivo_todo.rs` / `todo_manager.rs`）；优化多显示器坐标与 DPI 映射（`display_layout.rs` / `settings_window.rs`），改善跨屏拖拽手感。 |

---

## 常驻桌面，CPU 与内存也要足够轻

为了让桌面浮岛全天挂在屏幕顶端依然轻盈，本分支针对渲染管线与系统监控轮询做了系统性瘦身：

| 优化方向 | 具体策略 |
| --- | --- |
| **几何与帧缓存** | 通过 `shade_mesh` 共享轮廓网格顶点，配合 `ClassicBodyCache`（`FrameCache`）缓存静态表面纹理，避免每帧重复计算渐变和描边几何。 |
| **按需硬件采样** | 使用 `Need` 采样按需标记，仅当当前胶囊或面板展示对应模块时才采集 GPU / 磁盘 / 网络 / 进程列表，空闲页面零额外 PDH 与 DXGI 开销。 |
| **动态帧率节流** | 通知进入静止保持期自动降至 **1 FPS**，收起状态的音乐频谱限制在 **12 FPS**，常规后台监控采用 **1 秒** 稳态节拍。 |
| **复用 GDI 缓冲** | 窗口合成输出复用同一块 `DIBSection` 像素内存，大幅减少持续重绘带来的内存分配与页抖动。 |

---

## 构建与 GitHub Releases

仓库 `.gitignore` 已忽略 `daozai.exe`、`/target/`、`/dist/` 与 `*.pdb`——**本地 `git commit` 只提交源码和文档，不会直接把 `.exe` 放入 Releases**。在 GitHub Releases 页面提供安装包可通过以下任一方式完成：

<details>
<summary>方式一（推荐）：推送版本标签，由 GitHub Actions 自动编译并上传 .exe 到 Release</summary>

仓库已配置 [`.github/workflows/release.yml`](.github/workflows/release.yml)。将修改推送到你自己的 GitHub 仓库后，只需创建并推送一个以 `v` 开头的标签：

```bash
git tag v0.6.66-mod
git push origin v0.6.66-mod
```

GitHub Actions 会自动拉取 Windows 环境与 NSIS、运行 `scripts/package.ps1`，并在对应 Tag 的 **Releases** 页面自动生成发布说明与以下附件：

- `Daozai-Setup-v*-x64.exe` — NSIS 标准安装程序
- `Daozai-v*-windows-x64.zip` — 解压即用的便携版压缩包
- `SHA256SUMS.txt` — 安装包与便携包校验和

> 也可以进入 GitHub 仓库的 **Actions → 发布 Windows 安装包** 手动点击 **Run workflow** 试跑一次，构建产物可在 Workflow Artifacts 中下载。

</details>

<details id="本地编译与测试">
<summary>方式二：本地从源码编译、运行测试与手动打包</summary>

环境要求：Windows 10 / 11（x64）与稳定版 Rust（`x86_64-pc-windows-msvc`）。

```powershell
# 运行单元测试与 UI 回归测试
cargo test --lib

# 编译 Release 可执行文件（生成 target/release/daozai.exe）
cargo build --release --bin daozai

# 若本机已安装 NSIS，可直接一键打好安装包与便携包（输出到 dist/）
pwsh -NoProfile -File .\scripts\package.ps1
```

如果选择手动发布，将 `dist/` 中的 `.exe` / `.zip` 上传到 GitHub 仓库右侧 **Releases → Draft a new release** 即可。

</details>

---

## 致谢与开源协议

- **致谢原版**：感谢 **[Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai)** 带来的「岛仔 · Daozai」创意设计与扎实工程基础。
- **开源协议**：与原版一致，采用 **[MIT License](LICENSE)** 开源。
- **延伸阅读**：[使用指南](docs/USAGE.md) · [隐私说明](docs/PRIVACY.md) · [依赖说明](docs/DEPENDENCIES.md) · [第三方许可](THIRD_PARTY_NOTICES.txt) · [贡献指南](CONTRIBUTING.md)
