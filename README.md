<div align="center">

<img src="assets/daozai-logo.png" width="112" alt="星芒之岛" />

# 星芒之岛

**一抹微光，一座会呼吸、懂克制、也更轻巧的桌面小岛。**

基于 [原版 岛仔 · Daozai](https://github.com/Renly1994/xiaotang-daozai) 深度二次开发，聚焦**整岛液态下载进度**、**流体弹簧动效**、**背景自适应流动光效**、**Windows 11 实时毛玻璃透底**、**极简卡片重塑**与**低功耗瘦身**。

[![基于原版](https://img.shields.io/badge/Based%20on-xiaotang--daozai-7955b8?style=flat-square)](https://github.com/Renly1994/xiaotang-daozai)
[![Windows](https://img.shields.io/badge/Windows-10%20%2F%2011-0078D4?style=flat-square)](#构建与-github-releases)
[![开源许可](https://img.shields.io/badge/License-MIT-3cbf91?style=flat-square)](LICENSE)
[![Rust 与 egui](https://img.shields.io/badge/Rust-egui-8b6ca8?style=flat-square)](#本地编译与测试)

**[打包与 Release 说明](#-构建与-github-releases)** · [上游原版仓库](https://github.com/Renly1994/xiaotang-daozai) · [原版使用指南](docs/USAGE.md) · [开源协议](LICENSE)

</div>

> **关于原版功能**：**星芒之岛**完整保留了原版「岛仔 · Daozai」的媒体灵动胶囊、全局剪贴板、邮件验证码、番茄专注、饮水记录、置物架与侧边停靠等核心能力。本页重点介绍**星芒之岛**的新增特性、动效重做与系统级优化。

---

## 改动一览

| 模块 | 本分支改造与新增特性 | 主要位置 |
| --- | --- | --- |
| **整岛下载进度** | 自动监测 Edge / Chrome / Brave / Vivaldi 等浏览器与下载目录（含 `.crdownload` / `.part` / `.aria2` 等），整座小岛背景化作从左到右液态进度条 + **冰白电光青高能脉冲** + 岛内 `下载中… XX%` 指示、**86×4.5px 细条进度**，完成后以**暖金流光通知**展开并一键打开文件位置 | `src/downloads.rs` · `src/app.rs` · `src/extras.rs` |
| **流体背景光效** | 「星芒极光 / 多彩流光」双方案实时切换、背景明暗与 `±150°` 分裂互补自适应、**CPU/GPU 负载驱动流速（`0.48× → 3.6×`）与高负载暖琥珀高能感**、音乐律动与封面融色、**86×4.5px** 遮挡流光细条、通知与下载自动礼让 | `src/app.rs` · `src/fluid.rs` · `src/model.rs` |
| **流体弹簧动效** | 按感知响应时间 `response` 建模的非对称展开/收起、内容缩放揭开编排、**全应用按钮独立按压与快点回弹弹簧**、待办/剪贴板/置物架丝滑弹簧滚动、纵深切页、**60/120/144/240Hz** 高刷适配 | `src/anim.rs` · `src/paint.rs` · `src/app.rs` · `src/pages.rs` |
| **毛玻璃与布局** | Windows 11 实时透底模糊（`CreateHostBackdropBrush`）、无色透明玻璃边沿、**常驻胶囊时间始终居中且左右动态均衡**、可自由勾选常驻模块 | `src/app.rs` · `src/main.rs` · `src/bar_layout.rs` · `src/resident_settings.rs` |
| **一体化消息流光** | 连续解析流光波澜脉冲 + **10 秒** 稳定阅读保持期，流光弹出时待机背景自动礼让不撞色 | `src/app.rs` · `src/extras.rs` |
| **专注免打扰** | 屏蔽微信 / QQ / 常规弹窗，仅放行喝水与久坐提醒 + 顶栏/胶囊/侧边坞月牙联动徽标 | `src/model.rs` · `src/paint.rs` · `src/side_dock.rs` |
| **极简农历日历** | 全新深色烟熏玻璃大日期卡片，内置 1900–2100 完整干支农历算法与高对比排版 | `src/calendar_ui.rs` |
| **精简性能总览** | 移除底部进程榜与总览后台进程枚举大幅减负，统一 `248px` 深色烟熏玻璃卡片；新增 CPU 温度/功耗、GPU 功耗，保留 5 个硬件详情页 + 弹性页签滑块 + 6 种常驻样式 | `src/performance.rs` · `src/performance/` · `src/performance_ui.rs` |
| **防闪烁避让与日常** | 基于 `PrintWindow` 的统一纯色避让（解决搜索栏/亚克力窗口闪烁）、12 小时逐时天气、待办两行长标题显示、vivo 原子待办桥接、**永久移除 AI 额度模块与在线更新弹窗** | `src/solid_avoid.rs` · `src/weather_ui.rs` · `src/pages.rs` · `src/updates.rs` |
| **自动 Release** | Tag 触发 GitHub Actions 自动编译 Windows 安装包、便携包与 `SHA256SUMS.txt` | `.github/workflows/release.yml` |

---

## 整岛化作液态进度条：实时下载监测，完成暖金直达

![整岛实时下载进度条、86×4.5px 遮挡细条进度与暖金下载完成通知演示](docs/images/custom/download-progress.gif)

无需任何浏览器插件，后台零冲突自动监测主流 Chromium 浏览器（Edge / Chrome / Brave / Vivaldi / Chromium）的下载记录与系统下载目录中的临时文件（`.crdownload` / `.part` / `.aria2` / `.xltd` 等），一旦开始下载，整座小岛无缝切换为液态进度形态：

- **整岛液态填充 + 冰白电光青高能脉冲**：以高对比深宝石蓝为液态基底从左向右平滑推进，配合 `1.05s` 节拍的冰白电光青圆弧光波与波峰动态提亮不透明度，在半透明毛玻璃与任意壁纸上都极具动感；右侧胶囊槽内同步轻量显示 `下载中… XX%`，不额外悬挂累赘小条。
- **86×4.5px 遮挡细条同步进度**：窗口全屏或触发顶部避让缩小成 `86×4.5px` 细条后，自动切换为高对比深轨 + 亮蓝青白游走光核细条，专注工作时余光也能掌握进度。
- **暖金流光完成通知，一键直达文件**：下载到达 `100%` 时无缝衔接原生通知展开动效，绽放暖金色（`#FFC638`）流光脉冲与金色完成徽章，点击「打开」即可直接在资源管理器中定位文件。

---

## 会呼吸的背景流光：随电脑负载加速、随桌面明暗变色

![背景流动渐变、CPU/GPU 高负载暖光加速、浅色背景自适应与 86×4.5px 遮挡流光细条演示](docs/images/custom/ambient-flow.gif)

让待机状态下的小岛不再是一块静止的色块——我们在**设置 → 外观 → 流动背景**中内置了两套可一键实时切换的流光方案，并做到**正常胶囊、展开面板、遮挡缩小条全形态贯通**：

- **星芒极光 & 多彩流光**：中心区域保持清透深邃不挡文字，流动色光以玻璃边缘折射的方式沿上下曲面与圆角轻盈滑过；展开大卡片时自动收敛为淡雅背景微光。
- **CPU / GPU 负载驱动流速 + 高能暖光**：取 CPU 与 GPU 占用的较大值通过**积分相位**平滑驱动流速（低负载 `0.48×` 悠闲漫游 → 中负载轻快加速 → 满载 `3.6×` 高能疾驰），变速顺滑绝不跳帧；负载升高（`>42%` 起渐强）时波峰边缘柔和泛出暖琥珀高能感，一眼感知高负载。
- **背景明暗自适应 + 柔和分裂互补色**：实时读取背后窗口 RGB 并在流动中无感过渡——遇到白色资源管理器等浅色窗口时自动加深烟熏底面并切换高对比深宝石流光保白字清晰；遇到彩色窗口自动偏转 `±150°` 分裂互补色，既醒目又不刺眼。
- **86×4.5px 遮挡流光细条**：触发避让或极简模式后，细条水平加长至 `86px`，整条化为带游走星芒亮核的精致流光条。
- **音乐律动 & 通知优先礼让**：播放音乐时自动融入专辑封面主色并叠加柔和节拍脉冲；有消息光波弹出时，待机背景在 `0.12s` 内自动退让为素净暗底，绝不与消息动效撞色。

---

## 全链路流体弹簧动效：每一次悬停、点击、滚动都跟手

![流体弹簧非对称展开、极简日历与精简性能页纵深切换、柔韧收起演示](docs/images/custom/fluid-motion.gif)

参考旗舰级人机界面的流体物理模型，将全应用的形变、交互与滚动统一升级为**速度保留、全程可打断的二阶弹簧系统**，并自动适配 **60 / 120 / 144 / 240Hz** 显示器刷新率：

- **非对称液态展开与收起**：采用 `k = (2π / response)²` 参数化弹簧——展开时宽度先于高度舒展（`0.31s` vs `0.365s`）并带起步冲量与约 3.5% 克制过冲，内容围绕顶栏中心微幅放大浮现；收起时内容率先淡出、高度先收拢再水平收窄，杜绝文字被边框挤压裁剪。
- **全应用按钮弹性微交互**：内置通用 `Card::press_scale` 按钮物理弹簧——所有胶囊按钮、翻页箭头、音乐控制、顶栏图标与性能卡片均具备**悬停轻浮、按下柔韧压缩、松手/极短快点脉冲回弹**的真实触感。
- **丝滑弹簧滚动与纵深切页**：待办清单、剪贴板、置物架与未读胶囊全部升级为连续弹簧平滑滚动（配上下边缘渐隐）；左右切页叠加轻微纵深缩放（`0.965 ↔ 1.0`）；系统性能详情页 5 个页签的高亮滑块也改由弹性弹簧驱动。

---

## 极简农历日历 & 精简烟熏玻璃性能总览

<div align="center">
  <img src="docs/images/custom/calendar-card.png" width="48%" alt="极简大日期中文农历日历卡片" />
  <img src="docs/images/custom/performance-gradient.png" width="48%" alt="精简版深色烟熏玻璃系统性能总览" />
</div>

- **极简大日期农历卡片**：重做日历主视图，采用与系统性能统一的深色半透烟熏玻璃卡片，醒目呈现中文月份、星期、大号今日日期与完整 **1900–2100 干支农历** 胶囊，浅色与深色背景下皆清晰通透。
- **精简轻量化系统性能总览**：移除原先占位且耗资源的底部「CPU 最高 / 内存最多」进程榜，并**停用总览态后台进程枚举**，将总览高度精简至 `248px`；同时完善 **CPU 温度/功耗** 与 **GPU 功耗** 读数，点击任意卡片仍可进入 CPU、显卡、内存、磁盘、网络 5 个完整详情页。

---

## 一束流光掠过小岛，消息多停十秒

![一体化流光脉冲动画与消息保持演示](docs/images/custom/atomic-pulse.gif)

将原先分阶段拼接的亮起与消退重做为**一条连续的解析波澜动画**——图标先绽放柔和的径向高光与微幅缩放呼应，光浪随平滑 S 曲线自然扫过整座胶囊后优雅收敛，同时待机流动背景自动礼让，凸显通知主题色。

- **无缝扫光包络**：通知来信、插拔电源等事件共用统一流光驱动，色彩随事件主题自然晕染（如琥珀色通知、翠绿色充电提醒）。
- **10 秒保持阅读期**：流光波澜结束后自动进入约 **10 秒** 的稳定展示保持阶段（`NOTICE_HOLD_DUR`），发件人与通知正文清晰停留、从容阅读。

---

## 专注的时候，只留重要的提醒

![免打扰模式过滤微信和 QQ 通知并放行喝水提醒](docs/images/custom/dnd-mode.gif)

开启免打扰后，微信、QQ 及外部系统弹窗会被安静拦截，不再反复打断当前工作；同时**保留「喝水提醒」与「久坐提醒」正常弹出**，兼顾沉浸专注与日常健康节奏。

- **常驻月牙快捷联动**：开启状态下，收起胶囊右侧、展开面板顶栏与侧边快捷坞会同步亮起紫色月牙徽标。
- **一步切回日常状态**：悬停提示卡与点击快捷切换支持一键关闭免打扰，日常通知随即恢复。

---

## 更多顺手的细节打磨与减负

| 项目 | 解决的痛点与新增能力 |
| --- | --- |
| **Windows 11 实时毛玻璃透底** | 为经典皮肤接入原生 `CreateHostBackdropBrush` 实时模糊合成，告别灰白雾面，保留通透层次感。 |
| **动态居中常驻胶囊** | 时间始终严格居中显示，左右两侧的 CPU/内存、天气、电池等常驻模块自动对称均衡排列，并可在设置中按勾选自由组合。 |
| **PrintWindow 防闪烁避让** | 统一采用 `PrintWindow(PW_RENDERFULLCONTENT)` 与 24px 瓦片二维边缘检测，彻底消除避让盲区与在 Word / 浏览器搜索栏附近反复闪烁的问题。 |
| **12 小时天气 & 两行待办** | 天气页新增未来 **12 小时逐时预报**；待办清单支持超长标题自动两行折行显示；支持 vivo 原子待办本地快照桥接。 |
| **纯粹无打扰 & 低功耗瘦身** | **永久移除 AI 额度模块**与后台账号轮询、禁用上游在线自动更新弹窗；配合 `shade_mesh` 顶点共享、按需硬件采样、30fps 低耗流光节拍与可复用 `DIBSection`，全天挂在桌面依然轻盈省电。 |

---

## 构建与 GitHub Releases

仓库 `.gitignore` 已忽略 `daozai.exe`、`/target/`、`/dist/` 与 `*.pdb`。在 GitHub Releases 页面提供安装包可通过以下任一方式完成：

<details>
<summary>方式一（推荐）：推送版本标签，由 GitHub Actions 自动编译并上传 .exe 到 Release</summary>

仓库已配置 [`.github/workflows/release.yml`](.github/workflows/release.yml)。只需创建并推送一个以 `v` 开头的标签：

```bash
git tag v0.6.66-mod.29
git push origin v0.6.66-mod.29
```

GitHub Actions 会自动拉取 Windows 环境与 NSIS、运行 `scripts/package.ps1`，并在对应 Tag 的 **Releases** 页面自动生成发布说明与以下附件：

- `Daozai-Setup-v*-x64.exe` — NSIS 标准安装程序
- `Daozai-v*-windows-x64.zip` — 解压即用的便携版压缩包
- `SHA256SUMS.txt` — 安装包与便携包校验和

</details>

<details id="本地编译与测试">
<summary>方式二：本地从源码编译、运行测试与手动打包</summary>

环境要求：Windows 10 / 11（x64）与稳定版 Rust。

```powershell
# 运行单元测试与 UI 回归测试
cargo test --lib

# 编译 Release 可执行文件（生成 target/release/daozai.exe）
cargo build --release --bin daozai

# 若本机已安装 NSIS，可直接一键打好安装包与便携包（输出到 dist/）
pwsh -NoProfile -File .\scripts\package.ps1
```

</details>

---

## 致谢与开源协议

- **致谢原版**：感谢 **[Renly1994/xiaotang-daozai](https://github.com/Renly1994/xiaotang-daozai)** 带来的「岛仔 · Daozai」创意设计与扎实工程基础。
- **开源协议**：与原版一致，采用 **[MIT License](LICENSE)** 开源。
- **延伸阅读**：[使用指南](docs/USAGE.md) · [隐私说明](docs/PRIVACY.md) · [依赖说明](docs/DEPENDENCIES.md) · [第三方许可](THIRD_PARTY_NOTICES.txt) · [贡献指南](CONTRIBUTING.md)
