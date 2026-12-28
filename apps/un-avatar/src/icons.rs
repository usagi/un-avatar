//! Vector icon renderer, embedded brand artwork cache, and warm USAGI.NETWORK cosmic horizon motif.


const BRAND_PNG: &[u8] = include_bytes!("../../../assets/brand/un-avatar-artwork-supervisor.png");

/// Cached downsampled brand artwork ready for crisp, fast `Canvas::blit_rgba`.
pub struct BrandArt {
	pub width: usize,
	pub height: usize,
	pub rgba: Vec<u8>,
}

impl BrandArt {
	pub fn load() -> Option<Self> {
		let decoder = png::Decoder::new(std::io::Cursor::new(BRAND_PNG));
		let mut reader = decoder.read_info().ok()?;
		let mut buf = vec![0; reader.output_buffer_size()?];
		let info = reader.next_frame(&mut buf).ok()?;
		let raw = &buf[..info.buffer_size()];
		let src_w = info.width as usize;
		let src_h = info.height as usize;

		let mut src_rgba = Vec::with_capacity(src_w * src_h * 4);
		match info.color_type {
			png::ColorType::Rgba => src_rgba.extend_from_slice(raw),
			png::ColorType::Rgb => {
				for px in raw.chunks_exact(3) {
					src_rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
				}
			}
			png::ColorType::GrayscaleAlpha => {
				for px in raw.chunks_exact(2) {
					src_rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
				}
			}
			png::ColorType::Grayscale => {
				for &g in raw {
					src_rgba.extend_from_slice(&[g, g, g, 255]);
				}
			}
			_ => return None,
		}

		let target = 128usize;
		let rgba = downsample_area(&src_rgba, src_w, src_h, target, target);
		Some(Self {
			width: target,
			height: target,
			rgba,
		})
	}
}

fn downsample_area(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> Vec<u8> {
	let mut out = vec![0u8; dw * dh * 4];
	for y in 0..dh {
		let sy0 = y * sh / dh;
		let sy1 = ((y + 1) * sh / dh).max(sy0 + 1).min(sh);
		for x in 0..dw {
			let sx0 = x * sw / dw;
			let sx1 = ((x + 1) * sw / dw).max(sx0 + 1).min(sw);
			let mut r = 0f32;
			let mut g = 0f32;
			let mut b = 0f32;
			let mut a = 0f32;
			let mut n = 0f32;
			for sy in sy0..sy1 {
				for sx in sx0..sx1 {
					let i = (sy * sw + sx) * 4;
					let pa = src[i + 3] as f32 / 255.;
					r += src[i] as f32 * pa;
					g += src[i + 1] as f32 * pa;
					b += src[i + 2] as f32 * pa;
					a += pa;
					n += 1.;
				}
			}
			let di = (y * dw + x) * 4;
			if a > 1e-5 {
				out[di] = (r / a).round().clamp(0., 255.) as u8;
				out[di + 1] = (g / a).round().clamp(0., 255.) as u8;
				out[di + 2] = (b / a).round().clamp(0., 255.) as u8;
				out[di + 3] = ((a / n) * 255.).round().clamp(0., 255.) as u8;
			}
		}
	}
	out
}
