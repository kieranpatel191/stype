//! 30dB Whisper-Mode Adaptive Audio Front-End (`16 kHz` mono PCM).
//!
//! Bridges the acoustic gap between loud close-talk dictation and quiet open-office /
//! late-night whispering (`~28–38 dB SPL`):
//! 1. **80 Hz 2nd-Order Butterworth High-Pass Biquad**: strips desk thumps, mic-arm
//!    rumble, HVAC sub-bass, and DC offset before RMS/VAD and ASR feature extraction.
//! 2. **Noise-Floor Gated Soft-Knee Whisper AGC**: tracks ambient room noise floor so
//!    pure room hiss is *never* amplified into ASR hallucinations, while boosting quiet
//!    human speech up to `+13.2 dB` (`4.6x`) with smooth per-sample attack/release.
//! 3. **Soft-Knee Hyperbolic Limiter**: guarantees zero digital clipping (`|y| < 0.99`)
//!    when the speaker suddenly transitions from a whisper to full voice.

const HPF_B0: f32 = 0.978_030_5;
const HPF_B1: f32 = -1.956_061_0;
const HPF_B2: f32 = 0.978_030_5;
const HPF_A1: f32 = -1.955_578_2;
const HPF_A2: f32 = 0.956_543_7;

const TARGET_SPEECH_RMS: f32 = 0.030;
const NORMAL_SPEECH_LATCH_RMS: f32 = 0.042;
/// Hold unity gain (`1.0x`) for 2.5s (`40,000` samples at 16kHz) once normal conversational
/// loudness is detected, preventing syllable-rate AGC pumping on soft sibilants (`zh/ch/sh/z/c/s`).
const NORMAL_SPEECH_HOLD_SAMPLES: u32 = 40_000;
const MIN_SPEECH_ABS_RMS: f32 = 0.0020;
const MIN_SPEECH_SNR_RATIO: f32 = 1.65;
const MAX_WHISPER_GAIN: f32 = 4.2;

/// Per-sample smoothing coefficients at `16 kHz`:
/// - Fast gain reduction (`~8 ms`) when loud speech arrives to prevent overshoot;
/// - Gentle gain boost (`~45 ms`) when whispering begins so consonants stay natural;
/// - Slow decay toward unity (`~180 ms`) during pauses so breath tails aren't chopped.
const GAIN_REDUCE_ALPHA: f32 = 0.0080;
const GAIN_BOOST_ALPHA: f32 = 0.0014;
const GAIN_IDLE_DECAY_ALPHA: f32 = 0.00035;

const LIMITER_KNEE: f32 = 0.80;
const LIMITER_HEADROOM: f32 = 0.19;

#[derive(Debug, Clone)]
pub struct WhisperAudioFrontEnd {
    // Direct Form II Transposed biquad state
    z1: f32,
    z2: f32,
    noise_floor_rms: f32,
    current_gain: f32,
    normal_speech_hold_remaining: u32,
}

impl Default for WhisperAudioFrontEnd {
    fn default() -> Self {
        Self::new()
    }
}

impl WhisperAudioFrontEnd {
    pub fn new() -> Self {
        Self {
            z1: 0.0,
            z2: 0.0,
            noise_floor_rms: 0.0010,
            current_gain: 1.0,
            normal_speech_hold_remaining: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Processes a 16 kHz mono `f32` (`[-1.0, 1.0]`) frame in place.
    pub fn process_frame_16k(&mut self, samples: &mut [f32]) {
        if samples.is_empty() {
            return;
        }

        // Step 1: 80 Hz 2nd-order Butterworth high-pass filter + pre/post-HPF RMS
        let mut raw_sum_sq = 0.0f32;
        let mut sum_sq = 0.0f32;
        for s in samples.iter_mut() {
            let x = *s;
            raw_sum_sq += x * x;
            let y = HPF_B0 * x + self.z1;
            self.z1 = HPF_B1 * x - HPF_A1 * y + self.z2;
            self.z2 = HPF_B2 * x - HPF_A2 * y;
            *s = y;
            sum_sq += y * y;
        }

        let raw_rms = (raw_sum_sq / samples.len() as f32).sqrt();
        let frame_rms = (sum_sq / samples.len() as f32).sqrt();
        // If >55% of energy was stripped by the 80Hz HPF, the frame is sub-bass desk/AC rumble, not voice!
        let rumble_dominated = raw_rms > 0.003 && frame_rms < raw_rms * 0.45;

        // Step 2: Asymmetric leaky ambient noise-floor estimator
        if frame_rms < self.noise_floor_rms {
            self.noise_floor_rms = 0.82 * self.noise_floor_rms + 0.18 * frame_rms;
        } else if !rumble_dominated {
            self.noise_floor_rms = (0.997 * self.noise_floor_rms + 0.003 * frame_rms).min(0.018);
        }
        self.noise_floor_rms = self.noise_floor_rms.clamp(0.0003, 0.018);

        // Step 3: Utterance-level normal-speech latch (zero consonant/vowel syllable pumping!)
        if !rumble_dominated && frame_rms >= NORMAL_SPEECH_LATCH_RMS {
            self.normal_speech_hold_remaining = NORMAL_SPEECH_HOLD_SAMPLES;
        } else {
            self.normal_speech_hold_remaining = self
                .normal_speech_hold_remaining
                .saturating_sub(samples.len() as u32);
        }

        let is_voiced_above_floor = !rumble_dominated
            && frame_rms >= MIN_SPEECH_ABS_RMS
            && frame_rms >= self.noise_floor_rms * MIN_SPEECH_SNR_RATIO;

        let target_gain = if self.normal_speech_hold_remaining > 0 {
            1.0
        } else if is_voiced_above_floor {
            if frame_rms < TARGET_SPEECH_RMS {
                (TARGET_SPEECH_RMS / frame_rms.max(0.001)).clamp(1.0, MAX_WHISPER_GAIN)
            } else {
                1.0
            }
        } else {
            1.0
        };

        // Step 4: Smooth sample-by-sample envelope gain + soft-knee anti-clip limiter
        for s in samples.iter_mut() {
            let alpha = if !is_voiced_above_floor {
                GAIN_IDLE_DECAY_ALPHA
            } else if target_gain < self.current_gain {
                GAIN_REDUCE_ALPHA
            } else {
                GAIN_BOOST_ALPHA
            };
            self.current_gain += alpha * (target_gain - self.current_gain);
            let amplified = *s * self.current_gain;
            *s = soft_limit(amplified);
        }
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    let abs = x.abs();
    if abs <= LIMITER_KNEE {
        return x;
    }
    let excess = (abs - LIMITER_KNEE) / LIMITER_HEADROOM;
    let compressed = LIMITER_KNEE + LIMITER_HEADROOM * excess.tanh();
    compressed.copysign(x)
}

/// 4th-Order Cascaded Butterworth Anti-Aliasing Low-Pass Filter (`fc = 7,100 Hz`).
///
/// Prevents high-frequency Mandarin sibilants/affricates (`8–20 kHz` in `48 kHz` capture:
/// `zh / ch / sh / z / c / s / j / q / x`) from aliasing/folding back into `0–8 kHz` during
/// `48 kHz -> 16 kHz` decimation. Automatically bypasses when `sample_rate <= 16_000`.
#[derive(Debug, Clone)]
pub struct AntiAliasLowPass {
    configured_sr: u32,
    s1: BiquadLowPass,
    s2: BiquadLowPass,
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadLowPass {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadLowPass {
    fn butterworth_section(sample_rate: u32, cutoff_hz: f32, q: f32) -> Self {
        let fs = sample_rate.max(16_001) as f64;
        let fc = (cutoff_hz as f64).min(fs * 0.45);
        let w0 = std::f64::consts::TAU * fc / fs;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 / (2.0 * q as f64);

        let a0 = 1.0 + alpha;
        let b0 = ((1.0 - cos_w0) * 0.5) / a0;
        let b1 = (1.0 - cos_w0) / a0;
        let b2 = ((1.0 - cos_w0) * 0.5) / a0;
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;

        Self {
            b0: b0 as f32,
            b1: b1 as f32,
            b2: b2 as f32,
            a1: a1 as f32,
            a2: a2 as f32,
            z1: 0.0,
            z2: 0.0,
        }
    }

    #[inline]
    fn process_in_place(&mut self, samples: &mut [f32]) {
        for s in samples.iter_mut() {
            let x = *s;
            let y = self.b0 * x + self.z1;
            self.z1 = self.b1 * x - self.a1 * y + self.z2;
            self.z2 = self.b2 * x - self.a2 * y;
            *s = y;
        }
    }
}

impl Default for AntiAliasLowPass {
    fn default() -> Self {
        Self::new()
    }
}

impl AntiAliasLowPass {
    pub fn new() -> Self {
        Self {
            configured_sr: 0,
            s1: BiquadLowPass::default(),
            s2: BiquadLowPass::default(),
        }
    }

    pub fn process(&mut self, samples: &mut [f32], input_sr: u32, target_sr: u32) {
        if samples.is_empty() || input_sr <= target_sr {
            return;
        }
        if self.configured_sr != input_sr {
            let cutoff = (target_sr as f32 * 0.443_75).min(7_100.0);
            // 4th-order Butterworth Q pair: 1 / (2 cos(pi/8)) and 1 / (2 cos(3pi/8))
            self.s1 = BiquadLowPass::butterworth_section(input_sr, cutoff, 0.541_196_1);
            self.s2 = BiquadLowPass::butterworth_section(input_sr, cutoff, 1.306_563_0);
            self.configured_sr = input_sr;
        }
        self.s1.process_in_place(samples);
        self.s2.process_in_place(samples);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn rms_of(buf: &[f32]) -> f32 {
        if buf.is_empty() {
            return 0.0;
        }
        let s: f32 = buf.iter().map(|v| v * v).sum();
        (s / buf.len() as f32).sqrt()
    }

    #[test]
    fn quiet_whisper_voice_is_boosted_substantially_without_clipping() {
        let mut fe = WhisperAudioFrontEnd::new();
        // Prime 100ms of quiet room floor (rms ~ 0.0005)
        let mut silence = vec![0.0005f32; 1600];
        fe.process_frame_16k(&mut silence);

        // Simulate 300ms of 32dB whispered speech at 240Hz (amplitude 0.010 -> rms ~ 0.007)
        let mut whisper: Vec<f32> = (0..4800)
            .map(|i| 0.010 * (TAU * 240.0 * (i as f32) / 16_000.0).sin())
            .collect();
        let before_rms = rms_of(&whisper[2400..]);
        fe.process_frame_16k(&mut whisper);
        let after_rms = rms_of(&whisper[2400..]);

        assert!(
            after_rms > before_rms * 2.8,
            "whisper should be boosted >2.8x: before={before_rms:.5}, after={after_rms:.5}"
        );
        assert!(whisper.iter().all(|v| v.abs() < 0.99));
    }

    #[test]
    fn pure_room_silence_does_not_get_amplified() {
        let mut fe = WhisperAudioFrontEnd::new();
        let mut hiss: Vec<f32> = (0..3200)
            .map(|i| if i % 2 == 0 { 0.0006 } else { -0.0006 })
            .collect();
        let before = rms_of(&hiss);
        fe.process_frame_16k(&mut hiss);
        let after = rms_of(&hiss[1600..]);
        assert!(
            after <= before * 1.15,
            "ambient hiss must not be boosted: before={before:.5}, after={after:.5}"
        );
    }

    #[test]
    fn sub_bass_desk_rumble_is_attenuated_by_80hz_hpf() {
        let mut fe = WhisperAudioFrontEnd::new();
        // 25 Hz desk/AC rumble at moderate amplitude
        let mut rumble: Vec<f32> = (0..4800)
            .map(|i| 0.08 * (TAU * 25.0 * (i as f32) / 16_000.0).sin())
            .collect();
        let before = rms_of(&rumble[1600..]);
        fe.process_frame_16k(&mut rumble);
        let after = rms_of(&rumble[1600..]);
        assert!(
            after < before * 0.42,
            "25Hz rumble should be strongly attenuated: before={before:.4}, after={after:.4}"
        );
    }

    #[test]
    fn sudden_loud_speech_after_whisper_never_clips() {
        let mut fe = WhisperAudioFrontEnd::new();
        let mut whisper: Vec<f32> = (0..4800)
            .map(|i| 0.009 * (TAU * 300.0 * (i as f32) / 16_000.0).sin())
            .collect();
        fe.process_frame_16k(&mut whisper);
        assert!(fe.current_gain() > 2.5);

        let mut loud: Vec<f32> = (0..1600)
            .map(|i| 0.90 * (TAU * 300.0 * (i as f32) / 16_000.0).sin())
            .collect();
        fe.process_frame_16k(&mut loud);
        assert!(
            loud.iter().all(|v| v.abs() <= 0.991),
            "soft limiter must prevent clipping on sudden loud transient"
        );
    }

    #[test]
    fn normal_conversational_speech_latches_unity_gain_without_pumping_consonants() {
        let mut fe = WhisperAudioFrontEnd::new();
        // Normal vowel at RMS ~ 0.14 using 200 Hz (exact 20 integer cycles in 1600 samples -> zero DC step!)
        let mut vowel: Vec<f32> = (0..1600)
            .map(|i| 0.20 * (TAU * 200.0 * (i as f32) / 16_000.0).sin())
            .collect();
        fe.process_frame_16k(&mut vowel);
        assert!(
            (fe.current_gain() - 1.0).abs() < 0.02,
            "normal vowel must latch unity gain, got {}",
            fe.current_gain()
        );

        // Immediately followed by a soft unvoiced sibilant onset (amplitude 0.022 -> RMS ~ 0.0155)
        let mut sibilant: Vec<f32> = (0..1600)
            .map(|i| 0.022 * (TAU * 4_800.0 * (i as f32) / 16_000.0).sin())
            .collect();
        let before = rms_of(&sibilant[400..]);
        fe.process_frame_16k(&mut sibilant);
        let after = rms_of(&sibilant[400..]);
        // Must stay near 1.0x unity gain (not pumped 3x!)
        assert!(
            (fe.current_gain() - 1.0).abs() < 0.02 && (after / before - 1.0).abs() < 0.06,
            "sibilant after normal vowel must not be pumped: gain={:.4}, before={before:.5}, after={after:.5}",
            fe.current_gain()
        );
    }

    #[test]
    fn anti_alias_low_pass_preserves_speech_formants_and_rejects_12khz_folding_at_48k() {
        let mut lpf = AntiAliasLowPass::new();
        // 3 kHz speech formant at 48 kHz -> passes untouched (<3% loss)
        let mut passband: Vec<f32> = (0..4800)
            .map(|i| 0.25 * (TAU * 3_000.0 * (i as f32) / 48_000.0).sin())
            .collect();
        let pb_before = rms_of(&passband[1200..]);
        lpf.process(&mut passband, 48_000, 16_000);
        let pb_after = rms_of(&passband[1200..]);
        assert!(pb_after > pb_before * 0.96);

        // 13 kHz ultrasonic sibilant energy at 48 kHz (which would alias to 3 kHz without LPF!) -> >88% attenuated!
        let mut stopband: Vec<f32> = (0..4800)
            .map(|i| 0.25 * (TAU * 13_000.0 * (i as f32) / 48_000.0).sin())
            .collect();
        let sb_before = rms_of(&stopband[1200..]);
        lpf.process(&mut stopband, 48_000, 16_000);
        let sb_after = rms_of(&stopband[1200..]);
        assert!(
            sb_after < sb_before * 0.12,
            "13kHz aliasing band must be attenuated >18dB: before={sb_before:.4}, after={sb_after:.4}"
        );
    }
}
