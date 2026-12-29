//! A one-shot voice owned by the current wardrobe transition.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::{
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	time::{Duration, Instant},
};

pub struct Voice(Arc<AtomicBool>);
impl Drop for Voice {
	fn drop(&mut self) {
		self.0.store(true, Ordering::Release);
	}
}
impl Voice {
	pub fn start(clip: &un_avatar_sign::Clip, offset: Duration) -> Self {
		let flag = Arc::new(AtomicBool::new(false));
		let stop = flag.clone();
		let cancel = stop.clone();
		let samples = clip.audio.clone();
		let gain = clip.volume as f32 / 100.;
		let origin = Instant::now();
		std::thread::spawn(move || {
			let play = || -> Result<(), Box<dyn std::error::Error>> {
				let device = cpal::default_host().default_output_device().ok_or("no output device")?;
				let config = device.default_output_config()?;
				let rate = config.sample_rate().0 as f64;
				let channels = config.channels() as usize;
				let length = samples.len() as f64 / 96000.;
				let mut pos = (offset + origin.elapsed()).as_secs_f64() * 48000.;
				let mut fade = 1.0f32;
				let fill = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
					mix(data, channels, rate, &samples, gain, &cancel, &mut pos, &mut fade);
				};
				if stop.load(Ordering::Acquire) {
					return Ok(());
				}
				let stream = device.build_output_stream(&config.config(), fill, |e| eprintln!("wardrobe audio: {e}"), None)?;
				stream.play()?;
				while !stop.load(Ordering::Acquire) && (origin.elapsed() + offset).as_secs_f64() < length {
					std::thread::sleep(Duration::from_millis(10));
				}
				std::thread::sleep(Duration::from_millis(130));
				Ok(())
			};
			if let Err(e) = play() {
				eprintln!("wardrobe audio: {e}")
			}
		});
		Self(flag)
	}
}

#[allow(clippy::too_many_arguments)]
fn mix(data: &mut [f32], channels: usize, rate: f64, samples: &[f32], gain: f32, cancel: &AtomicBool, pos: &mut f64, fade: &mut f32) {
	for out in data.chunks_mut(channels) {
		let i = *pos as usize * 2;
		if cancel.load(Ordering::Acquire) {
			*fade = (*fade - 1. / (rate as f32 * 0.08)).max(0.);
		}
		out.fill(0.);
		if let Some(pair) = samples.get(i..i + 2) {
			let level = gain * *fade * ((samples.len() - i) as f32 / 1920.).min(1.);
			out[0] = if channels == 1 {
				(pair[0] + pair[1]) * 0.5 * level
			} else {
				pair[0] * level
			};
			if channels > 1 {
				out[1] = pair[1] * level;
			}
		}
		*pos += 48000. / rate;
	}
}
#[test]
fn voice_plays_once_and_fades_when_cancelled() {
	let cancel = AtomicBool::new(false);
	let mut pos = 0.;
	let mut fade = 1.;
	let mut output = vec![0.; 9602];
	let samples = vec![1.; 9600];
	mix(&mut output, 2, 48000., &samples, 0.25, &cancel, &mut pos, &mut fade);
	assert_eq!(output[0], 0.25);
	assert_eq!(output[9600], 0.);
	cancel.store(true, Ordering::Release);
	pos = 0.;
	mix(&mut output, 2, 48000., &samples, 1., &cancel, &mut pos, &mut fade);
	assert!(output[0] > 0.99 && output[4000] < 0.5 && output[8000] == 0.);
}
