//! 管理画面に見せる「いまの姿」。
//!
//! 頼まれている間だけ、いまの構図のまま小さく描いて送る。頼む側は期限が切れる前に更新し続けるので、
//! 管理画面が閉じたり固まったりすれば自動で止まる。描画の流れは GPU の読み戻しを待たない。

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

/// 頼まれてから、この時間だけ送る。
pub(crate) const PREVIEW_LEASE: Duration = Duration::from_secs(4);
const PREVIEW_MIN_SIZE: u32 = 64;
const PREVIEW_MAX_SIZE: u32 = 1080;
const PREVIEW_MAGIC: &[u8; 4] = b"UNP1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PreviewRequest {
	pub(crate) max_width: u32,
	pub(crate) max_height: u32,
	pub(crate) interval: Duration,
}

impl PreviewRequest {
	pub(crate) fn new(max_width: u32, max_height: u32, interval_ms: u32) -> Self {
		Self {
			max_width: max_width.clamp(PREVIEW_MIN_SIZE, PREVIEW_MAX_SIZE),
			max_height: max_height.clamp(PREVIEW_MIN_SIZE, PREVIEW_MAX_SIZE),
			interval: Duration::from_millis(u64::from(interval_ms.clamp(66, 5_000))),
		}
	}
}

/// 頼みの期限と、次に描く時刻。
#[derive(Clone, Copy, Debug)]
pub(crate) struct PreviewLease {
	pub(crate) request: PreviewRequest,
	until: Instant,
	next: Instant,
}

impl PreviewLease {
	pub(crate) fn renew(previous: Option<Self>, request: PreviewRequest, now: Instant) -> Self {
		let next = previous.map_or(now, |lease| lease.next.min(now + request.interval));
		Self {
			request,
			until: now + PREVIEW_LEASE,
			next,
		}
	}

	pub(crate) fn expired(&self, now: Instant) -> bool {
		now >= self.until
	}

	/// 描く時刻が来ていれば、次の時刻へ進める。
	pub(crate) fn take_turn(&mut self, now: Instant) -> bool {
		if now < self.next {
			return false;
		}
		self.next = now + self.request.interval;
		true
	}
}

/// 元の縦横比を保って、枠に収まる大きさ。元より大きくはしない。
pub(crate) fn fit_within(source: (u32, u32), max: (u32, u32)) -> (u32, u32) {
	let (w, h) = (source.0.max(1) as f32, source.1.max(1) as f32);
	let scale = (max.0 as f32 / w).min(max.1 as f32 / h).min(1.0);
	(((w * scale).round() as u32).max(1), ((h * scale).round() as u32).max(1))
}

/// 絵のある所だけを切り出した1枚。`canvas` は切り出す前の大きさ。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PreviewImage {
	pub(crate) canvas: (u32, u32),
	pub(crate) origin: (u32, u32),
	pub(crate) size: (u32, u32),
	pub(crate) rgba: Vec<u8>,
}

impl PreviewImage {
	/// 読み戻した画素から作る。`bgra` は並びが BGRA であること。
	pub(crate) fn crop(canvas: (u32, u32), pixels: &[u8], row_bytes: usize, bgra: bool) -> Self {
		let (w, h) = (canvas.0 as usize, canvas.1 as usize);
		let row = |y: usize| &pixels[y * row_bytes..y * row_bytes + w * 4];
		let (mut x0, mut x1, mut y0, mut y1) = (w, 0, h, 0);
		for y in 0..h {
			let line = row(y);
			let mut shown = line.chunks_exact(4).enumerate().filter(|(_, px)| px[3] > 3).map(|(x, _)| x);
			if let Some(first) = shown.next() {
				let last = shown.next_back().unwrap_or(first);
				(x0, x1) = (x0.min(first), x1.max(last + 1));
				(y0, y1) = (y0.min(y), y + 1);
			}
		}
		if x1 <= x0 {
			return Self {
				canvas,
				origin: (0, 0),
				size: (0, 0),
				rgba: Vec::new(),
			};
		}
		let mut rgba = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
		for y in y0..y1 {
			for px in row(y)[x0 * 4..x1 * 4].chunks_exact(4) {
				rgba.extend_from_slice(&if bgra {
					[px[2], px[1], px[0], px[3]]
				} else {
					[px[0], px[1], px[2], px[3]]
				});
			}
		}
		Self {
			canvas,
			origin: (x0 as u32, y0 as u32),
			size: ((x1 - x0) as u32, (y1 - y0) as u32),
			rgba,
		}
	}

	/// 目印 4 バイト、`canvas` `origin` `size` の順に u32 LE を6つ、続けて RGBA。
	pub(crate) fn encode(&self) -> Vec<u8> {
		let mut out = Vec::with_capacity(28 + self.rgba.len());
		out.extend_from_slice(PREVIEW_MAGIC);
		for value in [self.canvas.0, self.canvas.1, self.origin.0, self.origin.1, self.size.0, self.size.1] {
			out.extend_from_slice(&value.to_le_bytes());
		}
		out.extend_from_slice(&self.rgba);
		out
	}
}

/// 読み戻しの進み具合。GPU の完了通知から書き込まれる。
#[derive(Clone, Default)]
pub(crate) struct ReadbackState(Arc<AtomicU8>);

impl ReadbackState {
	pub(crate) fn finish(&self, ok: bool) {
		self.0.store(if ok { 1 } else { 2 }, Ordering::Release);
	}

	/// `None` は待っている間、`Some(false)` は失敗。
	pub(crate) fn result(&self) -> Option<bool> {
		match self.0.load(Ordering::Acquire) {
			0 => None,
			state => Some(state == 1),
		}
	}
}

/// 送り出しは別スレッドで行う。前の1枚が残っていれば、新しい1枚は捨てる。
pub(crate) struct PreviewPublisher {
	tx: SyncSender<PreviewImage>,
}

impl PreviewPublisher {
	pub(crate) fn start(
		key: String,
		session: impl FnOnce() -> Result<un_link_session::Session, String> + Send + 'static,
	) -> std::io::Result<Self> {
		let (tx, rx) = sync_channel::<PreviewImage>(1);
		std::thread::Builder::new().name("un-avatar-preview".into()).spawn(move || {
			use un_link_session::Wait as _;
			let session = match session() {
				Ok(session) => session,
				Err(error) => {
					eprintln!("un-avatar-renderer: preview bus open failed: {error}");
					return;
				}
			};
			while let Ok(image) = rx.recv() {
				if let Err(error) = session.put(&key, image.encode()).wait() {
					eprintln!("un-avatar-renderer: preview publish failed: {error}");
				}
			}
		})?;
		Ok(Self { tx })
	}

	pub(crate) fn send(&self, image: PreviewImage) {
		if let Err(TrySendError::Disconnected(_)) = self.tx.try_send(image) {
			// 開けなかった理由は、送り出しのスレッドが記録している。
		}
	}
}

/// 映す範囲。
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CameraShot {
	Face,
	Bust,
	Full,
}

/// 映す範囲の下端と上端の高さ。
///
/// 頭の大きさは体格ごとに大きく違うので、頭の付け根から頭頂までの長さを物差しにする。
/// 長い耳や角で頭が大きく見積もられすぎないように、体の高さに対する割合で抑える。
pub(crate) fn shot_span(shot: CameraShot, head_y: f32, bottom: f32, top: f32) -> Option<(f32, f32)> {
	let body = head_y - bottom;
	if !(body.is_finite() && top.is_finite()) || body <= 0.01 || top <= head_y {
		return None;
	}
	let head = (top - head_y).clamp(body * 0.12, body * 0.55);
	match shot {
		CameraShot::Face => Some((head_y - head * 0.35, head_y + head * 1.12)),
		CameraShot::Bust => Some((head_y - body * 0.36, head_y + head * 1.15)),
		CameraShot::Full => None,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn lease_stops_by_itself_and_keeps_its_pace_when_renewed() {
		let start = Instant::now();
		let request = PreviewRequest::new(320, 480, 200);
		let mut lease = PreviewLease::renew(None, request, start);
		assert!(lease.take_turn(start));
		assert!(!lease.take_turn(start + Duration::from_millis(100)));
		let mut lease = PreviewLease::renew(Some(lease), request, start + Duration::from_millis(100));
		assert!(!lease.take_turn(start + Duration::from_millis(150)));
		assert!(lease.take_turn(start + Duration::from_millis(200)));
		assert!(!lease.expired(start + Duration::from_secs(4)));
		assert!(lease.expired(start + Duration::from_millis(4_100)));
	}

	#[test]
	fn requests_and_sizes_stay_within_bounds() {
		let request = PreviewRequest::new(0, 99_999, 1);
		assert_eq!(
			(request.max_width, request.max_height, request.interval),
			(64, 1080, Duration::from_millis(66))
		);
		assert_eq!(fit_within((1920, 1080), (640, 640)), (640, 360));
		assert_eq!(fit_within((300, 200), (640, 640)), (300, 200));
		assert_eq!(fit_within((0, 0), (64, 64)), (1, 1));
	}

	#[test]
	fn only_the_drawn_part_is_sent_with_its_place() {
		// 4x3、1行 24 バイト（余白あり）。(1,1) と (2,2) だけに色がある。
		let mut pixels = vec![0u8; 24 * 3];
		pixels[24 + 4..24 + 8].copy_from_slice(&[10, 20, 30, 255]);
		pixels[48 + 8..48 + 12].copy_from_slice(&[1, 2, 3, 200]);
		let image = PreviewImage::crop((4, 3), &pixels, 24, true);
		assert_eq!((image.origin, image.size), ((1, 1), (2, 2)));
		assert_eq!(image.rgba[..4], [30, 20, 10, 255]);
		assert_eq!(image.rgba[12..], [3, 2, 1, 200]);
		let bytes = image.encode();
		assert_eq!((&bytes[..4], bytes.len()), (&b"UNP1"[..], 28 + 16));
		assert_eq!(PreviewImage::crop((4, 3), &vec![0; 72], 24, false).size, (0, 0));
	}

	#[test]
	fn shots_follow_the_head_for_long_ears_and_big_heads() {
		for (head, top) in [(1.4, 1.62), (1.0, 2.2), (0.5, 1.0)] {
			let face = shot_span(CameraShot::Face, head, 0.0, top).unwrap();
			let bust = shot_span(CameraShot::Bust, head, 0.0, top).unwrap();
			assert!(face.0 < head && face.1 > head);
			assert!(bust.0 < face.0 && bust.1 >= face.1);
			assert!(bust.0 > 0.0);
		}
		assert!(shot_span(CameraShot::Full, 1.4, 0.0, 1.6).is_none());
		assert!(shot_span(CameraShot::Face, 0.0, 0.0, 1.0).is_none());
		assert!(shot_span(CameraShot::Face, f32::NAN, 0.0, 1.0).is_none());
	}
}
