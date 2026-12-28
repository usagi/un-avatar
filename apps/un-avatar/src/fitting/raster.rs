use super::*;
use glam::Mat3;
const W: usize = 760;
const H: usize = 660;
impl Editor {
	fn scale(&self) -> f32 {
		500. * self.zoom / self.scene.height
	}
	fn projected(&self) -> Vec<Vec3> {
		let mut points = self.scene.xyz.clone();
		for (i, k) in self.scene.keys.iter().enumerate() {
			let w = if self.comparing {
				k.auto
			} else {
				self.trial.filter(|t| t.0 == i).map_or(self.values[i], |t| t.1)
			};
			if w > 0 {
				for &(j, d) in &k.delta {
					points[j] += d * (w as f32 / 100.)
				}
			}
		}
		let transform = Mat3::from_diagonal(Vec3::new(1., -1., 1.) * self.scale()) * Mat3::from_rotation_y(self.angle);
		for p in &mut points {
			*p = transform * (*p - self.center) + Vec3::new(380., 330., 0.)
		}
		points
	}
	pub fn pick(&mut self, x: f32, y: f32) {
		self.hover(None);
		let xy = Vec2::new(x * W as f32, y * H as f32);
		let z = self.depth[(xy.y as usize).min(H - 1) * W + (xy.x as usize).min(W - 1)];
		let z = if z.is_finite() { z } else { 0. };
		self.point = Some(self.center + Mat3::from_rotation_y(-self.angle) * Vec3::new(xy.x - 380., 330. - xy.y, z) / self.scale());
		let points = self.projected();
		let transform = Mat3::from_diagonal(Vec3::new(1., -1., 1.) * self.scale()) * Mat3::from_rotation_y(self.angle);
		let mut ranked = Vec::new();
		for (i, k) in self.scene.keys.iter().enumerate() {
			let mut best = f32::MAX;
			let mut near = 0usize;
			let mut opposite = 0usize;
			let mut total = 0usize;
			for &(j, d) in &k.delta {
				let amt = d.length();
				if amt < 0.0006 {
					continue;
				}
				let delta = transform * d;
				total += 1;
				if (points[j].x - 380.) * (xy.x - 380.) < 0. && (points[j].x - xy.x).abs() > 30. {
					opposite += 1
				}
				for p in [points[j], points[j] - delta * (self.values[i] as f32 / 100.)] {
					let diff = p.truncate() - xy;
					let dist = (diff.length_squared() + ((p.z - z) * 0.21).powi(2)).sqrt();
					if dist < 20. {
						near += 1
					}
					best = best.min(dist + 8. / (1. + amt * 250.))
				}
			}
			// Prefer a local adjustment over a bilateral one at comparable distances.
			let rank = best - (near as f32).ln_1p().min(6.) + if self.zoom == 1. && opposite * 4 > total { 3. } else { 0. }
				- if k.auto > 0 { 4. } else { 0. };
			if rank < 25. {
				ranked.push((rank, i))
			}
		}
		ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
		self.near = ranked.into_iter().map(|r| r.1).collect();
		self.typing = false;
		self.search.clear();
		self.filter();
	}
	// Rasterize only on edit or view change, never in the stage redraw loop.
	pub(super) fn render(&mut self) {
		let points = self.projected();
		self.depth.fill(f32::NEG_INFINITY);
		let rgba = &mut self.picture.rgba;
		rgba.fill(0);
		for &([i, j, k], m) in &self.scene.tris {
			let [a, b, c] = [points[i], points[j], points[k]];
			let lo = a.min(b).min(c);
			let hi = a.max(b).max(c);
			let u = b - a;
			let v = c - a;
			let normal = u.cross(v);
			if normal.z.abs() < 1e-6 {
				continue;
			}
			let mat = &self.scene.materials[m];
			let shade = 0.78 + 0.22 * normal.normalize().z.abs();
			let inv = 1. / normal.z;
			for y in lo.y as usize..(hi.y.ceil() as usize).min(H) {
				for x in lo.x as usize..(hi.x.ceil() as usize).min(W) {
					let dx = x as f32 + 0.5 - a.x;
					let dy = y as f32 + 0.5 - a.y;
					let s = (dx * v.y - dy * v.x) * inv;
					let t = (dy * u.x - dx * u.y) * inv;
					if s < 0. || t < 0. || s + t > 1. {
						continue;
					}
					let z = a.z + s * u.z + t * v.z;
					let at = y * W + x;
					if z <= self.depth[at] {
						continue;
					}
					let px = if let Some(index) = mat.tex {
						let tex = &self.scene.images[index];
						let uv = &self.scene.uv;
						let q = uv[i] * (1. - s - t) + uv[j] * s + uv[k] * t;
						let col = |v: f32, size: u32| ((v.rem_euclid(1.) * size as f32) as u32).min(size - 1);
						tex.get_pixel(col(q.x, tex.width()), col(q.y, tex.height())).0
					} else {
						[255; 4]
					};
					if px[3] as f32 * mat.color[3] < mat.cutoff * 255. {
						continue;
					}
					self.depth[at] = z;
					for channel in 0..3 {
						rgba[4 * at + channel] = (px[channel] as f32 * mat.color[channel].sqrt() * shade) as u8
					}
					rgba[4 * at + 3] = 255;
				}
			}
		}
		if let Some((i, _)) = self.light {
			let key = &self.scene.keys[i];
			let shift = (if key.direction > 0 { 100. } else { 0. } - self.values[i] as f32) / 100.;
			let transform =
				Mat3::from_diagonal(Vec3::new(1., -1., 1.) * (500. * self.zoom / self.scene.height)) * Mat3::from_rotation_y(self.angle);
			for &(j, d) in &key.delta {
				if d.length_squared() < 3.6e-7 {
					continue;
				}
				let p = points[j] + transform * d * shift;
				for y in (p.y - 2.) as usize..((p.y + 3.) as usize).min(H) {
					for x in (p.x - 2.) as usize..((p.x + 3.) as usize).min(W) {
						let off = 4 * (y * W + x);
						rgba[off..off + 4].copy_from_slice(&[255, 190, 84, 210])
					}
				}
			}
		}
	}
}
