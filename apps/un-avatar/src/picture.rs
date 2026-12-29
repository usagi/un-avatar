//! レンダラーから届く「いまの姿」を、舞台に描ける形にする。

/// 舞台に立つ1人の絵。周りの何もない所は切り落としてある。
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
	pub canvas: (u32, u32),
	pub origin: (u32, u32),
	pub size: (u32, u32),
	/// 透過と色を分けた RGBA。
	pub rgba: Vec<u8>,
}

const MAGIC: &[u8; 4] = b"UNP1";
const HEAD: usize = 28;

impl Picture {
	/// `un-avatar-renderer` の `preview` を読む。長さや大きさが合わなければ使わない。
	pub fn decode(bytes: &[u8]) -> Option<Self> {
		let mut picture = Self::decode_raw(bytes)?;
		picture.soften_cut();
		Some(picture)
	}
	pub fn decode_raw(bytes: &[u8]) -> Option<Self> {
		if bytes.len() < HEAD || &bytes[..4] != MAGIC {
			return None;
		}
		let value = |i: usize| u32::from_le_bytes(bytes[4 + i * 4..8 + i * 4].try_into().expect("four bytes"));
		let (canvas, origin, size) = ((value(0), value(1)), (value(2), value(3)), (value(4), value(5)));
		let inside = |at: u32, len: u32, all: u32| at.checked_add(len).is_some_and(|end| end <= all);
		if canvas.0 > 4096 || canvas.1 > 4096 || size.0 == 0 || size.1 == 0 {
			return None;
		}
		if !inside(origin.0, size.0, canvas.0) || !inside(origin.1, size.1, canvas.1) {
			return None;
		}
		if bytes.len() != HEAD + size.0 as usize * size.1 as usize * 4 {
			return None;
		}
		let mut picture = Self {
			canvas,
			origin,
			size,
			rgba: bytes[HEAD..].to_vec(),
		};
		picture.separate_alpha();
		Some(picture)
	}

	/// 輪郭の画素は、黒い背景と混ざった色で届く。混ざる前の色へ戻す。
	fn separate_alpha(&mut self) {
		// 透過度は8ビット。レンダラーごと、画素ごとに同じべき乗を繰り返さない。
		static GAINS: std::sync::LazyLock<[f32; 256]> =
			std::sync::LazyLock::new(|| std::array::from_fn(|alpha| (255.0 / alpha.max(1) as f32).powf(1.0 / 2.2)));
		let gains = &*GAINS;
		for px in self.rgba.chunks_exact_mut(4) {
			let alpha = px[3];
			if alpha == 0 || alpha == 255 {
				continue;
			}
			// 混ざるのは光の量なので、明るさの曲線を外してから割る。
			let gain = gains[usize::from(alpha)];
			for c in &mut px[..3] {
				*c = (f32::from(*c) * gain).min(255.0) as u8;
			}
		}
	}

	/// 映す範囲の下で体が切れている時は、切り口をぼかして床になじませる。
	fn soften_cut(&mut self) {
		if self.origin.1 + self.size.1 < self.canvas.1 {
			return;
		}
		let (w, h) = (self.size.0 as usize, self.size.1 as usize);
		let fade = (h / 6).max(1);
		for y in h - fade..h {
			let keep = (h - y) as f32 / fade as f32;
			for px in self.rgba[y * w * 4..(y + 1) * w * 4].chunks_exact_mut(4) {
				px[3] = (f32::from(px[3]) * keep) as u8;
			}
		}
	}
}

/// 人物の占める範囲（`canvas` に対する割合）。身ぶりのたびに大きさが揺れないよう、広がりはすぐ、縮みはゆっくり追う。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
	pub x0: f32,
	pub y0: f32,
	pub x1: f32,
	pub y1: f32,
}

impl Extent {
	pub fn of(p: &Picture) -> Self {
		let (w, h) = (p.canvas.0 as f32, p.canvas.1 as f32);
		Self {
			x0: p.origin.0 as f32 / w,
			y0: p.origin.1 as f32 / h,
			x1: (p.origin.0 + p.size.0) as f32 / w,
			y1: (p.origin.1 + p.size.1) as f32 / h,
		}
	}

	pub fn follow(self, next: Self) -> Self {
		// 構図が変わった時は、すぐ合わせる。
		let change = (self.x1 - self.x0) * (self.y1 - self.y0) / ((next.x1 - next.x0) * (next.y1 - next.y0)).max(1e-4);
		if !(0.4..2.2).contains(&change) {
			return next;
		}
		let slow = |old: f32, new: f32, outward: bool| if outward { new } else { old + (new - old) * 0.06 };
		Self {
			x0: slow(self.x0, next.x0, next.x0 < self.x0),
			y0: slow(self.y0, next.y0, next.y0 < self.y0),
			x1: slow(self.x1, next.x1, next.x1 > self.x1),
			y1: slow(self.y1, next.y1, next.y1 > self.y1),
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	pub fn encode(canvas: (u32, u32), origin: (u32, u32), size: (u32, u32), rgba: &[u8]) -> Vec<u8> {
		let mut out = MAGIC.to_vec();
		for v in [canvas.0, canvas.1, origin.0, origin.1, size.0, size.1] {
			out.extend_from_slice(&v.to_le_bytes());
		}
		out.extend_from_slice(rgba);
		out
	}

	#[test]
	fn alpha_table_preserves_every_channel_value() {
		let mut rgba = Vec::new();
		for alpha in 0..=255u8 {
			for c in 0..=255u8 {
				rgba.extend([c, c, c, alpha]);
			}
		}
		let p = Picture::decode(&encode((256, 257), (0, 0), (256, 256), &rgba)).unwrap();
		for (src, dst) in rgba.chunks_exact(4).zip(p.rgba.chunks_exact(4)) {
			let alpha = src[3];
			let c = match alpha {
				0 | 255 => src[0],
				_ => (f32::from(src[0]) * (255.0 / f32::from(alpha)).powf(1.0 / 2.2)).min(255.) as u8,
			};
			assert_eq!(dst, [c, c, c, alpha]);
		}
	}

	#[test]
	fn broken_pictures_are_refused() {
		let good = encode((8, 8), (1, 1), (2, 1), &[1, 2, 3, 255, 0, 0, 0, 0]);
		assert_eq!(Picture::decode(&good).unwrap().rgba[..4], [1, 2, 3, 255]);
		assert!(Picture::decode(&good[..good.len() - 1]).is_none());
		assert!(Picture::decode(b"PNG").is_none());
		assert!(Picture::decode(&encode((8, 8), (7, 0), (2, 1), &[0; 8])).is_none());
		assert!(Picture::decode(&encode((8, 8), (u32::MAX, 0), (2, 1), &[0; 8])).is_none());
		assert!(Picture::decode(&encode((8, 8), (0, 0), (0, 0), &[])).is_none());
	}

	#[test]
	fn edges_get_their_colour_back_and_a_cut_body_fades() {
		let edge = Picture::decode(&encode((4, 8), (0, 0), (1, 1), &[93, 0, 0, 128])).unwrap();
		assert!(edge.rgba[0] > 120 && edge.rgba[3] == 128);
		let cut = Picture::decode(&encode((1, 12), (0, 0), (1, 12), &[200; 48])).unwrap();
		assert!(cut.rgba[3] == 200 && cut.rgba[47] < 110);
		let whole = Picture::decode(&encode((1, 13), (0, 0), (1, 12), &[200; 48])).unwrap();
		assert_eq!(whole.rgba[47], 200);
	}

	#[test]
	fn the_figure_does_not_pump_when_it_moves() {
		let still = Extent {
			x0: 0.3,
			y0: 0.1,
			x1: 0.7,
			y1: 0.9,
		};
		let wide = still.follow(Extent { x0: 0.2, ..still });
		assert_eq!(wide.x0, 0.2);
		let back = wide.follow(still);
		assert!(back.x0 > 0.2 && back.x0 < 0.22);
		let face = Extent {
			x0: 0.0,
			y0: 0.0,
			x1: 1.0,
			y1: 1.0,
		};
		assert_eq!(still.follow(face), face);
	}
}
