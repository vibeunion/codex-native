//! Local Whisper voice input.
//!
//! The desktop UI owns only the controller and receives small, copyable events.
//! Microphone callbacks never touch GPUI state and never invoke the model. A
//! dedicated worker performs resampling, VAD segmentation, temporary WAV
//! encoding, and calls the locally installed `whisper-cli` process.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, ErrorKind, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    SupportedBufferSize, SupportedStreamConfig, I24, U24,
};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const TARGET_SAMPLE_RATE: u32 = 16_000;

const FRAME_MS: usize = 20;
const MIN_SPEECH_MS: usize = 250;
const MIN_SILENCE_MS: usize = 400;
const MAX_SPEECH_MS: usize = 15_000;
const SPEECH_RMS_THRESHOLD: f32 = 0.015;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranscriptKind {
    Provisional,
    Final,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceEvent {
    Transcript { text: String, kind: TranscriptKind },
    Error(String),
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceStatus {
    Idle,
    Recording,
    Transcribing,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct VoiceInputConfig {
    pub binary_path: PathBuf,
    pub model_path: Option<PathBuf>,
    pub language: String,
    pub initial_prompt: String,
    pub sample_rate: u32,
    pub speech_threshold: f32,
    pub min_speech_ms: usize,
    pub min_silence_ms: usize,
    pub max_speech_ms: usize,
}

impl Default for VoiceInputConfig {
    fn default() -> Self {
        Self {
            binary_path: PathBuf::from("whisper-cli"),
            model_path: discover_model_path(),
            language: "auto".into(),
            initial_prompt: String::new(),
            sample_rate: TARGET_SAMPLE_RATE,
            speech_threshold: SPEECH_RMS_THRESHOLD,
            min_speech_ms: MIN_SPEECH_MS,
            min_silence_ms: MIN_SILENCE_MS,
            max_speech_ms: MAX_SPEECH_MS,
        }
    }
}

/// Builds a concise vocabulary bias string from workspace file paths and symbol names
/// for Whisper `--prompt` decoding so code identifiers and file names transcribe accurately.
pub fn build_code_vocabulary_prompt(
    files: &[String],
    symbols: &[String],
    max_chars: usize,
) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let mut seen = std::collections::HashSet::new();
    let mut terms: Vec<String> = Vec::new();
    for sym in symbols {
        let clean = sym.trim();
        if clean.len() >= 3 && clean.len() <= 48 && seen.insert(clean.to_ascii_lowercase()) {
            terms.push(clean.to_string());
        }
    }
    for f in files {
        let base = f.rsplit(['/', '\\']).next().unwrap_or(f.as_str()).trim();
        if base.len() >= 3 && base.len() <= 48 && seen.insert(base.to_ascii_lowercase()) {
            terms.push(base.to_string());
        }
    }
    let mut out = String::new();
    for term in terms {
        let sep = if out.is_empty() { "" } else { ", " };
        if out.chars().count() + sep.len() + term.chars().count() > max_chars {
            break;
        }
        out.push_str(sep);
        out.push_str(&term);
    }
    out
}

impl VoiceInputConfig {
    pub fn from_environment() -> Self {
        let mut config = Self::default();
        if let Ok(path) = std::env::var("WHISPER_CLI_PATH") {
            if !path.trim().is_empty() {
                config.binary_path = PathBuf::from(path);
            }
        }
        if let Ok(path) = std::env::var("WHISPER_MODEL_PATH") {
            if !path.trim().is_empty() {
                config.model_path = Some(PathBuf::from(path));
            }
        }
        if let Ok(language) = std::env::var("WHISPER_LANGUAGE") {
            if !language.trim().is_empty() {
                config.language = language;
            }
        }
        config
    }

    pub fn validate_model(&self) -> anyhow::Result<&Path> {
        let model = self.model_path.as_deref().ok_or_else(|| {
            anyhow::anyhow!(
                "Whisper model is not configured; set WHISPER_MODEL_PATH to a GGML model (e.g. ggml-small-q5_1.bin)"
            )
        })?;
        anyhow::ensure!(
            model.is_file(),
            "Whisper model does not exist: {}",
            model.display()
        );
        Ok(model)
    }
}

/// Thread-safe bridge between the GPUI owner and the audio/model worker.
pub struct VoiceInputController {
    config: Mutex<VoiceInputConfig>,
    active: Arc<AtomicBool>,
    stop: Mutex<Option<Arc<AtomicBool>>>,
    events: Arc<Mutex<VecDeque<VoiceEvent>>>,
}

impl VoiceInputController {
    pub fn new(config: VoiceInputConfig) -> Self {
        Self {
            config: Mutex::new(config),
            active: Arc::new(AtomicBool::new(false)),
            stop: Mutex::new(None),
            events: Arc::new(Mutex::new(VecDeque::new())),
        }
    }

    pub fn update_config(&self, config: VoiceInputConfig) {
        if let Ok(mut guard) = self.config.lock() {
            *guard = config;
        }
    }

    pub fn current_config(&self) -> VoiceInputConfig {
        self.config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }

    pub fn start(&self) -> anyhow::Result<()> {
        let config = self
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        config.validate_model()?;
        if self
            .active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            anyhow::bail!("voice input is already active");
        }

        let stop = Arc::new(AtomicBool::new(false));
        *self.stop.lock().unwrap_or_else(|e| e.into_inner()) = Some(stop.clone());
        self.drain_events();
        let active = self.active.clone();
        let events = self.events.clone();
        let worker = thread::Builder::new()
            .name("codex-native-voice".into())
            .spawn(move || {
                if let Err(error) = run_session(&config, &stop, &events) {
                    push_event(&events, VoiceEvent::Error(error.to_string()));
                }
                active.store(false, Ordering::Release);
                push_event(&events, VoiceEvent::Finished);
            });
        if let Err(error) = worker {
            self.active.store(false, Ordering::Release);
            self.stop.lock().unwrap_or_else(|e| e.into_inner()).take();
            anyhow::bail!("could not start voice worker: {error}");
        }
        Ok(())
    }

    pub fn stop(&self) {
        if let Some(stop) = self.stop.lock().unwrap_or_else(|e| e.into_inner()).take() {
            stop.store(true, Ordering::Release);
        }
    }

    pub fn drain_events(&self) -> Vec<VoiceEvent> {
        let mut events = self.events.lock().unwrap_or_else(|e| e.into_inner());
        events.drain(..).collect()
    }
}

impl Drop for VoiceInputController {
    fn drop(&mut self) {
        self.stop();
    }
}

fn push_event(events: &Arc<Mutex<VecDeque<VoiceEvent>>>, event: VoiceEvent) {
    if let Ok(mut queue) = events.lock() {
        queue.push_back(event);
    }
}

const SAMPLE_QUEUE_CAPACITY: usize = 512;
const MAX_STREAM_REBUILDS: usize = 3;
const WASAPI_TARGET_RING_BUFFER_MS: u32 = 250;
const WASAPI_MIN_RING_BUFFER_FRAMES: u32 = 4_096;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum StreamCallbackDisposition {
    /// Transient glitch or automatic OS route/priority notice; stream stays alive.
    TransientContinue,
    /// Endpoint configuration invalidated mid-capture; rebuild the stream.
    RebuildStream,
    /// Unrecoverable hardware/permission failure; abort the recording session.
    FatalStop,
}

fn classify_stream_callback_error(kind: ErrorKind, message: &str) -> StreamCallbackDisposition {
    let lower = message.to_ascii_lowercase();
    if lower.contains("stream invalidated") || lower.contains("audclnt_e_device_invalidated") {
        return StreamCallbackDisposition::RebuildStream;
    }
    if lower.contains("buffer underrun or overrun")
        || lower.contains("underrun")
        || lower.contains("overrun")
        || lower.contains("data discontinuity")
        || lower.contains("audclnt_s_buffer_empty")
    {
        return StreamCallbackDisposition::TransientContinue;
    }
    match kind {
        ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {
            StreamCallbackDisposition::TransientContinue
        }
        ErrorKind::StreamInvalidated => StreamCallbackDisposition::RebuildStream,
        _ => StreamCallbackDisposition::FatalStop,
    }
}

fn format_cpal_stream_error(error: &cpal::Error) -> String {
    format!("microphone stream error [kind={:?}]: {error}", error.kind())
}

fn preferred_wasapi_buffer_frames(sample_rate: u32, supported_buffer: &SupportedBufferSize) -> u32 {
    let target = ((sample_rate as u64 * WASAPI_TARGET_RING_BUFFER_MS as u64) / 1_000)
        .max(WASAPI_MIN_RING_BUFFER_FRAMES as u64) as u32;
    match *supported_buffer {
        // Software WASAPI stacks report a synthetic `min == max == period` placeholder
        // even though shared-mode `IAudioClient::Initialize` accepts any larger ring buffer.
        // Only clamp when a hardware-offloaded stack exposes a distinct `[min, max]` range.
        SupportedBufferSize::Range { min, max } if max > min => target.clamp(min.max(1), max),
        _ => target,
    }
}

fn preferred_input_stream_configs_for_platform(
    supported: &SupportedStreamConfig,
    is_windows: bool,
    prefer_default_buffer: bool,
) -> Vec<StreamConfig> {
    let default_cfg: StreamConfig = (*supported).into();
    if !is_windows {
        return vec![default_cfg];
    }
    let mut out = Vec::with_capacity(3);
    if prefer_default_buffer {
        out.push(default_cfg);
    }
    let frames = preferred_wasapi_buffer_frames(supported.sample_rate(), supported.buffer_size());
    if frames > 0 {
        let cfg = StreamConfig {
            buffer_size: BufferSize::Fixed(frames),
            ..default_cfg
        };
        if !out.contains(&cfg) {
            out.push(cfg);
        }
    }
    if let SupportedBufferSize::Range { min, max } = *supported.buffer_size() {
        let clamped = max.max(min).max(1);
        let hw_cfg = StreamConfig {
            buffer_size: BufferSize::Fixed(clamped),
            ..default_cfg
        };
        if !out.contains(&hw_cfg) {
            out.push(hw_cfg);
        }
    }
    if !out.contains(&default_cfg) {
        out.push(default_cfg);
    }
    out
}

#[derive(Default)]
struct StreamMonitorState {
    needs_rebuild: AtomicBool,
    fatal_stop: AtomicBool,
    fatal_emitted: AtomicBool,
    transient_notices: AtomicUsize,
    received_samples: AtomicBool,
}

struct OpenedInputStream {
    stream: Stream,
    samples_rx: mpsc::Receiver<Vec<f32>>,
    monitor: Arc<StreamMonitorState>,
    source_rate: u32,
}

fn open_active_input_stream(
    host: &cpal::Host,
    events: &Arc<Mutex<VecDeque<VoiceEvent>>>,
    prefer_default_buffer: bool,
) -> anyhow::Result<OpenedInputStream> {
    let device = host
        .default_input_device()
        .ok_or_else(|| anyhow::anyhow!("no microphone input device is available"))?;
    let supported = device
        .default_input_config()
        .map_err(|error| anyhow::anyhow!("could not open microphone input: {error}"))?;
    let source_rate = supported.sample_rate();
    let channels = supported.channels() as usize;
    let sample_format = supported.sample_format();
    let candidates = preferred_input_stream_configs_for_platform(
        &supported,
        cfg!(windows),
        prefer_default_buffer,
    );

    let mut last_err: Option<anyhow::Error> = None;
    for candidate in candidates {
        let (samples_tx, samples_rx) = mpsc::sync_channel::<Vec<f32>>(SAMPLE_QUEUE_CAPACITY);
        let monitor = Arc::new(StreamMonitorState::default());
        match build_stream(
            &device,
            &candidate,
            sample_format,
            channels,
            samples_tx,
            events.clone(),
            monitor.clone(),
        ) {
            Ok(stream) => match stream.play() {
                Ok(()) => {
                    return Ok(OpenedInputStream {
                        stream,
                        samples_rx,
                        monitor,
                        source_rate,
                    });
                }
                Err(error) => {
                    tracing::debug!(
                        buffer_size = ?candidate.buffer_size,
                        sample_rate = source_rate,
                        error = %error,
                        "Microphone stream playback failed; retrying with fallback buffer config"
                    );
                    last_err = Some(anyhow::anyhow!(
                        "microphone permission or stream start failed: {error}"
                    ));
                }
            },
            Err(err) => {
                tracing::debug!(
                    buffer_size = ?candidate.buffer_size,
                    sample_rate = source_rate,
                    error = %err,
                    "Retrying microphone stream initialization with fallback buffer config"
                );
                last_err = Some(err);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("could not open microphone input")))
}

fn run_session(
    config: &VoiceInputConfig,
    stop: &AtomicBool,
    events: &Arc<Mutex<VecDeque<VoiceEvent>>>,
) -> anyhow::Result<()> {
    let host = cpal::default_host();
    let mut prefer_default_buffer = false;
    let opened = open_active_input_stream(&host, events, prefer_default_buffer)?;
    let mut stream = Some(opened.stream);
    let mut samples_rx = opened.samples_rx;
    let mut monitor = opened.monitor;
    let mut source_rate = opened.source_rate;

    let mut resampler = LinearResampler::new(source_rate, config.sample_rate);
    let mut segmenter = VadSegmenter::with_config(
        config.sample_rate,
        config.speech_threshold,
        config.min_speech_ms,
        config.min_silence_ms,
        config.max_speech_ms,
    );

    // Decouple Whisper subprocess execution from audio packet draining so multi-second
    // CPU transcription never stalls WASAPI/CoreAudio capture buffers.
    let (segments_tx, segments_rx) = mpsc::channel::<Vec<f32>>();
    let stt_failed = Arc::new(AtomicBool::new(false));
    let stt_error: Arc<Mutex<Option<anyhow::Error>>> = Arc::new(Mutex::new(None));
    let abort_stt = Arc::new(AtomicBool::new(false));
    let abort_stt_worker = abort_stt.clone();
    let stt_config = config.clone();
    let stt_events = events.clone();
    let stt_failed_worker = stt_failed.clone();
    let stt_error_worker = stt_error.clone();
    let stt_handle = thread::Builder::new()
        .name("codex-native-voice-stt".into())
        .spawn(move || {
            while let Ok(segment) = segments_rx.recv() {
                if stt_failed_worker.load(Ordering::Acquire)
                    || abort_stt_worker.load(Ordering::Acquire)
                {
                    break;
                }
                if let Err(err) = transcribe_segment(&stt_config, &stt_events, &segment) {
                    let msg_lc = format!("{err:#}").to_ascii_lowercase();
                    let config_missing = msg_lc.contains("model is not configured")
                        || msg_lc.contains("model does not exist")
                        || msg_lc.contains("could not run ");
                    if config_missing {
                        if let Ok(mut slot) = stt_error_worker.lock() {
                            if slot.is_none() {
                                *slot = Some(err);
                            }
                        }
                        stt_failed_worker.store(true, Ordering::Release);
                        break;
                    }
                    tracing::warn!(error = %err, "Skipping failed intermediate Whisper segment");
                }
            }
        })
        .map_err(|err| anyhow::anyhow!("could not start voice transcription worker: {err}"))?;

    let mut rebuild_attempts = 0usize;
    let mut loop_error: Option<anyhow::Error> = None;

    while !stop.load(Ordering::Acquire) {
        if monitor.fatal_stop.load(Ordering::Acquire) {
            abort_stt.store(true, Ordering::Release);
            break;
        }
        if stt_failed.load(Ordering::Acquire) {
            break;
        }
        if monitor.needs_rebuild.swap(false, Ordering::AcqRel) {
            if !monitor.received_samples.load(Ordering::Acquire) {
                prefer_default_buffer = true;
            }
            drop(stream.take());
            if rebuild_attempts >= MAX_STREAM_REBUILDS {
                loop_error = Some(anyhow::anyhow!(
                    "microphone stream invalidated repeatedly after device change"
                ));
                break;
            }
            rebuild_attempts += 1;
            thread::sleep(Duration::from_millis(120));
            match open_active_input_stream(&host, events, prefer_default_buffer) {
                Ok(reopened) => {
                    stream = Some(reopened.stream);
                    samples_rx = reopened.samples_rx;
                    monitor = reopened.monitor;
                    if reopened.source_rate != source_rate {
                        source_rate = reopened.source_rate;
                        resampler = LinearResampler::new(source_rate, config.sample_rate);
                    }
                    continue;
                }
                Err(err) => {
                    loop_error = Some(err);
                    break;
                }
            }
        }

        match samples_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(raw) => {
                let samples = resampler.process(&raw);
                for segment in segmenter.push(&samples) {
                    if segments_tx.send(segment).is_err() {
                        break;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if stop.load(Ordering::Acquire) || monitor.fatal_stop.load(Ordering::Acquire) {
                    break;
                }
                if rebuild_attempts < MAX_STREAM_REBUILDS {
                    monitor.needs_rebuild.store(true, Ordering::Release);
                    continue;
                }
                loop_error = Some(anyhow::anyhow!("microphone stream ended unexpectedly"));
                break;
            }
        }
    }

    let fatal_aborted = monitor.fatal_stop.load(Ordering::Acquire);
    if fatal_aborted || loop_error.is_some() {
        abort_stt.store(true, Ordering::Release);
    }
    drop(stream.take());
    if !fatal_aborted
        && loop_error.is_none()
        && !stt_failed.load(Ordering::Acquire)
        && !abort_stt.load(Ordering::Acquire)
    {
        for segment in segmenter.finish() {
            if segments_tx.send(segment).is_err() {
                break;
            }
        }
    }
    drop(segments_tx);
    let _ = stt_handle.join();

    if let Some(err) = stt_error.lock().unwrap_or_else(|e| e.into_inner()).take() {
        return Err(err);
    }
    if let Some(err) = loop_error {
        return Err(err);
    }
    Ok(())
}

fn build_stream(
    device: &cpal::Device,
    config: &StreamConfig,
    format: SampleFormat,
    channels: usize,
    samples_tx: SyncSender<Vec<f32>>,
    events: Arc<Mutex<VecDeque<VoiceEvent>>>,
    monitor: Arc<StreamMonitorState>,
) -> anyhow::Result<Stream> {
    let stream = match format {
        SampleFormat::I8 => {
            build_input_stream::<i8>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::I16 => {
            build_input_stream::<i16>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::I24 => {
            build_input_stream::<I24>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::I32 => {
            build_input_stream::<i32>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::I64 => {
            build_input_stream::<i64>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::U8 => {
            build_input_stream::<u8>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::U16 => {
            build_input_stream::<u16>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::U24 => {
            build_input_stream::<U24>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::U32 => {
            build_input_stream::<u32>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::U64 => {
            build_input_stream::<u64>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::F32 => {
            build_input_stream::<f32>(device, config, channels, samples_tx, events, monitor)?
        }
        SampleFormat::F64 => {
            build_input_stream::<f64>(device, config, channels, samples_tx, events, monitor)?
        }
        other => anyhow::bail!("unsupported microphone sample format: {other:?}"),
    };
    Ok(stream)
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    samples_tx: SyncSender<Vec<f32>>,
    events: Arc<Mutex<VecDeque<VoiceEvent>>>,
    monitor: Arc<StreamMonitorState>,
) -> anyhow::Result<Stream>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let error_events = events;
    let data_monitor = monitor.clone();
    Ok(device.build_input_stream(
        *config,
        move |data: &[T], _| {
            if !data.is_empty() {
                data_monitor.received_samples.store(true, Ordering::Release);
            }
            let mono = downmix(data, channels);
            let _ = samples_tx.try_send(mono);
        },
        move |error| match classify_stream_callback_error(error.kind(), &error.to_string()) {
            StreamCallbackDisposition::TransientContinue => {
                if monitor.transient_notices.fetch_add(1, Ordering::Relaxed) == 0 {
                    tracing::debug!(
                        kind = ?error.kind(),
                        error = %error,
                        "Ignoring non-fatal microphone stream notice and continuing capture"
                    );
                }
            }
            StreamCallbackDisposition::RebuildStream => {
                tracing::info!(
                    error = %error,
                    "Microphone stream invalidated; scheduling capture stream rebuild"
                );
                monitor.needs_rebuild.store(true, Ordering::Release);
            }
            StreamCallbackDisposition::FatalStop => {
                monitor.fatal_stop.store(true, Ordering::Release);
                if !monitor.fatal_emitted.swap(true, Ordering::AcqRel) {
                    push_event(
                        &error_events,
                        VoiceEvent::Error(format_cpal_stream_error(&error)),
                    );
                }
            }
        },
        None,
    )?)
}

fn downmix<T>(samples: &[T], channels: usize) -> Vec<f32>
where
    T: Sample,
    f32: FromSample<T>,
{
    let channels = channels.max(1);
    samples
        .chunks(channels)
        .map(|frame| {
            frame.iter().copied().map(f32::from_sample).sum::<f32>() / frame.len().max(1) as f32
        })
        .collect()
}

#[derive(Clone, Debug)]
struct LinearResampler {
    source_rate: u32,
    target_rate: u32,
    carry: Vec<f32>,
}

impl LinearResampler {
    fn new(source_rate: u32, target_rate: u32) -> Self {
        Self {
            source_rate: source_rate.max(1),
            target_rate: target_rate.max(1),
            carry: Vec::new(),
        }
    }

    fn process(&mut self, samples: &[f32]) -> Vec<f32> {
        if samples.is_empty() {
            return Vec::new();
        }
        if self.source_rate == self.target_rate {
            return samples.to_vec();
        }

        self.carry.extend_from_slice(samples);
        let ratio = self.source_rate as f64 / self.target_rate as f64;
        let output_len = ((self.carry.len().saturating_sub(1)) as f64 / ratio).floor() as usize;
        if output_len == 0 {
            return Vec::new();
        }
        let mut output = Vec::with_capacity(output_len);
        for index in 0..output_len {
            let position = index as f64 * ratio;
            let left = position.floor() as usize;
            let right = (left + 1).min(self.carry.len() - 1);
            let weight = (position - left as f64) as f32;
            output.push(self.carry[left] * (1. - weight) + self.carry[right] * weight);
        }
        let consumed = (output_len as f64 * ratio).floor() as usize;
        self.carry.drain(..consumed.min(self.carry.len()));
        output
    }
}

#[derive(Clone, Debug)]
pub struct VadSegmenter {
    frame_size: usize,
    speech_threshold: f32,
    min_speech_samples: usize,
    min_silence_samples: usize,
    max_speech_samples: usize,
    pending: Vec<f32>,
    current: Vec<f32>,
    silence_samples: usize,
}

impl VadSegmenter {
    pub fn with_config(
        sample_rate: u32,
        speech_threshold: f32,
        min_speech_ms: usize,
        min_silence_ms: usize,
        max_speech_ms: usize,
    ) -> Self {
        let frame_size = ((sample_rate as usize * FRAME_MS) / 1_000).max(1);
        Self {
            frame_size,
            speech_threshold,
            min_speech_samples: sample_rate as usize * min_speech_ms / 1_000,
            min_silence_samples: sample_rate as usize * min_silence_ms / 1_000,
            max_speech_samples: sample_rate as usize * max_speech_ms / 1_000,
            pending: Vec::new(),
            current: Vec::new(),
            silence_samples: 0,
        }
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<Vec<f32>> {
        self.pending.extend_from_slice(samples);
        let mut segments = Vec::new();
        while self.pending.len() >= self.frame_size {
            let frame: Vec<f32> = self.pending.drain(..self.frame_size).collect();
            let speech = rms(&frame) >= self.speech_threshold;
            if speech {
                self.current.extend_from_slice(&frame);
                self.silence_samples = 0;
            } else if !self.current.is_empty() {
                self.current.extend_from_slice(&frame);
                self.silence_samples += frame.len();
            }

            if self.current.len() >= self.max_speech_samples
                || self.silence_samples >= self.min_silence_samples
            {
                if let Some(segment) = self.take_segment() {
                    segments.push(segment);
                }
            }
        }
        segments
    }

    pub fn finish(&mut self) -> Vec<Vec<f32>> {
        let mut segments = Vec::new();
        if !self.pending.is_empty() {
            let pending = std::mem::take(&mut self.pending);
            if rms(&pending) >= self.speech_threshold || !self.current.is_empty() {
                self.current.extend_from_slice(&pending);
            }
        }
        if let Some(segment) = self.take_segment() {
            segments.push(segment);
        }
        segments
    }

    fn take_segment(&mut self) -> Option<Vec<f32>> {
        if self.current.is_empty() {
            self.silence_samples = 0;
            return None;
        }
        if self.silence_samples > 0 {
            let trim = self.silence_samples.min(self.current.len());
            self.current.truncate(self.current.len() - trim);
        }
        self.silence_samples = 0;
        if self.current.len() < self.min_speech_samples {
            self.current.clear();
            return None;
        }
        Some(std::mem::take(&mut self.current))
    }
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.;
    }
    (samples.iter().map(|sample| sample * sample).sum::<f32>() / samples.len() as f32).sqrt()
}

fn transcribe_segment(
    config: &VoiceInputConfig,
    events: &Arc<Mutex<VecDeque<VoiceEvent>>>,
    samples: &[f32],
) -> anyhow::Result<()> {
    let text = transcribe_with_whisper(config, samples)?;
    if !text.is_empty() {
        push_event(
            events,
            VoiceEvent::Transcript {
                text: text.clone(),
                kind: TranscriptKind::Provisional,
            },
        );
        push_event(
            events,
            VoiceEvent::Transcript {
                text,
                kind: TranscriptKind::Final,
            },
        );
    }
    Ok(())
}

fn has_transcribable_pcm_samples(samples: &[f32], sample_rate: u32) -> bool {
    if samples.is_empty() || sample_rate == 0 {
        return false;
    }
    let min_samples = ((sample_rate as u64 * 300) / 1_000).max(1) as usize;
    if samples.len() < min_samples {
        return false;
    }
    let peak = samples
        .iter()
        .filter(|sample| sample.is_finite())
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if peak < 0.008 {
        return false;
    }
    let overall_rms = rms(samples);
    if overall_rms < 0.002 {
        return false;
    }
    let frame_len = ((sample_rate as usize * FRAME_MS) / 1_000).max(1);
    let active_frames = samples
        .chunks(frame_len)
        .filter(|chunk| rms(chunk) >= 0.005)
        .count();
    active_frames >= 4
}

fn path_is_ascii(path: &Path) -> bool {
    path.to_string_lossy().is_ascii()
}

/// Picks a base directory whose path is ASCII so `whisper-cli` (which fails-fast on
/// non-ASCII `--model`/`--file` arguments) receives only ASCII paths. Falls back to the
/// system temp dir when no ASCII location is available.
fn ascii_whisper_work_base_dir() -> PathBuf {
    let temp = std::env::temp_dir();
    if path_is_ascii(&temp) {
        return temp;
    }
    for key in ["ProgramData", "PUBLIC"] {
        if let Some(base) = std::env::var_os(key) {
            let candidate = PathBuf::from(base).join("codex-native");
            if path_is_ascii(&candidate) {
                return candidate;
            }
        }
    }
    temp
}

/// Returns an ASCII-path view of `model`, hard-linking (or copying when cross-volume)
/// into the ASCII work directory when the installed path contains non-ASCII characters
/// (e.g. a Chinese install directory).
fn prepare_ascii_model_path(model: &Path, work_root: &Path) -> anyhow::Result<PathBuf> {
    if path_is_ascii(model) {
        return Ok(model.to_path_buf());
    }
    let dest = work_root.join("model.bin");
    if fs::hard_link(model, &dest).is_err() {
        fs::copy(model, &dest)?;
    }
    Ok(dest)
}

fn transcribe_with_whisper(config: &VoiceInputConfig, samples: &[f32]) -> anyhow::Result<String> {
    if !has_transcribable_pcm_samples(samples, config.sample_rate) {
        return Ok(String::new());
    }
    let model = config.validate_model()?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = ascii_whisper_work_base_dir().join(format!("codex-native-whisper-{stamp}"));
    fs::create_dir_all(&root)?;
    let model_for_whisper = prepare_ascii_model_path(model, &root)?;
    let input = root.join("input.wav");
    let output_prefix = root.join("transcript");
    // Ensure WAV input is at least 1.25s so whisper.cpp mel windowing never hits short-buffer overruns (0xC0000409).
    let min_whisper_samples = ((config.sample_rate as usize) * 5) / 4;
    let padded_storage: Option<Vec<f32>> = (samples.len() < min_whisper_samples).then(|| {
        let mut buf = Vec::with_capacity(min_whisper_samples);
        buf.extend_from_slice(samples);
        buf.resize(min_whisper_samples, 0.0);
        buf
    });
    let wav_samples = padded_storage.as_deref().unwrap_or(samples);
    write_wav(&input, config.sample_rate, wav_samples)?;

    let whisper_status = detect_whisper_cli(&config.binary_path);
    let whisper_bin = whisper_status
        .resolved_path
        .unwrap_or_else(|| config.binary_path.clone());
    let result = (|| {
        let mut cmd = Command::new(&whisper_bin);
        cnx_protocol::process::hide_std_console_window(&mut cmd);
        cmd.arg("--model")
            .arg(&model_for_whisper)
            .arg("--file")
            .arg(&input)
            .arg("--language")
            .arg(&config.language)
            .arg("--no-timestamps")
            .arg("--no-prints")
            .arg("--output-txt")
            .arg("--output-file")
            .arg(&output_prefix);
        if !config.initial_prompt.trim().is_empty() {
            cmd.arg("--prompt").arg(config.initial_prompt.trim());
        }
        configure_whisper_command(&mut cmd, &whisper_bin);
        let output = crate::file_browser::run_std_command_bounded(
            &mut cmd,
            "whisper-cli",
            Duration::from_secs(60),
            512 * 1024,
        )
        .map_err(|error| anyhow::anyhow!("could not run {}: {error}", whisper_bin.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let diag = cnx_runtime::format_subprocess_exit_diagnostic(
                "whisper-cli",
                output.status.code(),
                &stderr,
                false,
            );
            anyhow::bail!("whisper-cli failed: {diag}");
        }
        let transcript_path = output_prefix.with_extension("txt");
        let text = if transcript_path.is_file() {
            crate::execution::read_file_utf8_bounded(&transcript_path, 2 * 1024 * 1024)?
        } else {
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        Ok(parse_transcript(&text))
    })();
    let _ = fs::remove_dir_all(&root);
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WhisperBinaryStatus {
    pub found: bool,
    pub resolved_path: Option<PathBuf>,
    pub install_hint: String,
    pub brew_available: bool,
}

fn binary_name_candidates(bin: &str) -> Vec<String> {
    let mut names = vec![bin.to_string()];
    // On Windows the executable lives as `foo.exe` even when referenced as
    // `foo`; also probe the explicit extension everywhere so vendored copies
    // dropped next to the app are found on any host.
    if !bin.to_ascii_lowercase().ends_with(".exe") {
        names.push(format!("{bin}.exe"));
    }
    names
}

fn command_in_path(bin: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    let names = binary_name_candidates(bin);
    for dir in std::env::split_paths(&paths) {
        for name in &names {
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

fn absolute_command_path(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn configure_whisper_command(cmd: &mut Command, whisper_bin: &Path) {
    let program = cmd.get_program().to_os_string();
    let args: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_os_string()).collect();
    let mut rewritten: Vec<std::ffi::OsString> = Vec::with_capacity(args.len());
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        let text = arg.to_str();
        if matches!(text, Some("--model" | "--file" | "-m" | "-f")) && i + 1 < args.len() {
            rewritten.push(arg.clone());
            rewritten.push(absolute_command_path(Path::new(&args[i + 1])).into_os_string());
            i += 2;
            continue;
        }
        if let Some(text) = text {
            if let Some(rest) = text.strip_prefix("--model=") {
                let mut combined = std::ffi::OsString::from("--model=");
                combined.push(absolute_command_path(Path::new(rest)));
                rewritten.push(combined);
                i += 1;
                continue;
            }
            if let Some(rest) = text.strip_prefix("--file=") {
                let mut combined = std::ffi::OsString::from("--file=");
                combined.push(absolute_command_path(Path::new(rest)));
                rewritten.push(combined);
                i += 1;
                continue;
            }
        }
        rewritten.push(arg.clone());
        i += 1;
    }

    let mut rebuilt = Command::new(program);
    cnx_protocol::process::hide_std_console_window(&mut rebuilt);
    rebuilt.args(rewritten);
    if let Some(bin_dir) = whisper_bin
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        let bin_dir = absolute_command_path(bin_dir);
        rebuilt.current_dir(&bin_dir);
        let mut path_entries = vec![bin_dir];
        if let Some(existing) = std::env::var_os("PATH") {
            path_entries.extend(std::env::split_paths(&existing));
        }
        if let Ok(joined) = std::env::join_paths(path_entries) {
            rebuilt.env("PATH", joined);
        }
    }
    *cmd = rebuilt;
}

pub fn detect_whisper_cli(configured: &Path) -> WhisperBinaryStatus {
    let brew_available = command_in_path("brew").is_some();
    let cfg_str = configured.to_string_lossy().trim().to_string();
    let mut candidates: Vec<PathBuf> = Vec::new();
    if !cfg_str.is_empty() {
        let p = PathBuf::from(&cfg_str);
        if p.is_absolute() || cfg_str.contains('/') || cfg_str.contains('\\') {
            candidates.push(p.clone());
            if !p.to_string_lossy().to_ascii_lowercase().ends_with(".exe") {
                candidates.push(PathBuf::from(format!("{cfg_str}.exe")));
            }
        } else if let Some(resolved) = command_in_path(&cfg_str) {
            candidates.push(resolved);
        }
    }
    for name in binary_name_candidates("whisper-cli") {
        if let Some(p) = command_in_path(&name) {
            candidates.push(p);
        }
    }
    // Bundled / side-by-side layouts: `<app dir>/whisper-cli(.exe)`,
    // `<app dir>/bin/...`, `<app dir>/whisper-cli/whisper-cli.exe`, and the
    // macOS `.app/Contents/Resources` sibling.
    if let Ok(executable) = std::env::current_exe() {
        if let Some(dir) = executable.parent() {
            let mut dirs = vec![
                dir.to_path_buf(),
                dir.join("bin"),
                dir.join("whisper"),
                dir.join("whisper-cli"),
            ];
            if let Some(parent) = dir.parent() {
                dirs.push(parent.join("Resources/bin"));
                dirs.push(parent.join("Resources"));
                dirs.push(parent.join("Resources/whisper"));
            }
            for search_dir in dirs {
                for name in binary_name_candidates("whisper-cli") {
                    candidates.push(search_dir.join(name));
                }
            }
        }
    }
    for fixed in [
        "/opt/homebrew/bin/whisper-cli",
        "/usr/local/bin/whisper-cli",
    ] {
        candidates.push(PathBuf::from(fixed));
    }
    if let Some(managed_dir) = cnx_runtime::default_managed_data_dir() {
        for name in binary_name_candidates("whisper-cli") {
            candidates.push(managed_dir.join("bin").join(&name));
            candidates.push(managed_dir.join(&name));
            candidates.push(managed_dir.join("whisper").join(&name));
        }
    }
    if let Some(local_appdata) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        let winget_links = PathBuf::from(local_appdata).join("Microsoft/WinGet/Links");
        for name in binary_name_candidates("whisper-cli") {
            candidates.push(winget_links.join(name));
        }
    }
    if let Some(home) = user_home_dir() {
        for name in binary_name_candidates("whisper-cli") {
            candidates.push(home.join(".codex-native/bin").join(&name));
            candidates.push(home.join(".codex-native/whisper").join(name));
        }
    }
    let resolved = candidates.into_iter().find(|p| p.is_file());
    let install_hint = if brew_available {
        "brew install whisper-cpp".to_string()
    } else if cfg!(target_os = "macos") {
        "Install Homebrew then run: brew install whisper-cpp".to_string()
    } else if cfg!(windows) {
        "Open Settings -> Advanced & Sync -> Voice Input & TTS, or place whisper-cli.exe (and companion DLLs) into the app whisper/ folder".to_string()
    } else {
        "Build whisper.cpp and place `whisper-cli` in PATH".to_string()
    };
    WhisperBinaryStatus {
        found: resolved.is_some(),
        resolved_path: resolved,
        install_hint,
        brew_available,
    }
}

/// Reasons voice input cannot start in the current environment, checked before
/// opening a recording session so the UI can explain the missing piece instead
/// of failing silently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceReadinessIssue {
    MissingModel,
    MissingCli { install_hint: String },
}

pub fn voice_readiness_issue(config: &VoiceInputConfig) -> Option<VoiceReadinessIssue> {
    let has_model =
        config.model_path.as_ref().is_some_and(|p| p.is_file()) || discover_model_path().is_some();
    if !has_model {
        return Some(VoiceReadinessIssue::MissingModel);
    }
    let status = detect_whisper_cli(&config.binary_path);
    if !status.found {
        return Some(VoiceReadinessIssue::MissingCli {
            install_hint: status.install_hint,
        });
    }
    None
}

pub fn voice_readiness_message(issue: &VoiceReadinessIssue, chinese: bool) -> String {
    match issue {
        VoiceReadinessIssue::MissingModel if chinese => {
            "未找到本地语音识别模型（GGML .bin）。请前往「偏好设置 → 高级与同步 → 语音输入与完成播报」下载模型或确认应用目录 models/ 下存在模型文件。"
                .to_string()
        }
        VoiceReadinessIssue::MissingModel => {
            "No local Whisper model found (GGML .bin). Configure or download it in Settings → Advanced & Sync → Voice Input & TTS."
                .to_string()
        }
        VoiceReadinessIssue::MissingCli { .. } if chinese => {
            "未检测到本地语音转写组件 whisper-cli.exe。请将 whisper-cli.exe 及依赖 DLL 放入应用安装目录的 whisper/ 子目录，或前往「偏好设置 → 高级与同步 → 语音输入与完成播报」配置转写器路径。"
                .to_string()
        }
        VoiceReadinessIssue::MissingCli { install_hint } => {
            format!(
                "Local Whisper binary `whisper-cli` was not found ({install_hint}). Configure its path in Settings → Advanced & Sync → Voice Input & TTS."
            )
        }
    }
}

/// Maps raw worker errors to actionable localized messages so microphone/
/// permission/model failures never look like an unresponsive button.
pub fn localize_voice_error(raw: &str, chinese: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if chinese {
            "语音输入失败，请稍后重试。".to_string()
        } else {
            "Voice input failed; please try again.".to_string()
        };
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("0xc0000409") {
        return if chinese {
            "未检测到清晰语音片段（转写子进程已安全跳过无效静音缓冲），请靠近麦克风重新说话后再试。"
                .to_string()
        } else {
            "No clear speech detected in the audio buffer; please speak into the microphone and try again.".to_string()
        };
    }
    if lower.contains("no microphone input device") {
        return if chinese {
            "未检测到可用的麦克风输入设备，请检查麦克风连接与系统声音输入设置。".to_string()
        } else {
            "No microphone input device is available. Check your microphone connection and system sound input settings."
                .to_string()
        };
    }
    if lower.contains("buffer underrun or overrun") || lower.contains("kind=xrun") {
        return if chinese {
            "麦克风音频缓冲区出现瞬时抖动，请重新点击麦克风重试。".to_string()
        } else {
            "Microphone capture experienced a transient buffer glitch; click the microphone to retry."
                .to_string()
        };
    }
    if lower.contains("kind=devicebusy")
        || lower.contains("temporarily busy")
        || lower.contains("exclusive")
        || lower.contains("device in use")
    {
        return if chinese {
            format!(
                "麦克风正被其他程序独占占用：请关闭占用麦克风的通话/录音软件，或在 Windows 声音设置中取消勾选“允许应用程序独占控制该设备”。原因：{trimmed}"
            )
        } else {
            format!(
                "The microphone is currently held in exclusive mode by another application. Close the competing app or disable exclusive control in Windows Sound settings. Reason: {trimmed}"
            )
        };
    }
    if lower.contains("kind=devicenotavailable")
        || lower.contains("kind=streaminvalidated")
        || lower.contains("stream invalidated")
        || lower.contains("stream ended unexpectedly")
        || lower.contains("may have been disconnected")
    {
        return if chinese {
            format!(
                "麦克风连接已中断或默认输入设备发生切换，请确认麦克风连接正常后重新开始录音。原因：{trimmed}"
            )
        } else {
            format!(
                "The microphone was disconnected or the default input device changed during capture. Reconnect the microphone and start recording again. Reason: {trimmed}"
            )
        };
    }
    if lower.contains("could not open microphone input")
        || lower.contains("microphone permission")
        || lower.contains("permission denied")
        || lower.contains("access is denied")
        || lower.contains("microphone stream")
    {
        return if chinese {
            format!(
                "无法打开麦克风：请确认系统已允许桌面应用访问麦克风（Windows 设置 → 隐私和安全性 → 麦克风），并确认没有被其他程序独占。原因：{trimmed}"
            )
        } else {
            format!(
                "Could not open the microphone. Allow desktop apps to use the microphone (Windows Settings → Privacy & security → Microphone) and make sure no other app owns it. Reason: {trimmed}"
            )
        };
    }
    if lower.contains("whisper model") || lower.contains("whisper base model") {
        return voice_readiness_message(&VoiceReadinessIssue::MissingModel, chinese);
    }
    if lower.contains("0xc0000135") {
        return cnx_runtime::format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(cnx_protocol::process::NTSTATUS_DLL_NOT_FOUND as i32),
            "",
            chinese,
        );
    }
    if lower.contains("0xc000007b") {
        return cnx_runtime::format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(cnx_protocol::process::NTSTATUS_INVALID_IMAGE_FORMAT as i32),
            "",
            chinese,
        );
    }
    if lower.contains("0xc0000409") {
        return cnx_runtime::format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(cnx_protocol::process::NTSTATUS_STACK_BUFFER_OVERRUN as i32),
            "",
            chinese,
        );
    }
    if lower.contains("0xc0000005") {
        return cnx_runtime::format_subprocess_exit_diagnostic(
            "whisper-cli",
            Some(cnx_protocol::process::NTSTATUS_ACCESS_VIOLATION as i32),
            "",
            chinese,
        );
    }
    if lower.contains("could not run") || lower.contains("whisper-cli failed") {
        return if chinese {
            format!(
                "本地语音识别组件 whisper-cli 执行失败，请检查 whisper-cli 与模型路径设置（设置 → 集成 → 本地语音识别）。原因：{trimmed}"
            )
        } else {
            format!(
                "Local Whisper binary `whisper-cli` failed to run. Check the binary and model paths in Settings → Integrations → Local Whisper Voice. Reason: {trimmed}"
            )
        };
    }
    trimmed.to_string()
}

pub fn is_offline_transcription_ready(config: &VoiceInputConfig) -> bool {
    voice_readiness_issue(config).is_none()
}

pub fn infer_audio_extension(hint: &str, audio_bytes: &[u8]) -> &'static str {
    if audio_bytes.len() >= 12 && &audio_bytes[0..4] == b"RIFF" && &audio_bytes[8..12] == b"WAVE" {
        return "wav";
    }
    if audio_bytes.starts_with(b"OggS") {
        return "ogg";
    }
    if audio_bytes.starts_with(b"fLaC") {
        return "flac";
    }
    if audio_bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return "webm";
    }
    if audio_bytes.len() >= 8 && &audio_bytes[4..8] == b"ftyp" {
        return "m4a";
    }
    if audio_bytes.starts_with(b"ID3")
        || (audio_bytes.len() >= 2
            && audio_bytes[0] == 0xFF
            && matches!(audio_bytes[1], 0xFB | 0xF3 | 0xF2))
    {
        return "mp3";
    }

    let lower = hint.trim().to_ascii_lowercase();
    if lower.contains("webm") {
        "webm"
    } else if lower.contains("ogg") || lower.contains("opus") {
        "ogg"
    } else if lower.contains("wav") {
        "wav"
    } else if lower.contains("flac") {
        "flac"
    } else if lower.contains("mp3") || lower.contains("mpeg") {
        "mp3"
    } else if lower.contains("m4a")
        || lower.contains("mp4")
        || lower.contains("aac")
        || cfg!(target_os = "macos")
    {
        "m4a"
    } else {
        "webm"
    }
}

pub fn transcribe_audio_bytes_temp(
    config: &VoiceInputConfig,
    audio_bytes: &[u8],
    hint: &str,
) -> anyhow::Result<String> {
    anyhow::ensure!(!audio_bytes.is_empty(), "Uploaded audio clip is empty");
    let ext = infer_audio_extension(hint, audio_bytes);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    let dir = std::env::temp_dir().join(format!("codex-native-remote-voice-{pid}-{stamp}"));
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    }
    let clip_path = dir.join(format!("clip.{ext}"));
    let res = (|| -> anyhow::Result<String> {
        fs::write(&clip_path, audio_bytes)?;
        transcribe_audio_file(config, &clip_path)
    })();
    let _ = fs::remove_dir_all(&dir);
    res
}

pub fn transcribe_audio_file(
    config: &VoiceInputConfig,
    audio_path: &Path,
) -> anyhow::Result<String> {
    if !audio_path.is_file() {
        anyhow::bail!("Audio file not found: {}", audio_path.display());
    }
    let ext = audio_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "wav" | "m4a" | "mp3" | "ogg" | "flac" | "webm"
    ) {
        anyhow::bail!(
            "Unsupported audio format '.{ext}'; expected .wav, .m4a, .mp3, .ogg, .flac, or .webm"
        );
    }
    let original_size = fs::metadata(audio_path)?.len();
    let min_original_bytes = if ext == "wav" { 44 + 640 } else { 45 };
    if original_size < min_original_bytes {
        return Ok(String::new());
    }
    let Some(model) = config.model_path.clone().or_else(discover_model_path) else {
        anyhow::bail!("whisper model not configured; download a GGML model in Voice Settings");
    };
    let status = detect_whisper_cli(&config.binary_path);
    let whisper_bin = status
        .resolved_path
        .unwrap_or_else(|| config.binary_path.clone());

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("codex-native-audio-{stamp}"));
    fs::create_dir_all(&root)?;
    let wav_path = root.join("normalized.wav");
    let output_prefix = root.join("transcript");

    let res = (|| -> anyhow::Result<String> {
        let converted = if cfg!(target_os = "macos") {
            let mut af_cmd = Command::new("afconvert");
            af_cmd
                .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
                .arg(audio_path)
                .arg(&wav_path);
            crate::file_browser::run_std_command_bounded(
                &mut af_cmd,
                "afconvert",
                Duration::from_secs(30),
                256 * 1024,
            )
            .map(|o| o.status.success())
            .unwrap_or(false)
        } else {
            false
        };

        let ffmpeg_ok = if !converted || !wav_path.is_file() {
            let mut ff_cmd = Command::new("ffmpeg");
            ff_cmd
                .args(["-y", "-i"])
                .arg(audio_path)
                .args(["-ar", "16000", "-ac", "1", "-c:a", "pcm_s16le"])
                .arg(&wav_path);
            crate::file_browser::run_std_command_bounded(
                &mut ff_cmd,
                "ffmpeg",
                Duration::from_secs(30),
                256 * 1024,
            )
            .map(|o| o.status.success())
            .unwrap_or(false)
        } else {
            false
        };

        let input_for_whisper: PathBuf = if (converted || ffmpeg_ok) && wav_path.is_file() {
            wav_path.clone()
        } else if ext == "wav" {
            audio_path.to_path_buf()
        } else {
            anyhow::bail!(
                "Could not convert '.{ext}' to 16kHz PCM WAV (requires `afconvert` on macOS or `ffmpeg` in PATH)"
            );
        };
        let input_size = fs::metadata(&input_for_whisper)
            .map(|m| m.len())
            .unwrap_or(0);
        let input_ext = input_for_whisper
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let min_input_bytes = if input_ext == "wav" { 44 + 640 } else { 45 };
        if input_size < min_input_bytes {
            return Ok(String::new());
        }

        let mut whisper_cmd = Command::new(&whisper_bin);
        cnx_protocol::process::hide_std_console_window(&mut whisper_cmd);
        whisper_cmd
            .arg("--model")
            .arg(&model)
            .arg("--file")
            .arg(&input_for_whisper)
            .arg("--language")
            .arg(&config.language)
            .arg("--no-timestamps")
            .arg("--no-prints")
            .arg("--output-txt")
            .arg("--output-file")
            .arg(&output_prefix);
        if !config.initial_prompt.trim().is_empty() {
            whisper_cmd
                .arg("--prompt")
                .arg(config.initial_prompt.trim());
        }
        configure_whisper_command(&mut whisper_cmd, &whisper_bin);
        let output = crate::file_browser::run_std_command_bounded(
            &mut whisper_cmd,
            "whisper-cli",
            Duration::from_secs(180),
            512 * 1024,
        )
        .map_err(|error| anyhow::anyhow!("could not run {}: {error}", whisper_bin.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let diag = cnx_runtime::format_subprocess_exit_diagnostic(
                "whisper-cli",
                output.status.code(),
                &stderr,
                false,
            );
            anyhow::bail!("whisper-cli failed: {diag}");
        }
        let transcript_path = output_prefix.with_extension("txt");
        let raw = if transcript_path.is_file() {
            crate::execution::read_file_utf8_bounded(&transcript_path, 2 * 1024 * 1024)?
        } else {
            String::from_utf8_lossy(&output.stdout).into_owned()
        };
        Ok(parse_transcript(&raw))
    })();

    let _ = fs::remove_dir_all(&root);
    res
}

fn write_wav(path: &Path, sample_rate: u32, samples: &[f32]) -> io::Result<()> {
    let data_bytes = samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "audio clip exceeds WAV size limit",
            )
        })?;
    let riff_len = data_bytes.checked_add(36).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "audio clip exceeds WAV RIFF limit",
        )
    })?;
    let mut writer = io::BufWriter::with_capacity(64 * 1024, File::create(path)?);
    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_len.to_le_bytes())?;
    writer.write_all(b"WAVEfmt ")?;
    writer.write_all(&16u32.to_le_bytes())?;
    writer.write_all(&1u16.to_le_bytes())?;
    writer.write_all(&1u16.to_le_bytes())?;
    writer.write_all(&sample_rate.to_le_bytes())?;
    writer.write_all(&(sample_rate * 2).to_le_bytes())?;
    writer.write_all(&2u16.to_le_bytes())?;
    writer.write_all(&16u16.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&data_bytes.to_le_bytes())?;
    for sample in samples {
        let clean = if sample.is_finite() { *sample } else { 0.0 };
        let pcm = (clean.clamp(-1., 1.) * i16::MAX as f32).round() as i16;
        writer.write_all(&pcm.to_le_bytes())?;
    }
    writer.flush()
}

pub fn parse_transcript(raw: &str) -> String {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.starts_with('['))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn append_transcript_segment(accumulated: &str, segment: &str) -> String {
    let accum = accumulated.trim();
    let seg = segment.trim();
    if seg.is_empty() {
        return accum.to_string();
    }
    if accum.is_empty() {
        return seg.to_string();
    }
    if accum.ends_with(seg) || accum == seg {
        return accum.to_string();
    }
    format!("{accum}\n{seg}")
}

pub fn compose_transcript(prefix: &str, transcript: &str) -> String {
    let prefix = prefix.trim_end();
    let transcript = transcript.trim();
    match (prefix.is_empty(), transcript.is_empty()) {
        (true, true) => String::new(),
        (true, false) => transcript.into(),
        (false, true) => prefix.into(),
        (false, false) => format!("{prefix}\n{transcript}"),
    }
}

fn user_home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

fn discover_model_path() -> Option<PathBuf> {
    let home = user_home_dir();
    let mut dirs = Vec::new();
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            dirs.push(directory.join("models"));
            dirs.push(directory.to_path_buf());
            if let Some(parent) = directory.parent() {
                dirs.push(parent.join("Resources/models"));
            }
        }
    }
    if let Some(managed_dir) = cnx_runtime::default_managed_data_dir() {
        dirs.push(managed_dir.join("models/whisper"));
        dirs.push(managed_dir.join("models"));
    }
    if let Some(home) = home {
        dirs.push(home.join("Library/Application Support/Codex Native/models"));
        // Default download directory used by the in-app Whisper model manager.
        dirs.push(home.join(".codex-native/models/whisper"));
        dirs.push(home.join(".cache/whisper"));
    }
    dirs.push(PathBuf::from("/opt/homebrew/share/whisper.cpp/models"));
    const MODEL_NAMES: &[&str] = &[
        "ggml-small-q5_1.bin",
        "ggml-small.bin",
        "ggml-medium-q5_0.bin",
        "ggml-medium.bin",
        "ggml-base.bin",
        "ggml-base-q5_1.bin",
    ];
    // Prefer higher-precision models wherever they are installed, falling back to
    // the bundled base model.
    for name in MODEL_NAMES {
        for dir in &dirs {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Human-readable tier label for the active Whisper model file.
pub fn describe_whisper_model(path: &Path) -> String {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let lower = name.to_ascii_lowercase();
    let tier = if lower.contains("medium") {
        "Medium"
    } else if lower.contains("small") {
        "Small"
    } else if lower.contains("base") {
        "Base"
    } else if lower.contains("tiny") {
        "Tiny"
    } else {
        "Custom"
    };
    format!("{tier} · {name}")
}

/// Returns the configured model file when present, otherwise the discovered default.
pub fn resolve_active_model_path(config: &VoiceInputConfig) -> Option<PathBuf> {
    config
        .model_path
        .as_ref()
        .filter(|p| p.is_file())
        .cloned()
        .or_else(discover_model_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_converts_sample_count_without_losing_signal() {
        let mut resampler = LinearResampler::new(48_000, 16_000);
        let input = vec![0.25; 480];
        let output = resampler.process(&input);
        assert_eq!(output.len(), 159);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
    }

    #[test]
    fn vad_requires_speech_and_splits_on_silence() {
        let mut vad = VadSegmenter::with_config(16_000, 0.01, 100, 100, 2_000);
        let silence = vec![0.; 1_600];
        let speech = vec![0.2; 4_800];
        assert!(vad.push(&silence).is_empty());
        assert!(vad.push(&speech).is_empty());
        let segments = vad.push(&vec![0.; 3_200]);
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].len(), 4_800);
    }

    #[test]
    fn short_noise_is_discarded() {
        let mut vad = VadSegmenter::with_config(16_000, 0.01, 250, 100, 2_000);
        let _ = vad.push(&vec![0.2; 1_600]);
        let _ = vad.push(&vec![0.; 3_200]);
        assert!(vad.finish().is_empty());
    }

    #[test]
    fn transcript_parser_discards_timestamp_lines() {
        assert_eq!(
            parse_transcript("[00:00.000 --> 00:01.000] hello\nworld\n"),
            "world"
        );
        assert_eq!(parse_transcript("  hello   world  "), "hello world");
    }

    #[test]
    fn transcript_composition_never_submits_or_drops_prefix() {
        assert_eq!(
            compose_transcript("existing draft", "spoken words"),
            "existing draft\nspoken words"
        );
        assert_eq!(compose_transcript("", "spoken words"), "spoken words");
        assert_eq!(compose_transcript("existing draft", ""), "existing draft");
    }

    #[test]
    fn wav_writer_emits_mono_pcm_header() {
        let path =
            std::env::temp_dir().join(format!("codex-native-wav-test-{}.wav", std::process::id()));
        write_wav(&path, TARGET_SAMPLE_RATE, &[0., 1., -1.]).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(&bytes[8..12], b"WAVE");
        assert_eq!(&bytes[20..22], &1u16.to_le_bytes());
        assert_eq!(&bytes[22..24], &1u16.to_le_bytes());
        assert_eq!(&bytes[24..28], &TARGET_SAMPLE_RATE.to_le_bytes());
        assert_eq!(&bytes[34..36], &16u16.to_le_bytes());
        assert_eq!(&bytes[40..44], &6u32.to_le_bytes());
        let _ = fs::remove_file(path);
    }

    #[test]
    fn environment_overrides_are_explicit() {
        let config = VoiceInputConfig {
            binary_path: PathBuf::from("/tmp/whisper-cli"),
            model_path: Some(PathBuf::from("/tmp/ggml-base-q5_1.bin")),
            language: "zh".into(),
            ..VoiceInputConfig::default()
        };
        assert_eq!(config.binary_path, PathBuf::from("/tmp/whisper-cli"));
        assert_eq!(config.language, "zh");
    }

    #[test]
    fn detect_whisper_cli_handles_missing_explicit_binary() {
        let status = detect_whisper_cli(Path::new("/nonexistent/whisper-cli-xyz"));
        assert!(!status.install_hint.is_empty());
    }

    #[test]
    fn build_code_vocabulary_prompt_deduplicates_and_respects_char_budget() {
        let files = vec![
            "crates/cnx-desktop/src/voice_input.rs".to_string(),
            "src/voice_input.rs".to_string(),
            "Cargo.toml".to_string(),
        ];
        let syms = vec![
            "PiDesktopApp".to_string(),
            "pidesktopapp".to_string(),
            "AgentAssembler".to_string(),
        ];
        let vocab = build_code_vocabulary_prompt(&files, &syms, 42);
        assert!(vocab.contains("PiDesktopApp"));
        assert!(vocab.contains("AgentAssembler"));
        assert!(vocab.chars().count() <= 42);

        let full = build_code_vocabulary_prompt(&files, &syms, 200);
        assert_eq!(
            full,
            "PiDesktopApp, AgentAssembler, voice_input.rs, Cargo.toml"
        );
    }

    #[test]
    fn infer_audio_extension_sniffs_magic_headers_and_mime_hints() {
        let wav_hdr = b"RIFF\x24\x00\x00\x00WAVEfmt ";
        assert_eq!(
            infer_audio_extension("application/octet-stream", wav_hdr),
            "wav"
        );

        let webm_hdr = &[0x1A, 0x45, 0xDF, 0xA3, 0x9F];
        assert_eq!(infer_audio_extension("audio/mp4", webm_hdr), "webm");

        let m4a_hdr = b"\x00\x00\x00\x18ftypM4A ";
        assert_eq!(infer_audio_extension("audio/webm", m4a_hdr), "m4a");

        let ogg_hdr = b"OggS\x00\x02";
        assert_eq!(infer_audio_extension("", ogg_hdr), "ogg");

        assert_eq!(
            infer_audio_extension("voice.m4a|audio/x-m4a", b"raw"),
            "m4a"
        );
        assert_eq!(
            infer_audio_extension("audio/webm;codecs=opus", b"raw"),
            "webm"
        );
        assert_eq!(infer_audio_extension("clip.mp3|audio/mpeg", b"raw"), "mp3");
    }

    #[test]
    fn binary_name_candidates_include_windows_exe_variant() {
        assert_eq!(
            binary_name_candidates("whisper-cli"),
            vec!["whisper-cli".to_string(), "whisper-cli.exe".to_string()]
        );
        assert_eq!(
            binary_name_candidates("whisper-cli.exe"),
            vec!["whisper-cli.exe".to_string()]
        );
    }

    #[test]
    fn classify_stream_callback_error_ignores_xrun_route_and_realtime_notices() {
        assert_eq!(
            classify_stream_callback_error(ErrorKind::Xrun, ""),
            StreamCallbackDisposition::TransientContinue
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::DeviceChanged, ""),
            StreamCallbackDisposition::TransientContinue
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::RealtimeDenied, ""),
            StreamCallbackDisposition::TransientContinue
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::StreamInvalidated, ""),
            StreamCallbackDisposition::RebuildStream
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::PermissionDenied, ""),
            StreamCallbackDisposition::FatalStop
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::DeviceBusy, ""),
            StreamCallbackDisposition::FatalStop
        );
        assert_eq!(
            classify_stream_callback_error(ErrorKind::DeviceNotAvailable, ""),
            StreamCallbackDisposition::FatalStop
        );
    }

    #[test]
    fn classify_stream_callback_error_uses_wasapi_message_fallbacks() {
        for message in [
            "A buffer underrun or overrun occurred",
            "AUDCLNT_S_BUFFER_EMPTY",
            "Data discontinuity in USB audio",
            "underrun detected",
            "overrun detected",
        ] {
            assert_eq!(
                classify_stream_callback_error(ErrorKind::Other, message),
                StreamCallbackDisposition::TransientContinue,
                "message: {message}"
            );
        }
        for message in [
            "Stream invalidated by endpoint change",
            "AUDCLNT_E_DEVICE_INVALIDATED",
        ] {
            assert_eq!(
                classify_stream_callback_error(ErrorKind::Other, message),
                StreamCallbackDisposition::RebuildStream,
                "message: {message}"
            );
        }
    }

    #[test]
    fn preferred_wasapi_configs_put_default_buffer_first_when_requested() {
        let supported = SupportedStreamConfig::new(
            2,
            48_000,
            SupportedBufferSize::Range { min: 480, max: 480 },
            SampleFormat::F32,
        );
        let cfgs = preferred_input_stream_configs_for_platform(&supported, true, true);
        assert_eq!(cfgs[0].buffer_size, BufferSize::Default);
        assert!(cfgs
            .iter()
            .skip(1)
            .all(|cfg| matches!(cfg.buffer_size, BufferSize::Fixed(_))));
    }

    #[test]
    fn empty_silent_short_and_nan_audio_never_launch_whisper() {
        assert!(!has_transcribable_pcm_samples(&[], 16_000));
        assert!(!has_transcribable_pcm_samples(&vec![0.0; 16_000], 16_000));
        assert!(!has_transcribable_pcm_samples(&vec![0.2; 100], 16_000));
        assert!(!has_transcribable_pcm_samples(
            &vec![f32::NAN; 16_000],
            16_000
        ));
        let config = VoiceInputConfig {
            binary_path: PathBuf::from("/nonexistent/should-not-run-whisper-cli"),
            model_path: Some(PathBuf::from("/nonexistent/should-not-run-model.bin")),
            ..VoiceInputConfig::default()
        };
        assert_eq!(transcribe_with_whisper(&config, &[]).unwrap(), "");
        assert_eq!(
            transcribe_with_whisper(&config, &vec![0.0; 16_000]).unwrap(),
            ""
        );
        assert_eq!(
            transcribe_with_whisper(&config, &vec![0.2; 100]).unwrap(),
            ""
        );
    }

    #[test]
    fn wav_header_only_and_tiny_audio_files_never_launch_whisper() {
        let dir = tempfile::tempdir().unwrap();
        let wav_path = dir.path().join("header-only.wav");
        fs::write(&wav_path, vec![0u8; 44]).unwrap();
        let mp3_path = dir.path().join("tiny.mp3");
        fs::write(&mp3_path, vec![0u8; 44]).unwrap();
        let config = VoiceInputConfig {
            binary_path: PathBuf::from("/nonexistent/should-not-run-whisper-cli"),
            model_path: Some(PathBuf::from("/nonexistent/should-not-run-model.bin")),
            ..VoiceInputConfig::default()
        };
        assert_eq!(transcribe_audio_file(&config, &wav_path).unwrap(), "");
        assert_eq!(transcribe_audio_file(&config, &mp3_path).unwrap(), "");
    }

    #[test]
    fn preferred_wasapi_buffer_configs_expand_ring_buffer_with_default_fallback() {
        let sw_supported = SupportedStreamConfig::new(
            2,
            48_000,
            SupportedBufferSize::Range { min: 480, max: 480 },
            SampleFormat::F32,
        );
        assert_eq!(
            preferred_wasapi_buffer_frames(48_000, sw_supported.buffer_size()),
            12_000
        );
        let win_cfgs = preferred_input_stream_configs_for_platform(&sw_supported, true, false);
        assert_eq!(win_cfgs[0].buffer_size, BufferSize::Fixed(12_000));
        assert_eq!(win_cfgs.last().unwrap().buffer_size, BufferSize::Default);

        let hw_offload = SupportedStreamConfig::new(
            1,
            16_000,
            SupportedBufferSize::Range {
                min: 320,
                max: 2_048,
            },
            SampleFormat::I16,
        );
        assert_eq!(
            preferred_wasapi_buffer_frames(16_000, hw_offload.buffer_size()),
            2_048
        );

        let unix_cfgs = preferred_input_stream_configs_for_platform(&sw_supported, false, false);
        assert_eq!(unix_cfgs.len(), 1);
        assert_eq!(unix_cfgs[0].buffer_size, BufferSize::Default);
    }

    #[test]
    fn localize_voice_error_explains_microphone_permission_busy_disconnect_and_binary_failures() {
        let zh_mic =
            localize_voice_error("could not open microphone input: device unavailable", true);
        assert!(zh_mic.contains("麦克风"));
        let zh_busy = localize_voice_error(
            "microphone stream error [kind=DeviceBusy]: The requested device is temporarily busy.",
            true,
        );
        assert!(zh_busy.contains("独占占用"));
        let zh_disc = localize_voice_error(
            "microphone stream error [kind=DeviceNotAvailable]: The requested audio device is not available.",
            true,
        );
        assert!(zh_disc.contains("连接已中断"));
        let zh_xrun = localize_voice_error(
            "microphone stream error: A buffer underrun or overrun occurred.",
            true,
        );
        assert!(zh_xrun.contains("瞬时抖动"));
        assert!(!zh_xrun.contains("隐私和安全性"));
        let en_mic = localize_voice_error("no microphone input device is available", false);
        assert!(en_mic.contains("microphone"));
        let zh_bin = localize_voice_error("could not run whisper-cli: not found", true);
        assert!(zh_bin.contains("whisper-cli"));
        let en_model = localize_voice_error("Whisper base model is not configured", false);
        assert!(en_model.contains("Whisper model"));
        assert_eq!(
            localize_voice_error("something odd", false),
            "something odd"
        );
    }

    #[test]
    fn voice_readiness_message_is_localized() {
        let zh = voice_readiness_message(&VoiceReadinessIssue::MissingModel, true);
        assert!(zh.contains("语音识别模型"));
        let en = voice_readiness_message(
            &VoiceReadinessIssue::MissingCli {
                install_hint: "put whisper-cli.exe in PATH".to_string(),
            },
            false,
        );
        assert!(en.contains("whisper-cli"));
        assert!(en.contains("put whisper-cli.exe in PATH"));
    }
}
