//! Windows WASAPI 回环实时音频频谱引擎：
//! - 零第三方音频库依赖，直接基于 `windows::Win32::Media::Audio` 采集默认播放设备的混音回环；
//! - 仅在音乐播放时启动采集，暂停/停止后自动释放 `IAudioClient` 进入休眠，空闲零占用；
//! - 采用 512 点 Hann 窗 Radix-2 FFT 拆分 6 个听觉对数频段（超低音 → 高音），配合自适应增益（AGC）
//!   与低音鼓点瞬态检测（`beat_kick`），无论轻音乐还是大动态曲目都能精准同步律动。

use std::f32::consts::TAU;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

pub const BANDS: usize = 6;
const FFT_N: usize = 512;

/// 实时音频频谱快照（所有数值归一化到 `0.0..=1.0`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpectrumFrame {
    /// 6 个对数频段能量：[超低音, 低音, 中低频, 人声中频, 中高频, 高频]。
    pub bands: [f32; BANDS],
    /// 综合低音能量（驱动背景极光波浪与封面呼吸光晕）。
    pub bass: f32,
    /// 全频段平均响度能量。
    pub energy: f32,
    /// 鼓点瞬态冲击（节拍命中时短促跃升，驱动波峰提亮与动感脉冲）。
    pub beat_kick: f32,
    /// 当前是否收到有效非静音实时音频流。
    pub live: bool,
}

/// 纯 Rust 频谱分析器（便于离线单元测试与 WASAPI 线程共用）。
pub struct SpectrumAnalyzer {
    ring: [f32; FFT_N],
    pos: usize,
    filled: usize,
    window: [f32; FFT_N],
    smooth_bands: [f32; BANDS],
    agc_peak: f32,
    bass_avg: f32,
    kick_env: f32,
    silent_frames: u32,
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        let mut window = [0.0f32; FFT_N];
        for (i, w) in window.iter_mut().enumerate() {
            *w = 0.5 * (1.0 - (TAU * i as f32 / (FFT_N - 1) as f32).cos());
        }
        Self {
            ring: [0.0; FFT_N],
            pos: 0,
            filled: 0,
            window,
            smooth_bands: [0.0; BANDS],
            agc_peak: 0.08,
            bass_avg: 0.05,
            kick_env: 0.0,
            silent_frames: 60,
        }
    }
}

impl SpectrumAnalyzer {
    pub fn reset(&mut self) {
        self.ring.fill(0.0);
        self.pos = 0;
        self.filled = 0;
        self.smooth_bands.fill(0.0);
        self.agc_peak = 0.08;
        self.bass_avg = 0.05;
        self.kick_env = 0.0;
        self.silent_frames = 60;
    }

    /// 推入一段单声道 PCM（`-1.0..=1.0`）并产出最新频谱帧。
    pub fn push_samples(&mut self, mono: &[f32], sample_rate: u32) -> SpectrumFrame {
        if mono.is_empty() {
            return self.decay_frame();
        }
        let mut rms_acc = 0.0f32;
        for &s in mono {
            let clamped = s.clamp(-1.0, 1.0);
            rms_acc += clamped * clamped;
            self.ring[self.pos] = clamped;
            self.pos = (self.pos + 1) % FFT_N;
            self.filled = (self.filled + 1).min(FFT_N);
        }
        let rms = (rms_acc / mono.len() as f32).sqrt();
        if rms < 0.0008 {
            return self.decay_frame();
        }
        self.silent_frames = 0;
        if self.filled < FFT_N / 2 {
            return self.snapshot(true);
        }

        // 构造 Hann 加窗输入（从最旧样本到最新样本）
        let mut re = [0.0f32; FFT_N];
        let mut im = [0.0f32; FFT_N];
        for i in 0..FFT_N {
            let idx = (self.pos + i) % FFT_N;
            re[i] = self.ring[idx] * self.window[i];
        }
        fft_in_place(&mut re, &mut im);

        let sr = sample_rate.max(8000) as f32;
        let bin_hz = sr / FFT_N as f32;
        let half = FFT_N / 2;

        // 6 个音乐听觉对数频段边界（Hz）与高频粉色噪声听感补偿权重
        const EDGES: [f32; BANDS + 1] = [45.0, 155.0, 340.0, 720.0, 1650.0, 3800.0, 9600.0];
        const WEIGHTS: [f32; BANDS] = [0.95, 1.15, 1.48, 1.92, 2.45, 3.05];

        let mut raw = [0.0f32; BANDS];
        let mut frame_max = 0.0f32;
        for b in 0..BANDS {
            let lo = ((EDGES[b] / bin_hz).floor() as usize).clamp(1, half - 1);
            let hi = ((EDGES[b + 1] / bin_hz).ceil() as usize).clamp(lo + 1, half);
            let mut sum = 0.0f32;
            let mut peak = 0.0f32;
            let count = (hi - lo) as f32;
            for k in lo..hi {
                let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() / (FFT_N as f32 * 0.5);
                sum += mag;
                if mag > peak {
                    peak = mag;
                }
            }
            // 均值与峰值混合，既保留频段饱满度又突出单音/人声共振峰
            let val = (sum / count * 0.52 + peak * 0.48) * WEIGHTS[b];
            raw[b] = val;
            if val > frame_max {
                frame_max = val;
            }
        }

        // 自适应增益（AGC）：低音量播放时温和放大，大动态爆棚时不削顶
        let target_peak = frame_max.max(0.014);
        if target_peak > self.agc_peak {
            self.agc_peak = self.agc_peak * 0.72 + target_peak * 0.28;
        } else {
            self.agc_peak = (self.agc_peak * 0.992).max(0.014);
        }

        let norm = self.agc_peak.max(0.014);
        for b in 0..BANDS {
            let scaled = (raw[b] / norm).clamp(0.0, 1.35);
            // 柔和伽马压缩，让轻声细节与强拍都层次分明
            let shaped = (scaled / 1.12).clamp(0.0, 1.0).powf(0.72);
            let prev = self.smooth_bands[b];
            self.smooth_bands[b] = if shaped > prev {
                prev * 0.30 + shaped * 0.70
            } else {
                prev * 0.74 + shaped * 0.26
            };
        }

        let bass_now = (self.smooth_bands[0] * 0.62 + self.smooth_bands[1] * 0.38).clamp(0.0, 1.0);
        self.bass_avg = self.bass_avg * 0.92 + bass_now * 0.08;
        let transient = ((bass_now - self.bass_avg * 1.12) / (self.bass_avg + 0.10)).clamp(0.0, 1.0);
        let kick_target = (transient * 1.35).clamp(0.0, 1.0).max((bass_now - 0.58).max(0.0) * 1.25);
        self.kick_env = if kick_target > self.kick_env {
            self.kick_env * 0.25 + kick_target * 0.75
        } else {
            self.kick_env * 0.80 + kick_target * 0.20
        };

        self.snapshot(true)
    }

    pub fn decay_frame(&mut self) -> SpectrumFrame {
        self.silent_frames = self.silent_frames.saturating_add(1);
        for b in &mut self.smooth_bands {
            *b *= 0.80;
            if *b < 0.004 {
                *b = 0.0;
            }
        }
        self.kick_env *= 0.78;
        if self.kick_env < 0.004 {
            self.kick_env = 0.0;
        }
        self.bass_avg = (self.bass_avg * 0.94).max(0.04);
        self.snapshot(self.silent_frames < 24)
    }

    fn snapshot(&self, live: bool) -> SpectrumFrame {
        let bass = (self.smooth_bands[0] * 0.62 + self.smooth_bands[1] * 0.38).clamp(0.0, 1.0);
        let energy = (self.smooth_bands.iter().sum::<f32>() / BANDS as f32).clamp(0.0, 1.0);
        SpectrumFrame {
            bands: self.smooth_bands,
            bass,
            energy,
            beat_kick: self.kick_env.clamp(0.0, 1.0),
            live,
        }
    }
}

/// 原地 512 点 Radix-2 Cooley-Tukey FFT（零堆分配）。
fn fft_in_place(re: &mut [f32; FFT_N], im: &mut [f32; FFT_N]) {
    let mut j = 0usize;
    for i in 1..FFT_N {
        let mut bit = FFT_N >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= FFT_N {
        let half = len >> 1;
        let ang = -TAU / len as f32;
        let wlen_r = ang.cos();
        let wlen_i = ang.sin();
        let mut i = 0;
        while i < FFT_N {
            let mut wr = 1.0f32;
            let mut wi = 0.0f32;
            for k in 0..half {
                let u_r = re[i + k];
                let u_i = im[i + k];
                let v_r = re[i + k + half] * wr - im[i + k + half] * wi;
                let v_i = re[i + k + half] * wi + im[i + k + half] * wr;
                re[i + k] = u_r + v_r;
                im[i + k] = u_i + v_i;
                re[i + k + half] = u_r - v_r;
                im[i + k + half] = u_i - v_i;
                let next_wr = wr * wlen_r - wi * wlen_i;
                wi = wr * wlen_i + wi * wlen_r;
                wr = next_wr;
            }
            i += len;
        }
        len <<= 1;
    }
}

/// 后台 WASAPI 实时频谱监测句柄：按需启停，空闲零开销。
pub struct Monitor {
    frame: Arc<Mutex<SpectrumFrame>>,
    want_active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl Monitor {
    pub fn start() -> Self {
        let frame = Arc::new(Mutex::new(SpectrumFrame::default()));
        let want_active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        {
            let (f, active, halt) = (frame.clone(), want_active.clone(), stop.clone());
            let _ = std::thread::Builder::new()
                .name("daozai-audio-spectrum".into())
                .spawn(move || win::run_loop(f, active, halt));
        }
        Self { frame, want_active, stop }
    }

    pub fn set_active(&self, active: bool) {
        self.want_active.store(active, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> SpectrumFrame {
        self.frame.lock().map(|f| *f).unwrap_or_default()
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

    #[derive(Clone, Copy)]
    enum SampleFmt {
        F32,
        I16,
    }

    struct CaptureSession {
        client: IAudioClient,
        capture: IAudioCaptureClient,
        channels: usize,
        sample_rate: u32,
        fmt: SampleFmt,
    }

    impl Drop for CaptureSession {
        fn drop(&mut self) {
            unsafe {
                let _ = self.client.Stop();
            }
        }
    }

    fn open_loopback() -> Option<CaptureSession> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
            let format_ptr = client.GetMixFormat().ok()?;
            if format_ptr.is_null() {
                return None;
            }
            let tag = std::ptr::addr_of!((*format_ptr).wFormatTag).read_unaligned();
            let channels = std::ptr::addr_of!((*format_ptr).nChannels).read_unaligned() as usize;
            let sample_rate = std::ptr::addr_of!((*format_ptr).nSamplesPerSec).read_unaligned();
            let bits = std::ptr::addr_of!((*format_ptr).wBitsPerSample).read_unaligned();
            let cb_size = std::ptr::addr_of!((*format_ptr).cbSize).read_unaligned();

            let fmt = if tag == WAVE_FORMAT_IEEE_FLOAT && bits == 32 {
                Some(SampleFmt::F32)
            } else if tag == WAVE_FORMAT_PCM && bits == 16 {
                Some(SampleFmt::I16)
            } else if tag == WAVE_FORMAT_EXTENSIBLE && cb_size >= 22 {
                // WAVEFORMATEXTENSIBLE::SubFormat 位于 WAVEFORMATEX 之后 +6 字节（wValidBitsPerSample:u16 + dwChannelMask:u32）
                let base = format_ptr.cast::<u8>();
                let sub_data1 = base
                    .add(std::mem::size_of::<WAVEFORMATEX>() + 6)
                    .cast::<u32>()
                    .read_unaligned();
                match (sub_data1, bits) {
                    (3, 32) => Some(SampleFmt::F32),
                    (1, 16) => Some(SampleFmt::I16),
                    _ => None,
                }
            } else {
                None
            };

            let init_res = if fmt.is_some() && channels > 0 && sample_rate >= 8000 {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    1_000_000, // 100ms 缓冲
                    0,
                    format_ptr,
                    None,
                )
            } else {
                CoTaskMemFree(Some(format_ptr.cast()));
                return None;
            };
            CoTaskMemFree(Some(format_ptr.cast()));
            init_res.ok()?;

            let capture: IAudioCaptureClient = client.GetService().ok()?;
            client.Start().ok()?;
            Some(CaptureSession {
                client,
                capture,
                channels,
                sample_rate,
                fmt: fmt?,
            })
        }
    }

    pub(super) fn run_loop(
        shared: Arc<Mutex<SpectrumFrame>>,
        want_active: Arc<AtomicBool>,
        stop: Arc<AtomicBool>,
    ) {
        let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        let mut session: Option<CaptureSession> = None;
        let mut analyzer = SpectrumAnalyzer::default();
        let mut mono_buf: Vec<f32> = Vec::with_capacity(2048);
        let mut retry_cooldown = 0u8;

        while !stop.load(Ordering::Relaxed) {
            if !want_active.load(Ordering::Relaxed) {
                if session.is_some() {
                    session = None;
                    analyzer.reset();
                    if let Ok(mut f) = shared.lock() {
                        *f = SpectrumFrame::default();
                    }
                }
                std::thread::sleep(Duration::from_millis(80));
                continue;
            }

            if session.is_none() {
                if retry_cooldown > 0 {
                    retry_cooldown -= 1;
                    std::thread::sleep(Duration::from_millis(40));
                    continue;
                }
                session = open_loopback();
                if session.is_none() {
                    retry_cooldown = 25; // 设备暂不可用时 1 秒后重试
                    std::thread::sleep(Duration::from_millis(40));
                    continue;
                }
            }

            let mut failed = false;
            let mut got_audio = false;
            mono_buf.clear();

            if let Some(cap) = &session {
                unsafe {
                    loop {
                        let Ok(pkt_frames) = cap.capture.GetNextPacketSize() else {
                            failed = true;
                            break;
                        };
                        if pkt_frames == 0 {
                            break;
                        }
                        let mut data_ptr = std::ptr::null_mut::<u8>();
                        let mut num_frames = 0u32;
                        let mut flags = 0u32;
                        if cap
                            .capture
                            .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                            .is_err()
                        {
                            failed = true;
                            break;
                        }
                        let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                        if !silent && !data_ptr.is_null() && num_frames > 0 {
                            got_audio = true;
                            let n = num_frames as usize;
                            let ch = cap.channels;
                            let inv_ch = 1.0 / ch as f32;
                            match cap.fmt {
                                SampleFmt::F32 => {
                                    let samples = std::slice::from_raw_parts(
                                        data_ptr.cast::<f32>(),
                                        n * ch,
                                    );
                                    for frame in samples.chunks_exact(ch) {
                                        let sum: f32 = frame.iter().copied().sum();
                                        mono_buf.push(sum * inv_ch);
                                    }
                                }
                                SampleFmt::I16 => {
                                    let samples = std::slice::from_raw_parts(
                                        data_ptr.cast::<i16>(),
                                        n * ch,
                                    );
                                    for frame in samples.chunks_exact(ch) {
                                        let sum: f32 = frame
                                            .iter()
                                            .map(|&v| v as f32 / 32768.0)
                                            .sum();
                                        mono_buf.push(sum * inv_ch);
                                    }
                                }
                            }
                        }
                        let _ = cap.capture.ReleaseBuffer(num_frames);
                    }
                }
                if !failed {
                    let next_frame = if got_audio && !mono_buf.is_empty() {
                        analyzer.push_samples(&mono_buf, cap.sample_rate)
                    } else {
                        analyzer.decay_frame()
                    };
                    if let Ok(mut f) = shared.lock() {
                        *f = next_frame;
                    }
                }
            }

            if failed {
                // 默认播放设备切换（例如插拔耳机/连接蓝牙）时自动重连
                session = None;
                retry_cooldown = 8;
            }
            std::thread::sleep(Duration::from_millis(18));
        }

        drop(session);
        if com_ok {
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_wave(freq: f32, sr: u32, len: usize, amp: f32) -> Vec<f32> {
        (0..len)
            .map(|i| amp * (TAU * freq * i as f32 / sr as f32).sin())
            .collect()
    }

    #[test]
    fn fft_separates_bass_vocal_and_treble_bands() {
        let sr = 48_000;
        let mut bass_a = SpectrumAnalyzer::default();
        let bass_sig = sine_wave(100.0, sr, 1024, 0.4);
        let f_bass = bass_a.push_samples(&bass_sig, sr);
        assert!(f_bass.live);
        assert!(f_bass.bands[0] > f_bass.bands[3] && f_bass.bands[0] > f_bass.bands[5]);

        let mut mid_a = SpectrumAnalyzer::default();
        let mid_sig = sine_wave(1000.0, sr, 1024, 0.4);
        let f_mid = mid_a.push_samples(&mid_sig, sr);
        assert!(f_mid.bands[3] > f_mid.bands[0] && f_mid.bands[3] > f_mid.bands[5]);

        let mut hi_a = SpectrumAnalyzer::default();
        let hi_sig = sine_wave(5500.0, sr, 1024, 0.4);
        let f_hi = hi_a.push_samples(&hi_sig, sr);
        assert!(f_hi.bands[5] > f_hi.bands[0] && f_hi.bands[5] > f_hi.bands[2]);
    }

    #[test]
    fn silence_decays_cleanly_to_zero() {
        let sr = 48_000;
        let mut a = SpectrumAnalyzer::default();
        let sig = sine_wave(120.0, sr, 1024, 0.5);
        let active = a.push_samples(&sig, sr);
        assert!(active.energy > 0.05);
        let mut last = active;
        for _ in 0..40 {
            last = a.decay_frame();
        }
        assert!(last.energy < 0.01 && !last.live);
    }
}
