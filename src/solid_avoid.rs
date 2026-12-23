//! 基于屏幕像素采样的智能避让：岛区域背后/附近出现非纯色信息内容时收成细线，
//! 纯色（无遮挡信息）或用户长时间无操作后恢复显示。
#[cfg(windows)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};
#[cfg(windows)]
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SampleRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SampleConfig {
    pub rects: Vec<SampleRect>,
    pub island_rect: SampleRect,
    pub collapsed: bool,
    pub paused: bool,
}

pub fn rect_overlaps(a: SampleRect, b: SampleRect) -> bool {
    a.w > 0
        && a.h > 0
        && b.w > 0
        && b.h > 0
        && a.x < b.x.saturating_add(b.w)
        && a.x.saturating_add(a.w) > b.x
        && a.y < b.y.saturating_add(b.h)
        && a.y.saturating_add(a.h) > b.y
}

/// 分析采样带像素（BGRA）是否包含非纯色信息内容（文字、标签、图标、图案等）。
/// 纯色背景、极平缓的单色渐变与单像素细分割线返回 `false`；
/// 检测到局部 2D 笔划/图标轮廓或大面积高对比色块时返回 `true`。
pub fn is_non_solid_strip(bgra: &[[u8; 4]], width: usize, height: usize) -> bool {
    let total = bgra.len();
    if total == 0 || width == 0 || height == 0 || width * height > total {
        return false;
    }
    let mut min_rgb = [255u8; 3];
    let mut max_rgb = [0u8; 3];
    for p in bgra {
        for c in 0..3 {
            min_rgb[c] = min_rgb[c].min(p[c]);
            max_rgb[c] = max_rgb[c].max(p[c]);
        }
    }
    let max_spread = (0..3).map(|c| max_rgb[c] - min_rgb[c]).max().unwrap_or(0);
    // 忽略窗口 Mica/亚克力微弱底噪与极轻微明暗梯度，避免打开 QQ 等现代窗口时误触发避让。
    if max_spread <= 14 {
        return false;
    }

    let step_diff = |a: [u8; 4], b: [u8; 4]| -> u8 {
        a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2]))
    };

    let mut sharp_edges = 0usize;
    let mut total_edges = 0usize;
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let p = bgra[row + x];
            if x + 1 < width {
                total_edges += 1;
                if step_diff(p, bgra[row + x + 1]) >= 20 {
                    sharp_edges += 1;
                }
            }
            if y + 1 < height {
                total_edges += 1;
                if step_diff(p, bgra[row + width + x]) >= 20 {
                    sharp_edges += 1;
                }
            }
        }
    }
    if total_edges > 0 && sharp_edges * 100 >= total_edges * 4 && max_spread >= 24 {
        return true;
    }

    // 分块局部 2D 笔划检测：宽岛体下即使只有一个短标题、标签或小图标（占比不足全局 4%），
    // 在其所在的 24px 局部窗口内也会同时产生明显的横/纵向锐边；而 1px 竖线或平滑渐变不会。
    let tile_has_content = |x0: usize, x1: usize, y0: usize, y1: usize| -> bool {
        let mut tmin = [255u8; 3];
        let mut tmax = [0u8; 3];
        let mut h_edges = 0usize;
        let mut v_edges = 0usize;
        let mut t_edges = 0usize;
        for y in y0..y1 {
            let row = y * width;
            for x in x0..x1 {
                let p = bgra[row + x];
                for c in 0..3 {
                    tmin[c] = tmin[c].min(p[c]);
                    tmax[c] = tmax[c].max(p[c]);
                }
                if x + 1 < x1 {
                    t_edges += 1;
                    if step_diff(p, bgra[row + x + 1]) >= 20 {
                        h_edges += 1;
                    }
                }
                if y + 1 < y1 {
                    t_edges += 1;
                    if step_diff(p, bgra[row + width + x]) >= 20 {
                        v_edges += 1;
                    }
                }
            }
        }
        let local_spread = (0..3).map(|c| tmax[c] - tmin[c]).max().unwrap_or(0);
        local_spread >= 24
            && h_edges >= 4
            && v_edges >= 4
            && t_edges > 0
            && (h_edges + v_edges) * 100 >= t_edges * 5
    };

    if width >= height && width > 28 {
        let mut x0 = 0usize;
        while x0 < width {
            let x1 = (x0 + 24).min(width);
            if x1 - x0 >= 8 && tile_has_content(x0, x1, 0, height) {
                return true;
            }
            if x1 == width {
                break;
            }
            x0 += 12;
        }
    } else if height > width && height > 28 {
        let mut y0 = 0usize;
        while y0 < height {
            let y1 = (y0 + 24).min(height);
            if y1 - y0 >= 8 && tile_has_content(0, width, y0, y1) {
                return true;
            }
            if y1 == height {
                break;
            }
            y0 += 12;
        }
    }

    // 大面积色块拼接或渐变图像：以首像素作为基准统计明显偏离像素比例。
    let base = bgra[0];
    let outliers = bgra
        .iter()
        .filter(|&&p| step_diff(p, base) >= 20)
        .count();
    max_spread >= 32 && outliers * 100 >= total * 12
}

/// 生成多个采样条带的粗略色彩特征（均值 BGR + 起伏档位），对光标闪烁与局部 1px 重绘钝感，
/// 避免展开态周边有动态微调控件时频繁打破护栏导致反复显隐。
pub fn strip_signature(strips: &[&[[u8; 4]]]) -> u64 {
    let (mut sum_b, mut sum_g, mut sum_r, mut count) = (0u64, 0u64, 0u64, 0u64);
    let (mut min_l, mut max_l) = (255u8, 0u8);
    for strip in strips {
        let step = (strip.len() / 16).max(1);
        for p in strip.iter().step_by(step) {
            sum_b += u64::from(p[0]);
            sum_g += u64::from(p[1]);
            sum_r += u64::from(p[2]);
            let l = ((u16::from(p[0]) + u16::from(p[1]) + u16::from(p[2])) / 3) as u8;
            min_l = min_l.min(l);
            max_l = max_l.max(l);
            count += 1;
        }
    }
    if count == 0 {
        return 1;
    }
    let b = (sum_b / count) & 0xff;
    let g = (sum_g / count) & 0xff;
    let r = (sum_r / count) & 0xff;
    let spread = u64::from(max_l - min_l);
    1 | (b << 8) | (g << 16) | (r << 24) | (spread << 32)
}

fn sig_similar(a: u64, b: u64) -> bool {
    if a == 0 || b == 0 {
        return false;
    }
    if a == b {
        return true;
    }
    let ch = |v: u64, shift: u32| ((v >> shift) & 0xff) as u8;
    ch(a, 8).abs_diff(ch(b, 8)) <= 12
        && ch(a, 16).abs_diff(ch(b, 16)) <= 12
        && ch(a, 24).abs_diff(ch(b, 24)) <= 12
        && ch(a, 32).abs_diff(ch(b, 32)) <= 14
}

/// 记录智能纯色避让的防抖、护栏与防震荡锁定状态：
/// - 同一周边粗略特征或单帧切窗/闪烁抖动不触发“先隐藏再弹出”；
/// - 连续 3 帧（约 1.5s）确认非纯色才收起；
/// - 同一前台窗口若因中心纯色与边缘按钮分歧、PrintWindow/BitBlt 混杂或半透明圆角边缘
///   产生连续快速跳变，则强制冷却并锁定保持显示直到切换窗口。
#[derive(Default, Debug)]
pub struct AvoidTrack {
    current_non_solid: bool,
    solid_streak: u8,
    non_solid_streak: u8,
    last_fg: isize,
    guarded_perimeter: Option<(isize, u64)>,
    last_restore_fg: Option<isize>,
    locked_visible_fg: Option<isize>,
    settle_ticks: u8,
    tick: u32,
    last_flip_tick: u32,
    rapid_flips: u8,
}

/// 同一前台窗口内两次状态翻转间隔小于等于该值（约 8 秒）视为快速抖动。
const RAPID_FLIP_GAP_TICKS: u32 = 16;
/// `step_direct` 每次状态翻转后的最小保持期（约 2 秒），杜绝秒级反复跳动。
const DIRECT_COOLDOWN_TICKS: u8 = 4;

impl AvoidTrack {
    fn record_flip(&mut self) {
        if self.last_flip_tick > 0 && self.tick.saturating_sub(self.last_flip_tick) <= RAPID_FLIP_GAP_TICKS {
            self.rapid_flips = self.rapid_flips.saturating_add(1);
        } else {
            self.rapid_flips = 1;
        }
        self.last_flip_tick = self.tick;
    }

    pub fn step(&mut self, collapsed: bool, fg: isize, any_non_solid: bool, sig: u64) -> bool {
        self.tick = self.tick.saturating_add(1);
        let fg_changed = self.last_fg != 0 && self.last_fg != fg;
        self.last_fg = fg;
        if fg_changed {
            // 切窗瞬间常伴随过渡动画或重绘，清零非纯色计数并解除上一窗口的防震荡锁。
            self.non_solid_streak = 0;
            self.settle_ticks = 0;
            self.rapid_flips = 0;
            self.last_flip_tick = 0;
            if self.locked_visible_fg != Some(fg) {
                self.locked_visible_fg = None;
            }
        } else {
            self.settle_ticks = self.settle_ticks.saturating_sub(1);
        }
        if let Some((saved_fg, saved_sig)) = self.guarded_perimeter {
            if saved_fg != fg && (saved_sig == 0 || !sig_similar(saved_sig, sig)) {
                self.guarded_perimeter = None;
            }
        }

        let prev = self.current_non_solid;
        if collapsed {
            self.non_solid_streak = 0;
            if any_non_solid {
                self.current_non_solid = true;
                self.solid_streak = 0;
                self.guarded_perimeter = None;
            } else {
                self.solid_streak = self.solid_streak.saturating_add(1);
                if self.solid_streak >= 2 {
                    self.current_non_solid = false;
                    self.guarded_perimeter = Some((fg, 0));
                    self.settle_ticks = 8;
                    if self.last_restore_fg == Some(fg) {
                        // 同一前台窗口再次从折叠恢复（典型边缘/中心分歧震荡），锁定显示直到切换窗口。
                        self.locked_visible_fg = Some(fg);
                    }
                    self.last_restore_fg = Some(fg);
                }
            }
        } else {
            if any_non_solid {
                if let Some((saved_fg, 0)) = self.guarded_perimeter {
                    if saved_fg == fg {
                        self.guarded_perimeter = Some((saved_fg, sig));
                    }
                }
            }
            if self.locked_visible_fg == Some(fg) || self.settle_ticks > 0 {
                self.non_solid_streak = 0;
                self.current_non_solid = false;
            } else if any_non_solid {
                let suppress = match self.guarded_perimeter {
                    Some((saved_fg, 0)) if saved_fg == fg => {
                        self.guarded_perimeter = Some((saved_fg, sig));
                        true
                    }
                    Some((_, saved_sig)) if sig_similar(saved_sig, sig) => {
                        self.guarded_perimeter = Some((fg, saved_sig));
                        true
                    }
                    _ => false,
                };
                if suppress {
                    self.non_solid_streak = 0;
                } else {
                    self.solid_streak = 0;
                    self.non_solid_streak = self.non_solid_streak.saturating_add(1);
                    if self.non_solid_streak >= 3 {
                        self.guarded_perimeter = None;
                        self.current_non_solid = true;
                    }
                }
            } else {
                self.non_solid_streak = 0;
                self.solid_streak = self.solid_streak.saturating_add(1);
                if self.solid_streak >= 2 {
                    self.current_non_solid = false;
                    self.guarded_perimeter = None;
                }
            }
        }

        if self.current_non_solid != prev {
            self.record_flip();
        }
        self.current_non_solid
    }

    /// 直接透过 PrintWindow 采到岛体正后方真实像素时的状态机：
    /// - 展开与折叠双向均要求连续 2 帧一致，避免单帧抖动；
    /// - 保留同窗口的 `settle_ticks` / `locked_visible_fg`，绝不因 PrintWindow 与 BitBlt 交替而清零护栏；
    /// - 每次翻转后进入最短 2 秒冷静期；若同一窗口短时间内连续快速翻转 3 次（如重叠窗口/圆角阴影震荡），
    ///   自动锁定保持显示直到切窗。正常慢速切标签不受影响。
    pub fn step_direct(&mut self, collapsed: bool, fg: isize, any_non_solid: bool) -> bool {
        self.tick = self.tick.saturating_add(1);
        let fg_changed = self.last_fg != 0 && self.last_fg != fg;
        self.last_fg = fg;
        if fg_changed {
            self.non_solid_streak = 0;
            self.solid_streak = 0;
            self.settle_ticks = 0;
            self.rapid_flips = 0;
            self.last_flip_tick = 0;
            self.guarded_perimeter = None;
            if self.locked_visible_fg != Some(fg) {
                self.locked_visible_fg = None;
            }
        } else {
            self.settle_ticks = self.settle_ticks.saturating_sub(1);
        }
        if self.locked_visible_fg == Some(fg) {
            self.non_solid_streak = 0;
            self.solid_streak = 0;
            self.current_non_solid = false;
            return false;
        }
        if self.settle_ticks > 0 {
            // 冷静期内仅重置相反方向计数，防止冷静期刚结束就瞬间反转。
            self.non_solid_streak = 0;
            self.solid_streak = 0;
            return self.current_non_solid;
        }

        let prev = self.current_non_solid;
        if any_non_solid {
            self.solid_streak = 0;
            self.non_solid_streak = self.non_solid_streak.saturating_add(1);
            if self.non_solid_streak >= 2 {
                self.current_non_solid = true;
            }
        } else {
            self.non_solid_streak = 0;
            self.solid_streak = self.solid_streak.saturating_add(1);
            if self.solid_streak >= 2 {
                self.current_non_solid = false;
            }
        }
        if self.current_non_solid != prev {
            self.record_flip();
            if !fg_changed && self.rapid_flips >= 3 {
                // 同一前台窗口内短时间反复跳变，强制锁定保持显示直至切换窗口。
                self.locked_visible_fg = Some(fg);
                self.current_non_solid = false;
                self.non_solid_streak = 0;
                self.solid_streak = 0;
                self.settle_ticks = 0;
            } else {
                self.settle_ticks = DIRECT_COOLDOWN_TICKS;
            }
        }
        // 保持与参数 `collapsed` 语义一致的防御：若外部未折叠但状态已一致，无额外副作用。
        let _ = collapsed;
        self.current_non_solid
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
        SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, SRCCOPY,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_EXSTYLE, WS_EX_TRANSPARENT,
    };

    const PW_RENDERFULLCONTENT: u32 = 2;

    #[link(name = "user32")]
    extern "system" {
        fn PrintWindow(hwnd: HWND, hdc_blt: HDC, n_flags: u32) -> BOOL;
    }

    #[derive(Clone, Copy)]
    struct OverlapTarget {
        hwnd: HWND,
        win_rect: SampleRect,
        visible_rect: SampleRect,
    }

    #[derive(Default)]
    struct Shared {
        config: SampleConfig,
        non_solid: Option<bool>,
    }

    pub struct Sampler {
        shared: Arc<Mutex<Shared>>,
        stop: Arc<AtomicBool>,
    }

    impl Sampler {
        pub fn start() -> Self {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let stop = Arc::new(AtomicBool::new(false));
            let (state, flag) = (shared.clone(), stop.clone());
            let _ = std::thread::Builder::new()
                .name("daozai-solid-avoid".into())
                .spawn(move || {
                    let mut track = AvoidTrack::default();
                    let mut scratch = CaptureScratch::default();

                    while !flag.load(Ordering::Relaxed) {
                        let config = state.lock().map(|s| s.config.clone()).unwrap_or_default();
                        let steady = if !config.paused && !config.rects.is_empty() {
                            let fg = unsafe { GetForegroundWindow().0 as isize };
                            let fg_changed = track.last_fg != 0 && track.last_fg != fg;
                            let target = if config.island_rect.w > 0 && config.island_rect.h > 0 {
                                top_overlapping_window(config.island_rect)
                            } else {
                                None
                            };
                            let (direct_behind, any_non_solid, sig) = if config.island_rect.w > 0
                                && config.island_rect.h > 0
                                && target.is_none()
                            {
                                // 岛体区域背景是桌面（没有任何非桌面应用窗口遮挡其下方），不触发避让隐藏。
                                (true, false, 0)
                            } else if let Some(hit) = target {
                                // 无论当前是展开还是折叠，都统一优先透过 PrintWindow 读取岛体正后方同一块区域，
                                // 彻底保证两态采样结果一致，根治 Word 搜索栏等界面“展开 PrintWindow / 折叠 BitBlt”来回乱闪。
                                if let Some((px, w, h)) = scratch.capture_window_region(hit, config.island_rect) {
                                    let non_solid = is_non_solid_strip(&px, w, h);
                                    (true, non_solid, 0)
                                } else {
                                    // PrintWindow 失败（如部分硬件加速 Electron/Chromium 窗口）回退到屏幕 BitBlt：
                                    // 折叠态与展开态采样区域不同（中心 vs 两侧边带），必须统一走 `AvoidTrack::step`
                                    // 保留护栏与防震荡锁定，绝不能在折叠态切入 `step_direct` 清空护栏导致反复闪烁。
                                    let captured = scratch.capture_rects(&config.rects);
                                    let non_solid = captured.iter().any(|(px, w, h)| is_non_solid_strip(px, *w, *h));
                                    let sig = if config.collapsed {
                                        0
                                    } else {
                                        let refs: Vec<&[[u8; 4]]> = captured.iter().map(|(px, _, _)| px.as_slice()).collect();
                                        strip_signature(&refs)
                                    };
                                    (false, non_solid, sig)
                                }
                            } else {
                                let captured = scratch.capture_rects(&config.rects);
                                let non_solid = captured.iter().any(|(px, w, h)| is_non_solid_strip(px, *w, *h));
                                let sig = {
                                    let refs: Vec<&[[u8; 4]]> = captured.iter().map(|(px, _, _)| px.as_slice()).collect();
                                    strip_signature(&refs)
                                };
                                (false, non_solid, sig)
                            };
                            let current_non_solid = if direct_behind {
                                track.step_direct(config.collapsed, fg, any_non_solid)
                            } else {
                                track.step(config.collapsed, fg, any_non_solid, sig)
                            };

                            if let Ok(mut s) = state.lock() {
                                s.non_solid = Some(current_non_solid);
                            }
                            !fg_changed && !any_non_solid && !current_non_solid && track.settle_ticks == 0 && target.is_none()
                        } else {
                            true
                        };

                        // 纯桌面静止时降为 1 秒轮询；有窗口在岛下方时保持 500ms 灵敏响应。
                        let sleep_steps = if steady { 10 } else { 5 };
                        for _ in 0..sleep_steps {
                            if flag.load(Ordering::Relaxed) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                });
            Self { shared, stop }
        }

        pub fn set_config(&self, config: SampleConfig) {
            if let Ok(mut s) = self.shared.lock() {
                if s.config != config {
                    s.config = config;
                }
            }
        }

        pub fn non_solid(&self) -> Option<bool> {
            self.shared.lock().ok().and_then(|s| s.non_solid)
        }
    }

    impl Drop for Sampler {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn top_overlapping_window(island: SampleRect) -> Option<OverlapTarget> {
        struct Search {
            island: SampleRect,
            self_pid: u32,
            hit: Option<OverlapTarget>,
        }
        unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
            let search = &mut *(param.0 as *mut Search);
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return BOOL(1);
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            if cloaked != 0 {
                return BOOL(1);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == search.self_pid {
                return BOOL(1);
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TRANSPARENT.0 != 0 {
                return BOOL(1);
            }
            let mut cls_buf = [0u16; 64];
            let cls_len = GetClassNameW(hwnd, &mut cls_buf);
            let cls = String::from_utf16_lossy(&cls_buf[..cls_len.max(0) as usize]);
            if matches!(
                cls.as_str(),
                "Progman"
                    | "WorkerW"
                    | "Shell_TrayWnd"
                    | "Shell_SecondaryTrayWnd"
                    | "EdgeUiInputTopWndClass"
                    | "EdgeUiInputWndClass"
                    | "DummyDWMListenerWindow"
                    | "ForegroundStaging"
                    | "Internet Explorer_Hidden"
            ) {
                return BOOL(1);
            }
            let mut ext_rect = RECT::default();
            let mut raw_rect = RECT::default();
            let has_raw = GetWindowRect(hwnd, &mut raw_rect).is_ok();
            let has_ext = DwmGetWindowAttribute(
                hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS,
                (&mut ext_rect as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
            .is_ok();
            if !has_ext && !has_raw {
                return BOOL(1);
            }
            let vis = if has_ext { ext_rect } else { raw_rect };
            let raw = if has_raw { raw_rect } else { ext_rect };
            let visible_rect = SampleRect {
                x: vis.left,
                y: vis.top,
                w: vis.right - vis.left,
                h: vis.bottom - vis.top,
            };
            let win_rect = SampleRect {
                x: raw.left,
                y: raw.top,
                w: raw.right - raw.left,
                h: raw.bottom - raw.top,
            };
            if visible_rect.w > 1 && visible_rect.h > 1 && rect_overlaps(visible_rect, search.island) {
                search.hit = Some(OverlapTarget { hwnd, win_rect, visible_rect });
                return BOOL(0);
            }
            BOOL(1)
        }
        let mut search = Search {
            island,
            self_pid: unsafe { GetCurrentProcessId() },
            hit: None,
        };
        let _ = unsafe { EnumWindows(Some(visit), LPARAM((&mut search as *mut Search) as isize)) };
        search.hit
    }

    /// 复用 GDI DC 与 DIBSection，避免每次采样反复创建销毁内核位图句柄。
    #[derive(Default)]
    struct CaptureScratch {
        bmp: Option<windows::Win32::Graphics::Gdi::HBITMAP>,
        bits: *mut std::ffi::c_void,
        cap_w: i32,
        cap_h: i32,
    }

    impl Drop for CaptureScratch {
        fn drop(&mut self) {
            if let Some(bmp) = self.bmp.take() {
                unsafe { let _ = DeleteObject(bmp); }
            }
        }
    }

    impl CaptureScratch {
        fn ensure_bitmap(
            &mut self,
            screen_dc: windows::Win32::Graphics::Gdi::HDC,
            w: i32,
            h: i32,
        ) -> Option<windows::Win32::Graphics::Gdi::HBITMAP> {
            if self.bmp.is_some() && w <= self.cap_w && h <= self.cap_h {
                return self.bmp;
            }
            if let Some(old) = self.bmp.take() {
                unsafe { let _ = DeleteObject(old); }
            }
            self.bits = std::ptr::null_mut();
            let nw = w.max(self.cap_w);
            let nh = h.max(self.cap_h);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: nw,
                    biHeight: -nh, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
            let Ok(bmp) = (unsafe { CreateDIBSection(screen_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }) else {
                return None;
            };
            if bmp.is_invalid() || bits.is_null() {
                if !bmp.is_invalid() {
                    unsafe { let _ = DeleteObject(bmp); }
                }
                return None;
            }
            self.bmp = Some(bmp);
            self.bits = bits;
            self.cap_w = nw;
            self.cap_h = nh;
            Some(bmp)
        }

        fn capture_rects(&mut self, rects: &[SampleRect]) -> Vec<(Vec<[u8; 4]>, usize, usize)> {
            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.0.is_null() {
                    return Vec::new();
                }
                let mem_dc = CreateCompatibleDC(screen_dc);
                if mem_dc.0.is_null() {
                    let _ = ReleaseDC(None, screen_dc);
                    return Vec::new();
                }
                let mut out = Vec::with_capacity(rects.len());
                for r in rects {
                    let w = r.w.clamp(1, 1024);
                    let h = r.h.clamp(1, 256);
                    let Some(bmp) = self.ensure_bitmap(screen_dc, w, h) else {
                        continue;
                    };
                    let prev = SelectObject(mem_dc, bmp);
                    if BitBlt(mem_dc, 0, 0, w, h, screen_dc, r.x, r.y, SRCCOPY).is_ok() {
                        let stride = self.cap_w as usize;
                        let src = std::slice::from_raw_parts(self.bits.cast::<[u8; 4]>(), stride * (self.cap_h as usize));
                        let mut pixels = Vec::with_capacity((w as usize) * (h as usize));
                        for row in 0..h as usize {
                            let start = row * stride;
                            pixels.extend_from_slice(&src[start..start + w as usize]);
                        }
                        out.push((pixels, w as usize, h as usize));
                    }
                    SelectObject(mem_dc, prev);
                }
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                out
            }
        }

        /// 通过 `PrintWindow(PW_RENDERFULLCONTENT)` 直接抓取岛体正后方目标窗口的局部像素，
        /// 仅分配 `(rel_x + overlap.w) x (rel_y + overlap.h)` 大小的可复用 DIBSection（顶部停靠约几百 KB）。
        fn capture_window_region(
            &mut self,
            target: OverlapTarget,
            island: SampleRect,
        ) -> Option<(Vec<[u8; 4]>, usize, usize)> {
            let left = island.x.max(target.visible_rect.x);
            let mut top = island.y.max(target.visible_rect.y);
            let right = island.x.saturating_add(island.w).min(target.visible_rect.x.saturating_add(target.visible_rect.w));
            let bottom = island.y.saturating_add(island.h).min(target.visible_rect.y.saturating_add(target.visible_rect.h));
            // 避开窗口最顶部的 1~4px 细边框/阴影线，采样岛体实际遮挡的标题栏/标签栏内容区。
            if bottom - top >= 14 && top <= target.visible_rect.y.saturating_add(4) {
                top = (target.visible_rect.y.saturating_add(5)).min(bottom - 8);
            }
            let ow = right - left;
            let oh = bottom - top;
            if ow < 4 || oh < 4 {
                return None;
            }
            let rel_x = left - target.win_rect.x;
            let rel_y = top - target.win_rect.y;
            if rel_x < 0 || rel_y < 0 {
                return None;
            }
            let cap_w = rel_x.saturating_add(ow);
            let cap_h = rel_y.saturating_add(oh);
            // 防止侧边深处停靠分配整屏大位图（>256px 高时回退到轻量的周边 BitBlt）。
            if cap_w <= 0 || cap_h <= 0 || cap_w > 3840 || cap_h > 256 {
                return None;
            }
            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.0.is_null() {
                    return None;
                }
                let mem_dc = CreateCompatibleDC(screen_dc);
                if mem_dc.0.is_null() {
                    let _ = ReleaseDC(None, screen_dc);
                    return None;
                }
                let Some(bmp) = self.ensure_bitmap(screen_dc, cap_w, cap_h) else {
                    let _ = DeleteDC(mem_dc);
                    let _ = ReleaseDC(None, screen_dc);
                    return None;
                };
                let stride = self.cap_w as usize;
                let total_cap = stride * (self.cap_h as usize);
                std::ptr::write_bytes(self.bits.cast::<u8>(), 0, total_cap * 4);
                let prev = SelectObject(mem_dc, bmp);
                let ok = PrintWindow(target.hwnd, mem_dc, PW_RENDERFULLCONTENT).as_bool();
                let mut result = None;
                if ok {
                    let src = std::slice::from_raw_parts(self.bits.cast::<[u8; 4]>(), total_cap);
                    let mut pixels = Vec::with_capacity((ow as usize) * (oh as usize));
                    let mut unpainted = 0usize;
                    let mut fill_sample: Option<[u8; 4]> = None;
                    for row in 0..oh as usize {
                        let y = (rel_y as usize) + row;
                        let start = y * stride + (rel_x as usize);
                        let slice = &src[start..start + (ow as usize)];
                        for &p in slice {
                            if p == [0, 0, 0, 0] {
                                unpainted += 1;
                            } else if fill_sample.is_none() {
                                fill_sample = Some(p);
                            }
                            pixels.push(p);
                        }
                    }
                    // 超过一半是未绘制透明零像素（如 PrintWindow 遇到部分硬件加速/分层窗口）视为抓取失败，回退 BitBlt。
                    // 若仅存在少量圆角/阴影透明角像素，则用邻近已绘制底色填充，避免误造出黑白锐边触发频繁避让。
                    if let Some(sample) = fill_sample {
                        if unpainted * 2 <= pixels.len() {
                            if unpainted > 0 {
                                for p in &mut pixels {
                                    if *p == [0, 0, 0, 0] {
                                        *p = sample;
                                    }
                                }
                            }
                            result = Some((pixels, ow as usize, oh as usize));
                        }
                    }
                }
                SelectObject(mem_dc, prev);
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                result
            }
        }
    }
}

#[cfg(windows)]
pub use win::Sampler;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_solid_and_gentle_gradient_are_treated_as_solid() {
        let solid = vec![[32u8, 48, 96, 255]; 120 * 6];
        assert!(!is_non_solid_strip(&solid, 120, 6));

        let mut gradient = Vec::with_capacity(120 * 6);
        for _y in 0..6 {
            for x in 0..120 {
                let v = (40 + x / 6) as u8;
                gradient.push([v, v + 4, v + 8, 255]);
            }
        }
        assert!(!is_non_solid_strip(&gradient, 120, 6));
    }

    #[test]
    fn text_like_edges_and_high_contrast_blocks_trigger_non_solid() {
        let mut strip = vec![[245u8, 245, 245, 255]; 120 * 6];
        // Simulate dark text glyphs / tab dividers across the strip
        for y in 1..5 {
            for x in [20usize, 22, 24, 30, 32, 34, 48, 50, 70, 72] {
                strip[y * 120 + x] = [30, 30, 30, 255];
            }
        }
        assert!(is_non_solid_strip(&strip, 120, 6));

        let mut split = vec![[20u8, 20, 20, 255]; 100 * 4];
        for y in 0..4 {
            for x in 50..100 {
                split[y * 100 + x] = [230, 230, 230, 255];
            }
        }
        assert!(is_non_solid_strip(&split, 100, 4));
    }

    #[test]
    fn switching_apps_with_unchanged_perimeter_or_single_glitch_never_hides_and_reappears() {
        let mut track = AvoidTrack::default();
        // 先在折叠态检测到纯色并恢复显示，同时周围存在固定特征 sig=0xabc
        assert!(!track.step(true, 100, false, 0x111));
        assert!(!track.step(true, 100, false, 0x111));
        assert!(!track.step(false, 100, true, 0xabc));
        assert!(!track.step(false, 100, true, 0xabc));

        // 切换到另一个前台窗口 200，周边特征未变：必须继续保持显示
        assert!(!track.step(false, 200, true, 0xabc));
        assert!(!track.step(false, 200, true, 0xabc));

        // 切换到窗口 300 瞬间只有 1 帧波动，随后恢复纯色：不能收起
        assert!(!track.step(false, 300, true, 0xdef));
        assert!(!track.step(false, 300, false, 0x222));

        // 新窗口持续 3 帧确实出现真实非纯色内容：正常避让收起，持续 2 帧恢复纯色后再显示
        let sig_changed = 1 | (220u64 << 8) | (40u64 << 16) | (40u64 << 24) | (80u64 << 32);
        assert!(!track.step(false, 300, true, sig_changed));
        assert!(!track.step(false, 300, true, sig_changed));
        assert!(track.step(false, 300, true, sig_changed));
        assert!(track.step(true, 300, false, 0));
        assert!(!track.step(true, 300, false, 0));
    }

    #[test]
    fn qq_like_hairline_divider_and_cursor_blink_never_ping_pong() {
        // 1) 1px 细分割线 + Mica 微噪点不应触发非纯色避让
        let mut strip = vec![[242u8, 244, 248, 255]; 30 * 19];
        for y in 0..19 {
            strip[y * 30 + 15] = [228, 230, 236, 255];
        }
        assert!(!is_non_solid_strip(&strip, 30, 19));

        // 2) 打开 QQ 时中心纯色但边缘特征微弱闪烁：绝不会反复显示又隐藏
        let mut track = AvoidTrack::default();
        let qq = 400isize;
        let base_sig = strip_signature(&[&strip]);
        let mut jittered = strip.clone();
        jittered[0] = [235, 238, 242, 255];
        let jitter_sig = strip_signature(&[&jittered]);

        assert!(!track.step(true, qq, false, 0));
        assert!(!track.step(true, qq, false, 0));
        assert!(!track.step(false, qq, true, base_sig));
        assert!(!track.step(false, qq, true, jitter_sig));
        assert!(!track.step(false, qq, true, jitter_sig));

        // 3) 即使冷静期过后在同一窗口发生过一次隐藏又立刻恢复，也会彻底锁定显示直到切换其他窗口
        let wildly_diff = 1 | (20u64 << 8) | (20u64 << 16) | (20u64 << 24) | (120u64 << 32);
        for _ in 0..6 {
            assert!(!track.step(false, qq, true, wildly_diff));
        }
        assert!(track.step(false, qq, true, wildly_diff));
        assert!(track.step(true, qq, false, 0));
        assert!(!track.step(true, qq, false, 0));
        for _ in 0..12 {
            assert!(!track.step(false, qq, true, wildly_diff), "同窗口禁止再次来回弹跳");
        }
    }

    #[test]
    fn desktop_background_with_non_overlapping_small_windows_stays_visible() {
        let island = SampleRect { x: 800, y: 4, w: 320, h: 36 };
        // 小窗放在左侧或下方，完全不遮挡岛区域
        let left_small = SampleRect { x: 100, y: 80, w: 680, h: 600 };
        let adjacent_left = SampleRect { x: 400, y: 4, w: 390, h: 300 };
        let below_small = SampleRect { x: 750, y: 45, w: 420, h: 500 };
        assert!(!rect_overlaps(left_small, island));
        assert!(!rect_overlaps(adjacent_left, island));
        assert!(!rect_overlaps(below_small, island));

        // 只有真正进入岛区域矩形时才算重叠
        let overlapping = SampleRect { x: 790, y: 10, w: 500, h: 400 };
        assert!(rect_overlaps(overlapping, island));

        // 从有遮挡切回桌面（无重叠窗口，即 any_non_solid=false）时，2 帧后恢复显示并保持可见
        let mut track = AvoidTrack::default();
        assert!(!track.step(false, 100, true, 0x555));
        assert!(!track.step(false, 100, true, 0x555));
        assert!(track.step(false, 100, true, 0x555));
        assert!(track.step(true, 200, false, 0));
        assert!(!track.step(true, 200, false, 0));
        assert!(!track.step(false, 200, false, 0));
    }

    #[test]
    fn small_text_in_wide_island_strip_triggers_non_solid() {
        // 300x20 宽岛体背后大部分为纯色，仅中间 20px 区域有少量文字/小图标笔划：
        // 旧版全局 4% 阈值会漏判，分块 2D 笔划检测必须稳定识别为非纯色。
        let mut wide = vec![[246u8, 246, 246, 255]; 300 * 20];
        for y in (5..15).step_by(2) {
            for x in [142usize, 144, 146, 150, 152, 154] {
                wide[y * 300 + x] = [32, 32, 32, 255];
            }
        }
        assert!(is_non_solid_strip(&wide, 300, 20));

        // 同样宽度下只有一条 1px 竖直分割线（无纵向笔划跳变）仍保持纯色不误触发。
        let mut divider = vec![[246u8, 246, 246, 255]; 300 * 20];
        for y in 0..20 {
            divider[y * 300 + 150] = [180, 180, 180, 255];
        }
        assert!(!is_non_solid_strip(&divider, 300, 20));
    }

    #[test]
    fn direct_mode_retracts_and_restores_repeatedly_within_same_window() {
        let mut track = AvoidTrack::default();
        let browser = 900isize;
        for _ in 0..4 {
            // 标签页有内容 -> 连续 2 帧后收起
            assert!(!track.step_direct(false, browser, true));
            assert!(track.step_direct(false, browser, true));
            // 正常阅读停留（超过快速抖动间隔），不误触发防震荡锁
            for _ in 0..20 {
                assert!(track.step_direct(true, browser, true));
            }
            // 切回纯色空白标签页 -> 连续 2 帧后恢复显示
            assert!(track.step_direct(true, browser, false));
            assert!(!track.step_direct(true, browser, false));
            for _ in 0..20 {
                assert!(!track.step_direct(false, browser, false));
            }
        }
        // 同一窗口内正常慢速反复切标签后，再次出现文字内容仍必须正常收起，绝不被永久锁死
        assert!(!track.step_direct(false, browser, true));
        assert!(track.step_direct(false, browser, true));
    }

    #[test]
    fn direct_mode_locks_visible_on_rapid_oscillation_until_fg_changes() {
        // 复现重叠窗口（如 Word + 微信）下 PrintWindow 边缘/半透明造成的秒级反复跳动：
        // 1) 每次状态翻转至少保持 4 tick（约 2 秒）冷静期；
        // 2) 短时间内同一前台窗口连续跳变 3 次后自动锁定显示，直到切换窗口。
        let mut track = AvoidTrack::default();
        let fg = 7777isize;
        // 第一次收起
        assert!(!track.step_direct(false, fg, true));
        assert!(track.step_direct(false, fg, true));
        // 冷静期内即使立刻变成 false 也不允许弹回（settle_ticks 4→3→2→1 保持稳态，第 4 帧开始计数第 5 帧翻转）
        for _ in 0..3 {
            assert!(track.step_direct(true, fg, false));
        }
        // 冷静期结束后 2 帧恢复显示（第 2 次翻转）
        assert!(track.step_direct(true, fg, false));
        assert!(!track.step_direct(true, fg, false));
        for _ in 0..3 {
            assert!(!track.step_direct(false, fg, true));
        }
        // 短时间内再次尝试收起（第 3 次翻转）-> 自动锁定可见直到切窗
        assert!(!track.step_direct(false, fg, true));
        assert!(!track.step_direct(false, fg, true));
        for _ in 0..30 {
            assert!(!track.step_direct(false, fg, true), "同窗口快速抖动必须锁定保持显示");
        }
        // 切换到新窗口后锁解除，新窗口真实有内容仍能正常收起
        let other = 8888isize;
        assert!(!track.step_direct(false, other, true));
        assert!(track.step_direct(false, other, true));
    }

    #[test]
    fn mixed_printwindow_and_bitblt_never_oscillates_or_clears_cooldown() {
        // 复现 PrintWindow 偶发成功/失败导致 `step_direct` 与 `step` 交替调用：
        // `step_direct` 绝不能清零 `step` 建立的冷静期与防震荡锁。
        let mut track = AvoidTrack::default();
        let fg = 5555isize;
        let sig = strip_signature(&[&[[245, 245, 245, 255], [235, 110, 60, 255]]]);
        // 先经 BitBlt 收起并恢复一次，建立 settle_ticks = 8 冷静期
        assert!(!track.step(false, fg, true, sig));
        assert!(!track.step(false, fg, true, sig));
        assert!(track.step(false, fg, true, sig));
        assert!(track.step(true, fg, false, 0));
        assert!(!track.step(true, fg, false, 0));
        // 冷静期内交替来回喂 PrintWindow(true) 和 BitBlt(true)，必须始终保持稳定显示
        for _ in 0..8 {
            assert!(!track.step_direct(false, fg, true));
            assert!(!track.step(false, fg, true, sig));
        }
    }

    #[test]
    fn bitblt_fallback_never_oscillates_between_side_tab_and_solid_center() {
        // 复现 Electron/Chromium 窗口 PrintWindow 回退到 BitBlt 的场景：
        // 展开态采到右侧标签页（non_solid=true），折叠态采到岛体正下方纯白空白（non_solid=false）。
        // 必须统一走 `step` 保留护栏，恢复显示后绝不再反复闪烁。
        let mut track = AvoidTrack::default();
        let fg = 4242isize;
        let side_tab_sig = strip_signature(&[&[[245, 245, 245, 255], [140, 120, 210, 255]]]);
        // 展开态连续 3 帧检测到侧边标签 -> 首次折叠
        assert!(!track.step(false, fg, true, side_tab_sig));
        assert!(!track.step(false, fg, true, side_tab_sig));
        assert!(track.step(false, fg, true, side_tab_sig));
        // 折叠态采到正下方纯白 -> 2 帧后恢复展开并激活护栏
        assert!(track.step(true, fg, false, 0));
        assert!(!track.step(true, fg, false, 0));
        // 恢复展开后即使持续采到同一侧边标签（超过 20 帧），必须保持稳定显示，不再震荡折叠
        for _ in 0..24 {
            assert!(!track.step(false, fg, true, side_tab_sig));
        }
    }
}
