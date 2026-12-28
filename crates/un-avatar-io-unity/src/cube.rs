//! Reflection cubes, unrolled the way Unity unrolls one image into six faces.

use std::f32::consts::{PI, TAU};

use glam::{Vec3, Vec4};
use image::Rgba32FImage;
use rayon::prelude::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Layout {
	/// A mirror ball.
	Sphere,
	/// Longitude and latitude.
	Panorama,
}

/// `setting` is `generateCubemap` in Unity's import settings, where 6 means "find out".
pub fn layout(width: u32, height: u32, setting: i64) -> Option<Layout> {
	let shape = width as f32 / height as f32;
	match setting {
		1 => Some(Layout::Sphere),
		2 => Some(Layout::Panorama),
		6 if (shape - 1.0).abs() < 0.1 => Some(Layout::Sphere),
		6 if (shape - 2.0).abs() < 0.1 => Some(Layout::Panorama),
		_ => None,
	}
}

fn sample(image: &Rgba32FImage, u: f32, v: f32, wrap: bool) -> Vec4 {
	let (w, h) = (image.width() as i32, image.height() as i32);
	let (x, y) = (u * w as f32 - 0.5, v * h as f32 - 0.5);
	let (x0, y0) = (x.floor(), y.floor());
	let at = |dx: i32, dy: i32| {
		let px = x0 as i32 + dx;
		let px = if wrap { px.rem_euclid(w) } else { px.clamp(0, w - 1) };
		Vec4::from_array(image.get_pixel(px as u32, (y0 as i32 + dy).clamp(0, h - 1) as u32).0)
	};
	at(0, 0).lerp(at(1, 0), x - x0).lerp(at(0, 1).lerp(at(1, 1), x - x0), y - y0)
}

/// Six square faces side by side: +X, -X, +Y, -Y, +Z, -Z, each upside down as Unity keeps them.
pub fn strip(image: &Rgba32FImage, layout: Layout) -> Rgba32FImage {
	let side = (image.width() / 2).next_power_of_two().clamp(16, 1024);
	// Enough samples that a large source does not shimmer.
	let grid = (image.width().max(image.height()) / (side * 2)).clamp(1, 4);
	let mut out = Rgba32FImage::new(side * 6, side);
	out.par_chunks_exact_mut(side as usize * 24).enumerate().for_each(|(row, line)| {
		for (col, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
			let mut sum = Vec4::ZERO;
			for s in 0..grid * grid {
				let part = |i: usize, s: u32| (i as f32 + (s as f32 + 0.5) / grid as f32) / side as f32 * 2.0 - 1.0;
				let (x, y) = (part(col % side as usize, s % grid), part(row, s / grid));
				let d = match col / side as usize {
					0 => Vec3::new(1.0, y, -x),
					1 => Vec3::new(-1.0, y, x),
					2 => Vec3::new(x, 1.0, -y),
					3 => Vec3::new(x, -1.0, y),
					4 => Vec3::new(x, y, 1.0),
					_ => Vec3::new(-x, y, -1.0),
				}
				.normalize();
				sum += match layout {
					Layout::Panorama => sample(image, d.x.atan2(d.z) / TAU + 0.5, d.y.clamp(-1.0, 1.0).acos() / PI, true),
					Layout::Sphere => {
						let m = 2.0 * (d + Vec3::Z).length().max(1e-6);
						sample(image, d.x / m + 0.5, 0.5 - d.y / m, false)
					}
				};
			}
			*pixel = (sum / (grid * grid) as f32).to_array();
		}
	});
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	/// The pixel in the middle of each face looks straight along its axis.
	#[test]
	fn faces_look_along_their_axes() {
		let mut image = Rgba32FImage::new(64, 32);
		for (x, y, p) in image.enumerate_pixels_mut() {
			*p = image::Rgba([x as f32 / 64.0, y as f32 / 32.0, 0.0, 1.0]);
		}
		let out = strip(&image, Layout::Panorama);
		assert_eq!((out.width(), out.height()), (192, 32));
		let middle = |face: u32| out.get_pixel(face * 32 + 16, 16).0;
		assert!((middle(0)[0] - 0.75).abs() < 0.03);
		assert!((middle(1)[0] - 0.25).abs() < 0.03);
		assert!(middle(2)[1] < 0.05 && middle(3)[1] > 0.9);
		assert!((middle(4)[0] - 0.5).abs() < 0.03);
	}

	#[test]
	fn guesses_the_layout_from_the_shape() {
		assert_eq!(layout(167, 171, 6), Some(Layout::Sphere));
		assert_eq!(layout(2048, 1024, 6), Some(Layout::Panorama));
		assert_eq!(layout(1536, 256, 6), None);
	}
}
