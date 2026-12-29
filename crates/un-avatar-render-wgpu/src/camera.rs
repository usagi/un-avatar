use glam::Vec3;

#[derive(Clone, Copy, Debug)]
pub(crate) struct OrbitCamera {
	pub(crate) target: Vec3,
	pub(crate) longitude: f32,
	pub(crate) latitude: f32,
	pub(crate) radius: f32,
	/// 対角画角（度）。35mm 換算で言う焦点距離 35mm = 約 63.45°。`GpuState::set_camera_fov` で変更可能。
	pub(crate) diagonal_fov_deg: f32,
}

const INITIAL_CAMERA_TARGET: Vec3 = Vec3::new(0.0, 1.05, 0.0);
const INITIAL_CAMERA_POS_POSITIVE_Z: Vec3 = Vec3::new(0.0, 1.55, 2.85);
/// フルサイズ換算 36×24mm に焦点距離 35mm のレンズを載せたときの対角画角（度）。
/// 35mm 相当の代表的な「自然な広角」値。
pub(crate) const DEFAULT_DIAGONAL_FOV_DEG: f32 = 63.4548;
/// 対角画角のサポート範囲。あまりに狭い・広い値を許すと数値不安定や逆視点になるので clamp。
pub(crate) const MIN_DIAGONAL_FOV_DEG: f32 = 1.0;
pub(crate) const MAX_DIAGONAL_FOV_DEG: f32 = 160.0;

impl Default for OrbitCamera {
	fn default() -> Self {
		let target = INITIAL_CAMERA_TARGET;
		let initial_pos = INITIAL_CAMERA_POS_POSITIVE_Z;
		let offset = initial_pos - target;
		let radius = offset.length().max(0.1);
		let latitude = (offset.y / radius).asin();
		let longitude = offset.x.atan2(-offset.z);
		Self {
			target,
			longitude,
			latitude,
			radius,
			diagonal_fov_deg: DEFAULT_DIAGONAL_FOV_DEG,
		}
	}
}

impl OrbitCamera {
	const MIN_LATITUDE: f32 = -1.52;
	const MAX_LATITUDE: f32 = 1.52;
	const MIN_RADIUS: f32 = 0.03;
	const MAX_RADIUS: f32 = 30.0;

	pub(crate) fn position(self) -> Vec3 {
		let cos_lat = self.latitude.cos();
		let offset = Vec3::new(
			self.radius * cos_lat * self.longitude.sin(),
			self.radius * self.latitude.sin(),
			-self.radius * cos_lat * self.longitude.cos(),
		);
		self.target + offset
	}

	pub(crate) fn orbit(&mut self, delta_longitude: f32, delta_latitude: f32) {
		self.longitude += delta_longitude;
		self.latitude = (self.latitude + delta_latitude).clamp(Self::MIN_LATITUDE, Self::MAX_LATITUDE);
	}

	pub(crate) fn set_orbit(&mut self, longitude: Option<f32>, latitude: Option<f32>, radius: Option<f32>) {
		if let Some(longitude) = longitude {
			self.longitude = longitude;
		}
		if let Some(latitude) = latitude {
			self.latitude = latitude.clamp(Self::MIN_LATITUDE, Self::MAX_LATITUDE);
		}
		if let Some(radius) = radius {
			self.radius = radius.clamp(Self::MIN_RADIUS, Self::MAX_RADIUS);
		}
	}

	pub(crate) fn zoom(&mut self, wheel_positive_units: f32) {
		self.radius =
			(self.radius * (-wheel_positive_units * unuit::controls::ZOOM_PER_NOTCH).exp()).clamp(Self::MIN_RADIUS, Self::MAX_RADIUS);
	}

	/// カメラから見た right/up 方向に target を平行移動（パン）する。
	/// `screen_dx` / `screen_dy` は画面ピクセル基準で、x はカーソルの右方向、y はカーソルの下方向を正とする。
	/// パン速度は radius にスケールするので、寄っている時は細かく、引いている時は大きく動く。
	pub(crate) fn pan(&mut self, screen_dx: f32, screen_dy: f32) {
		if screen_dx == 0.0 && screen_dy == 0.0 {
			return;
		}
		let pos = self.position();
		let forward = (self.target - pos).normalize_or_zero();
		if forward.length_squared() < 1e-6 {
			return;
		}
		let world_up = Vec3::Y;
		let right = forward.cross(world_up).normalize_or_zero();
		if right.length_squared() < 1e-6 {
			return;
		}
		let up = right.cross(forward).normalize_or_zero();
		// 1080p で半画面ドラッグするとちょうど対象モデル幅程度動くくらいの感度。
		let scale = self.radius * 0.0015;
		self.target += -right * screen_dx * scale + up * screen_dy * scale;
	}

	/// orbit (longitude/latitude) のみを default に戻し、target/radius は保持する。
	pub(crate) fn reset_rotation(&mut self) {
		let def = OrbitCamera::default();
		self.longitude = def.longitude;
		self.latitude = def.latitude;
	}

	/// target（pan 位置）のみを default に戻す。orbit/radius/FOV は保持する。
	/// ミドルダブルクリックでパン操作だけリセットしたい用途。
	#[allow(dead_code)]
	pub(crate) fn reset_pan(&mut self) {
		self.reset_pan_to(INITIAL_CAMERA_TARGET);
	}

	pub(crate) fn reset_pan_to(&mut self, default_target: Vec3) {
		self.target = default_target;
	}

	/// ロード済みシーンのワールド空間 AABB に応じた初期カメラを算出する。
	/// 退化・極小・非有限の境界では `None` を返す。
	pub(crate) fn framed_for_bounds(min: Vec3, max: Vec3, aspect_wh: f32, diagonal_fov_deg: f32) -> Option<Self> {
		if !min.is_finite() || !max.is_finite() {
			return None;
		}
		if max.x < min.x || max.y < min.y || max.z < min.z {
			return None;
		}
		let size = max - min;
		let height = size.y;
		if !height.is_finite() || height < 0.02 || height > 50.0 {
			return None;
		}
		let aspect = if aspect_wh.is_finite() && aspect_wh > 0.1 {
			aspect_wh.clamp(0.25, 4.0)
		} else {
			16.0 / 9.0
		};
		let fov_diag = if diagonal_fov_deg.is_finite() {
			diagonal_fov_deg.clamp(MIN_DIAGONAL_FOV_DEG, MAX_DIAGONAL_FOV_DEG)
		} else {
			DEFAULT_DIAGONAL_FOV_DEG
		};
		let t_diag = (fov_diag.to_radians() * 0.5).tan();
		let tan_half_fovy = (t_diag / (1.0 + aspect * aspect).sqrt()).max(1e-3);
		let tan_half_fovx = (tan_half_fovy * aspect).max(1e-3);
		let target = Vec3::new((min.x + max.x) * 0.5, min.y + height * 0.54, (min.z + max.z) * 0.5);
		// Cap horizontal span so ultra-wide T-pose outstretched arms don't push the camera too far back.
		let span_x = size.x.min(height * 1.35);
		let r_v = (height * 0.5) / (tan_half_fovy * 0.80);
		let r_h = (span_x * 0.5) / (tan_half_fovx * 0.84);
		let radius = (r_v.max(r_h) + size.z * 0.35).clamp(Self::MIN_RADIUS, Self::MAX_RADIUS);
		let def = Self::default();
		Some(Self {
			target,
			longitude: def.longitude,
			latitude: def.latitude,
			radius,
			diagonal_fov_deg: fov_diag,
		})
	}

	/// 高さ `bottom..top` が画面の縦に収まる距離まで寄る。向きの左右はそのまま、上下は正面へ戻す。
	pub(crate) fn frame_heights(&mut self, x: f32, z: f32, (bottom, top): (f32, f32), aspect_wh: f32) {
		let aspect = if aspect_wh.is_finite() {
			aspect_wh.clamp(0.25, 4.0)
		} else {
			16.0 / 9.0
		};
		let half_diagonal = (self.diagonal_fov_deg.to_radians() * 0.5).tan();
		let half_vertical = (half_diagonal / (1.0 + aspect * aspect).sqrt()).max(1e-3);
		self.target = Vec3::new(x, (bottom + top) * 0.5, z);
		self.latitude = 0.05;
		self.radius = ((top - bottom) * 0.5 / (half_vertical * 0.92)).clamp(Self::MIN_RADIUS, Self::MAX_RADIUS);
	}

	/// 対角画角を設定する（範囲外は clamp）。
	pub(crate) fn set_diagonal_fov_deg(&mut self, deg: f32) {
		if deg.is_finite() {
			self.diagonal_fov_deg = deg.clamp(MIN_DIAGONAL_FOV_DEG, MAX_DIAGONAL_FOV_DEG);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn default_orbit_camera_starts_on_positive_z_side() {
		let camera = OrbitCamera::default();
		let pos = camera.position();
		assert!(pos.z > camera.target.z);
		assert!(pos.abs_diff_eq(INITIAL_CAMERA_POS_POSITIVE_Z, 1e-5));
	}

	#[test]
	fn orbit_camera_allows_close_small_prop_inspection() {
		let mut camera = OrbitCamera::default();
		camera.set_orbit(None, None, Some(0.01));
		assert_eq!(camera.radius, OrbitCamera::MIN_RADIUS);

		camera.radius = 0.05;
		camera.zoom(10.0);
		assert_eq!(camera.radius, OrbitCamera::MIN_RADIUS);
	}

	#[test]
	fn framed_for_bounds_scales_across_pika_rabbit_and_human() {
		let aspect = 16.0 / 9.0;
		let fov = DEFAULT_DIAGONAL_FOV_DEG;

		let pika =
			OrbitCamera::framed_for_bounds(Vec3::new(-0.08, 0.0, -0.05), Vec3::new(0.08, 0.18, 0.05), aspect, fov).expect("pika bounds");
		assert!((pika.target.y - 0.18 * 0.54).abs() < 1e-4);
		assert!(pika.radius > 0.25 && pika.radius < 0.55, "pika r={}", pika.radius);

		let rabbit =
			OrbitCamera::framed_for_bounds(Vec3::new(-0.35, 0.0, -0.15), Vec3::new(0.35, 0.70, 0.15), aspect, fov).expect("rabbit bounds");
		assert!((rabbit.target.y - 0.70 * 0.54).abs() < 1e-4);
		assert!(rabbit.radius > 1.1 && rabbit.radius < 1.8, "rabbit r={}", rabbit.radius);

		let human =
			OrbitCamera::framed_for_bounds(Vec3::new(-0.80, 0.0, -0.20), Vec3::new(0.80, 1.60, 0.20), aspect, fov).expect("human bounds");
		assert!((human.target.y - 1.60 * 0.54).abs() < 1e-4);
		assert!(human.radius > 2.6 && human.radius < 3.8, "human r={}", human.radius);

		assert!(OrbitCamera::framed_for_bounds(Vec3::ZERO, Vec3::new(0.01, 0.01, 0.01), aspect, fov).is_none());
		assert!(OrbitCamera::framed_for_bounds(Vec3::new(0.0, f32::NAN, 0.0), Vec3::ONE, aspect, fov).is_none());
		assert!(OrbitCamera::framed_for_bounds(Vec3::ONE, Vec3::ZERO, aspect, fov).is_none());
		assert!(OrbitCamera::framed_for_bounds(Vec3::ZERO, Vec3::new(1.0, 100.0, 1.0), aspect, fov).is_none());
	}
}
