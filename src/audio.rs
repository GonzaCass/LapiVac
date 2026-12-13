//! Native audio synthesis (Demo), WAV waveform extraction, peak boosting, and playback via rodio.

use std::io::Cursor;

/// Synthesize a clean 16-bit PCM mono WAV tone for Demo mode (zero copyrighted audio).
pub fn synth_demo_wav(index: usize, duration_secs: f32) -> Vec<u8> {
    let rate = 16000u32;
    let total = (rate as f32 * duration_secs) as usize;
    let freq = 440.0 + (index % 18) as f32 * 24.0;
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).expect("wav writer");
        for i in 0..total {
            let t = i as f32 / rate as f32;
            let env = ((i as f32 / 240.0).min(1.0)).min(((total - i) as f32 / 240.0).min(1.0));
            let mod_env = 0.65 + 0.35 * (t * 14.0).sin().abs();
            let sample = (7500.0 * env * mod_env * (2.0 * std::f32::consts::PI * freq * t).sin()) as i16;
            let _ = writer.write_sample(sample);
        }
        let _ = writer.finalize();
    }
    cursor.into_inner()
}

/// Extract normalized amplitude bars (0.08..=1.0) and duration in seconds from WAV bytes.
pub fn extract_waveform(data: &[u8], bars: usize) -> (Vec<f32>, f32, u32) {
    let Ok(mut reader) = hound::WavReader::new(Cursor::new(data)) else {
        return (vec![0.12; bars], 0.0, 0);
    };
    let spec = reader.spec();
    let samples: Vec<i16> = reader.samples::<i16>().filter_map(Result::ok).collect();
    if samples.is_empty() || spec.sample_rate == 0 {
        return (vec![0.10; bars], 0.0, spec.sample_rate);
    }
    let duration = samples.len() as f32 / (spec.sample_rate as f32 * spec.channels.max(1) as f32);
    let peak_max = samples
        .iter()
        .map(|s| s.unsigned_abs() as f32)
        .fold(1.0f32, f32::max);
    let step = (samples.len() / bars).max(1);
    let mut peaks = Vec::with_capacity(bars);
    for i in 0..bars {
        let start = i * step;
        let end = (start + step).min(samples.len());
        if start >= samples.len() {
            peaks.push(0.08);
            continue;
        }
        let local = samples[start..end]
            .iter()
            .map(|s| s.unsigned_abs() as f32)
            .fold(0.0f32, f32::max);
        peaks.push((local / peak_max).powf(0.85).clamp(0.08, 1.0));
    }
    (peaks, duration, spec.sample_rate)
}

/// Play raw audio bytes asynchronously on the default PC output device.
pub fn play_bytes_nonblocking(data: Vec<u8>) {
    std::thread::spawn(move || {
        let Ok((_stream, handle)) = rodio::OutputStream::try_default() else {
            return;
        };
        let Ok(sink) = rodio::Sink::try_new(&handle) else {
            return;
        };
        if let Ok(source) = rodio::Decoder::new(Cursor::new(data)) {
            sink.append(source);
            sink.sleep_until_end();
        }
    });
}
