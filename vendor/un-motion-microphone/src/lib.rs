//! Local microphone capture. Only the latest estimated mouth leaves the capture worker.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::bounded;
use std::{
	sync::{
		Arc, Mutex,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};
use un_motion_lipsync::{HOP, MicrophoneEstimator, Mouth, SAMPLE_RATE};

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Config {
	pub enabled: bool,
	pub device: Option<String>,
	pub gain: f32,
}
impl Default for Config {
	fn default() -> Self {
		Self {
			enabled: false,
			device: None,
			gain: 1.,
		}
	}
}

/// A complete set distinguishes microphone poses from playback and face tracking.
pub const MIC_EXPRESSIONS: [&str; 6] = ["UNMic_A", "UNMic_I", "UNMic_U", "UNMic_E", "UNMic_O", "UNMic_Close"];

// Integrate the whole input interval for each 16 kHz sample, carrying the
// fractional remainder between callbacks (including 44.1 kHz devices).
/// Streaming mono PCM analysis, independent of the capture device.
pub struct Analysis {
	estimator: MicrophoneEstimator,
	rate: u32,
	remaining: u32,
	sum: f32,
	window: [f32; 3 * HOP],
	filled: usize,
	hang: u8,
}
impl Analysis {
	pub fn new(rate: u32) -> Self {
		assert!(rate > 0, "sample rate must be positive");
		Self {
			estimator: MicrophoneEstimator::default(),
			rate,
			remaining: rate,
			sum: 0.,
			window: [0.; 3 * HOP],
			filled: 0,
			hang: 0,
		}
	}
	pub fn push(&mut self, data: &[f32], gain: f32, mut emit: impl FnMut(Mouth)) {
		for &sample in data {
			let x = if sample.is_finite() { (sample * gain).clamp(-1., 1.) } else { 0. };
			let mut left = SAMPLE_RATE as u32;
			while left > 0 {
				let n = left.min(self.remaining);
				self.sum += x * n as f32;
				self.remaining -= n;
				left -= n;
				if self.remaining == 0 {
					self.window[self.filled] = self.sum / self.rate as f32;
					self.filled += 1;
					self.sum = 0.;
					self.remaining = self.rate;
					if self.filled.is_multiple_of(HOP) {
						let slice = &self.window[self.filled - HOP..self.filled];
						// The estimator has an absolute silence floor. Allow quieter
						// vowels here without changing VAC's playback calibration.
						let mut boosted = [0.; HOP];
						for (y, x) in boosted.iter_mut().zip(slice) {
							*y = *x * 2.5;
						}
						if self.filled == self.window.len() {
							if periodic(&self.window) {
								// Keep a short unvoiced transition (including a bilabial
								// closure) for up to 70 ms. Never freeze the last vowel.
								self.hang = 8;
							} else {
								self.hang = self.hang.saturating_sub(1);
							}
						}
						let mouth = self.estimator.push(&boosted, self.hang == 0);
						if self.filled == self.window.len() {
							emit(if self.hang > 0 { mouth } else { Mouth::default() });
							self.window.copy_within(HOP.., 0);
							self.filled -= HOP;
						}
					}
				}
			}
		}
	}
}

// Look for repeated waveform structure in the trailing 30 ms. A single
// sinusoid also repeats, but fits a second-order recurrence almost exactly.
fn periodic(x: &[f32; 3 * HOP]) -> bool {
	let energy = x.iter().map(|v| v * v).sum::<f32>();
	if energy < 0.0008f32.powi(2) * x.len() as f32 {
		return false;
	}
	let center = &x[1..x.len() - 1];
	let norm = center.iter().map(|v| v * v).sum::<f32>();
	let coef = x.windows(3).map(|w| (w[0] + w[2]) * w[1]).sum::<f32>() / norm.max(1e-12);
	if x.windows(3).map(|w| (w[0] + w[2] - coef * w[1]).powi(2)).sum::<f32>() < energy * 1e-6 {
		return false;
	}
	// Normalized correlation penalizes attacks confined to just one period.
	let mut filtered = [0.; 3 * HOP - 1];
	for (y, pair) in filtered.iter_mut().zip(x.windows(2)) {
		*y = pair[1] - 0.8 * pair[0];
	}
	let x = &filtered;
	// 80–500 Hz at 16 kHz. Only the correlation scan is decimated.
	for lag in 32..=200 {
		let (mut dot, mut power) = (0., 0.);
		for (&a, &b) in x.iter().zip(&x[lag..]).step_by(2) {
			dot += a * b;
			power += a * a + b * b;
		}
		if 2. * dot > 0.52 * power {
			return true;
		}
	}
	false
}

type Snapshot = Arc<Mutex<Option<(Instant, Mouth)>>>;
struct Capture {
	stream: Option<cpal::Stream>,
	worker: Option<std::thread::JoinHandle<()>>,
	latest: Snapshot,
	failed: Arc<AtomicBool>,
	gain: Arc<std::sync::atomic::AtomicU32>,
}
impl Drop for Capture {
	fn drop(&mut self) {
		self.failed.store(true, Ordering::Release);
		self.stream.take();
		if let Some(worker) = self.worker.take() {
			let _ = worker.join();
		}
	}
}
struct Block {
	at: Instant,
	pcm: [f32; 480],
	len: usize,
}
fn stream<T: cpal::SizedSample + Copy + 'static>(
	dev: &cpal::Device,
	config: &cpal::StreamConfig,
	tx: crossbeam_channel::Sender<Block>,
	failed: Arc<AtomicBool>,
	convert: fn(T) -> f32,
) -> Result<cpal::Stream, cpal::BuildStreamError> {
	let channels = config.channels as usize;
	dev.build_input_stream(
		config,
		move |input: &[T], _| {
			for chunk in input.chunks(480 * channels) {
				let mut block = Block {
					at: Instant::now(),
					pcm: [0.; 480],
					len: chunk.len() / channels,
				};
				for (y, f) in block.pcm.iter_mut().zip(chunk.chunks_exact(channels)) {
					*y = f.iter().map(|&s| convert(s)).sum::<f32>() / channels as f32;
				}
				let _ = tx.try_send(block);
			}
		},
		move |_| failed.store(true, Ordering::Release),
		None,
	)
}
impl Capture {
	fn open(config: &Config) -> Result<Self, String> {
		let host = cpal::default_host();
		let device = if let Some(name) = config.device.as_deref().filter(|s| !s.is_empty()) {
			let mut devices = host
				.input_devices()
				.map_err(|e| e.to_string())?
				.filter(|d| d.name().ok().as_deref() == Some(name));
			let dev = devices.next().ok_or("指定したマイクが見つかりません")?;
			if devices.next().is_some() {
				return Err("同名の入力機器が複数あります。既定の入力を選択してください".into());
			}
			dev
		} else {
			host.default_input_device().ok_or("既定の入力がありません")?
		};
		let supported = device.default_input_config().map_err(|e| e.to_string())?;
		let c = supported.config();
		let rate = c.sample_rate.0;
		if rate < 16000 || c.channels == 0 {
			return Err("16 kHz 以上の入力が必要です".into());
		}
		let (tx, rx) = bounded::<Block>(16);
		let failed = Arc::new(AtomicBool::new(false));
		let s = match supported.sample_format() {
			cpal::SampleFormat::F32 => stream(&device, &c, tx, failed.clone(), |v: f32| v),
			cpal::SampleFormat::I16 => stream(&device, &c, tx, failed.clone(), |v: i16| v as f32 / 32768.),
			cpal::SampleFormat::U16 => stream(&device, &c, tx, failed.clone(), |v: u16| v as f32 / 32768. - 1.),
			cpal::SampleFormat::I32 => stream(&device, &c, tx, failed.clone(), |v: i32| v as f32 / 2147483648.),
			other => return Err(format!("未対応の入力形式 {other:?}")),
		}
		.map_err(|e| e.to_string())?;
		let latest: Snapshot = Default::default();
		let output = latest.clone();
		let gain = Arc::new(std::sync::atomic::AtomicU32::new(config.gain.to_bits()));
		let level = gain.clone();
		let stopped = failed.clone();
		s.play().map_err(|e| e.to_string())?;
		let worker = std::thread::Builder::new()
			.name("una-mic".into())
			.spawn(move || {
				let mut analysis = Analysis::new(rate);
				let mut last = Instant::now();
				while !stopped.load(Ordering::Acquire) {
					let block = match rx.recv_timeout(Duration::from_millis(20)) {
						Ok(block) => block,
						Err(crossbeam_channel::RecvTimeoutError::Timeout) => continue,
						Err(_) => break,
					};
					if block.at.elapsed() > Duration::from_millis(100) {
						continue;
					}
					if block.at.saturating_duration_since(last) > Duration::from_millis(100) {
						analysis = Analysis::new(rate);
					}
					last = block.at;
					analysis.push(&block.pcm[..block.len], f32::from_bits(level.load(Ordering::Relaxed)), |m| {
						if let Ok(mut state) = output.lock() {
							*state = Some((block.at, m));
						}
					});
				}
			})
			.map_err(|e| e.to_string())?;
		Ok(Self {
			stream: Some(s),
			worker: Some(worker),
			latest,
			failed,
			gain,
		})
	}
}
#[derive(Default)]
pub struct Microphone {
	config: Config,
	capture: Option<Capture>,
	error: Option<String>,
}
impl Microphone {
	pub fn error(&self) -> Option<&str> {
		self.error.as_deref()
	}

	pub fn configure(&mut self, loaded: Result<Config, String>) {
		self.error = None;
		let Ok(mut config) = loaded else {
			self.error = loaded.err();
			self.capture = None;
			self.config = Config::default();
			return;
		};
		if !config.gain.is_finite() {
			config.gain = 1.;
		}
		config.gain = config.gain.clamp(0.1, 4.);
		if !config.enabled || self.config.device != config.device {
			self.capture = None;
		}
		if let Some(c) = &self.capture {
			c.gain.store(config.gain.to_bits(), Ordering::Relaxed);
		}
		self.config = config;
	}
	pub fn read(&mut self, supported: bool) -> Option<Mouth> {
		if !supported || !self.config.enabled {
			self.capture = None;
			return None;
		}
		if self.capture.is_none() && self.error.is_none() {
			match Capture::open(&self.config) {
				Ok(c) => self.capture = Some(c),
				Err(e) => self.error = Some(e),
			}
		}
		if self.capture.as_ref()?.failed.load(Ordering::Acquire) {
			self.capture = None;
			self.error = Some("マイクが切断されました。再接続後に再度有効にしてください".into());
			return None;
		}
		self.current()
	}
	fn current(&self) -> Option<Mouth> {
		self.capture
			.as_ref()?
			.latest
			.lock()
			.ok()?
			.filter(|(t, _)| t.elapsed() < Duration::from_millis(100))
			.map(|(_, m)| m)
	}
	pub fn status(&self, supported: bool, priority: impl FnOnce() -> Option<&'static str>) -> Option<String> {
		if let Some(err) = &self.error {
			return Some(format!("入力エラー　{err}"));
		}
		if !self.config.enabled {
			return None;
		}
		if !supported {
			return Some("対応する口形がないか、表情入力が無効です".into());
		}
		Some(match self.current() {
			None => "入力待ち".into(),
			Some(m) => {
				if let Some(source) = priority() {
					return Some(source.into());
				}
				let values = m.vowels.into_iter().chain([m.closure]);
				let (i, v) = values.enumerate().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
				if v < 0.02 {
					"待機中".into()
				} else {
					format!("{}　{:.0}%", ["あ", "い", "う", "え", "お", "閉"][i], v * 100.)
				}
			}
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn resampling_is_independent_of_callback_size() {
		for rate in [16000, 44100, 48000, 96000] {
			let input: Vec<_> = (0..rate)
				.map(|i| {
					let t = std::f32::consts::TAU * 180. * i as f32 / rate as f32;
					(t.sin() + 0.4 * (4. * t).sin()) * 0.1
				})
				.collect();
			let run = |chunk, gain| {
				let mut analysis = Analysis::new(rate);
				let mut out = Vec::new();
				for block in input.chunks(chunk) {
					analysis.push(block, gain, |m| out.push(m));
				}
				out
			};
			let result = run(127, 1.);
			assert_eq!(result.len(), 98);
			assert_eq!(result, run(480, 1.));
			assert!(result.iter().any(|m| *m != Mouth::default()));
			assert!(run(256, 0.).iter().all(|m| *m == Mouth::default()));
		}
	}
	#[test]
	fn quiet_harmonics_survive_and_noise_stays_closed() {
		let mut seed = 61u32;
		let mut fan = 0.;
		let mut a = Analysis::new(16000);
		for k in 0..500 {
			let block: [f32; HOP] = std::array::from_fn(|i| {
				seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
				let noise = seed as i32 as f32 / i32::MAX as f32;
				fan = 0.96 * fan + noise * 0.002;
				let t = (k * HOP + i) as f32 * std::f32::consts::TAU / 16000.;
				match k / 100 {
					0 => noise * 0.01,
					1 => fan,
					2 => (60. * t).sin() * 0.01,
					3 => {
						if k % 20 == 0 && i < 12 {
							noise * 0.25
						} else {
							0.
						}
					}
					_ => ((180. * t).sin() + 0.4 * (720. * t).sin()) * 0.002,
				}
			});
			a.push(&block, 1., |m| {
				if k % 100 > 8 {
					let open = m.vowels.iter().sum::<f32>();
					assert_eq!(open > 0.1, k >= 400, "{k} {open}");
				}
			});
		}
	}
	#[test]
	fn missing_device_stays_closed() {
		let mut mic = Microphone::default();
		assert!(mic.read(true).is_none() && mic.capture.is_none());
		mic.configure(Ok(Config {
			enabled: true,
			device: Some("UNA_missing_test_device_776175".into()),
			gain: f32::NAN,
		}));
		assert_eq!(mic.config.gain, 1.);
		assert!(mic.read(false).is_none() && mic.error.is_none());
		assert!(mic.read(true).is_none() && mic.error.is_some() && mic.capture.is_none());
		mic.configure(Ok(Config::default()));
		assert!(mic.status(true, || None).is_none());
	}
	#[test]
	#[ignore = "explicitly selected local input only"]
	fn input_probe() {
		let name = std::env::var("UNA_TEST_AUDIO_INPUT").unwrap_or_default();
		if name.is_empty() {
			for dev in cpal::default_host().input_devices().unwrap() {
				println!("{}", dev.name().unwrap());
			}
			return;
		}
		let mut mic = Microphone::default();
		for _ in 0..2 {
			mic.configure(Ok(Config {
				enabled: true,
				device: Some(name.clone()),
				gain: 1.,
			}));
			mic.read(true);
			std::thread::sleep(Duration::from_millis(350));
			assert!(mic.read(true).is_some(), "{:?}", mic.status(true, || None));
			mic.configure(Ok(Config::default()));
			assert!(mic.capture.is_none());
		}
	}
}
