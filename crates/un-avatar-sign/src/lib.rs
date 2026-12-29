//! Bounded wardrobe media. Decode off the render thread.
use image::{AnimationDecoder, ImageDecoder, RgbaImage};
use std::{
	io::{Cursor, Read},
	path::Path,
	sync::Arc,
	time::Duration,
};
#[cfg(all(windows, target_arch = "x86_64"))]
pub mod decoder;
mod video;
pub use video::available;

#[derive(Debug)]
pub struct Clip {
	frames: Vec<(Duration, Arc<RgbaImage>)>,
	pub audio: Arc<Vec<f32>>,
	pub wait: bool,
	pub volume: u8,
}
impl Clip {
	pub fn duration(&self) -> Duration {
		self.frames.last().map(|f| f.0).unwrap_or_default()
	}
	pub fn animated(&self) -> bool {
		self.frames.len() > 1 || !self.audio.is_empty()
	}
	pub fn holding(&self, elapsed: Duration) -> bool {
		self.wait && self.animated() && elapsed < self.duration()
	}
	pub fn frame(&self, elapsed: Duration) -> &Arc<RgbaImage> {
		let t = elapsed.as_nanos() % self.duration().as_nanos();
		&self.frames[self.frames.partition_point(|f| f.0.as_nanos() <= t)].1
	}
	fn add(&mut self, mut pixels: RgbaImage, delay: Duration) -> Result<(), String> {
		let end = self.duration() + delay.max(Duration::from_millis(10));
		if end > Duration::from_millis(10001) || self.frames.len() >= 300 {
			return Err("maximum 10 seconds / 300 frames".into());
		}
		for px in pixels.pixels_mut() {
			let a = u16::from(px[3]);
			for v in &mut px.0[..3] {
				*v = ((u16::from(*v) * a + 127) / 255) as u8;
			}
		}
		let limit = if delay == Duration::ZERO { 512 } else { 320 };
		if pixels.width().max(pixels.height()) > limit {
			pixels = image::DynamicImage::ImageRgba8(pixels).thumbnail(limit, limit).into_rgba8();
		}
		self.frames.push((end, Arc::new(pixels)));
		Ok(())
	}
	fn decode(&mut self, frames: image::Frames<'_>) -> Result<(), String> {
		for frame in frames {
			let f = frame.map_err(|e| e.to_string())?;
			let (n, d) = f.delay().numer_denom_ms();
			self.add(
				f.into_buffer(),
				Duration::from_secs_f64(n as f64 / d.max(1) as f64 / 1000.).max(Duration::from_millis(10)),
			)?;
		}
		Ok(())
	}
}
pub fn load(path: &Path, wait: bool, volume: u8) -> Result<Clip, String> {
	let name = path.to_str().ok_or("invalid path")?;
	if !path.is_absolute() || name.starts_with(r"\\") || name.starts_with("//") {
		return Err("expected a local file".into());
	}
	let ext = path.extension().and_then(|v| v.to_str()).unwrap_or("").to_ascii_lowercase();
	let movie = matches!(ext.as_str(), "mp4" | "webm");
	let max = if movie { 64 } else { 16 } * 1024 * 1024;
	let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
	if !file.metadata().is_ok_and(|m| m.is_file() && m.len() <= max) {
		return Err("invalid size".into());
	}
	let mut bytes = Vec::new();
	if !movie {
		file.take(max + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
		if bytes.len() as u64 > max {
			return Err("too large".into());
		}
	}
	let mut clip = Clip {
		frames: vec![],
		audio: Arc::default(),
		wait,
		volume: volume.min(100),
	};
	if movie {
		video::decode(&mut clip, path, &ext)?;
	} else {
		let mut limits = image::Limits::default();
		limits.max_image_width = Some(4096);
		limits.max_image_height = Some(4096);
		limits.max_alloc = Some(160 * 1024 * 1024);
		let src = Cursor::new(bytes);
		let err = |e: image::ImageError| e.to_string();
		use image::codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder};
		match ext.as_str() {
			"png" | "apng" => {
				let dec = PngDecoder::with_limits(src, limits).map_err(err)?;
				if dec.is_apng().map_err(err)? {
					clip.decode(dec.apng().map_err(err)?.into_frames())?
				} else {
					clip.add(image::DynamicImage::from_decoder(dec).map_err(err)?.into_rgba8(), Duration::ZERO)?;
				}
			}
			"gif" => {
				let mut dec = GifDecoder::new(src).map_err(err)?;
				dec.set_limits(limits).map_err(err)?;
				clip.decode(dec.into_frames())?
			}
			"webp" => {
				let mut dec = WebPDecoder::new(src).map_err(err)?;
				dec.set_limits(limits).map_err(err)?;
				if dec.has_animation() {
					clip.decode(dec.into_frames())?
				} else {
					clip.add(image::DynamicImage::from_decoder(dec).map_err(err)?.into_rgba8(), Duration::ZERO)?;
				}
			}
			_ => return Err("unsupported media".into()),
		}
	}
	if !clip.frames.iter().any(|f| f.1.pixels().any(|p| p[3] != 0)) {
		return Err("empty sign".into());
	}
	Ok(clip)
}

#[test]
fn first_cycle_and_static_sign() {
	let mut clip = Clip {
		frames: vec![],
		audio: Arc::default(),
		wait: true,
		volume: 100,
	};
	let delay = Duration::from_millis(100);
	clip.add(RgbaImage::new(1, 1), delay).unwrap();
	assert!(!clip.holding(Duration::ZERO));
	clip.add(RgbaImage::new(2, 1), delay).unwrap();
	assert!(clip.holding(delay));
	assert_eq!(clip.frame(delay).width(), 2);
	assert!(!clip.holding(delay * 2));
	assert_eq!(clip.frame(delay * 2).width(), 1);
	clip.wait = false;
	assert!(!clip.holding(delay));
	assert!(clip.add(RgbaImage::new(1, 1), Duration::from_secs(11)).is_err());
}
