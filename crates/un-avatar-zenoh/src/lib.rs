//! UN Avatar の renderer が UNMotionFrame を **Zenoh から受信** するための薄いランタイム。
//!
//! `un-motion-frame-zenoh::Subscriber` をワーカースレッドで保持し、内部チャネルから取り出した
//! `UNMotionFrame` を `crossbeam_channel::Receiver<UNMotionFrame>` でレンダラーのメインループへ
//! 流す。Zenoh のコールバックが裏スレッドで実行される性質を渡る境界をここに集約することで、
//! レンダラー側のスレッド構成 (winit + wgpu のメインスレッド + VMC スレッド) に Zenoh を
//! 自然に組み込めるようにする。
//!
//! また、`un-motion-frame-zenoh::InMemoryBackend` / `ReplayBackend` を使った in-process テストを
//! 同じインターフェースで実行できるよう、`UnAvatarZenohReceiver::declare_with_backend` を
//! generic で提供している。

#![forbid(unsafe_code)]

use std::{
	sync::{
		Arc,
		atomic::{AtomicBool, Ordering},
	},
	thread::JoinHandle,
	time::{Duration, Instant},
};

use crossbeam_channel::{Receiver, RecvTimeoutError, TryRecvError};
use un_motion_frame::UNMotionFrame;
use un_motion_frame_zenoh::{Error, Subscriber, SubscriberBackend, ZenohTopicStrategy};

#[cfg(feature = "zenoh-transport")]
use un_motion_frame_zenoh::{
	ZenohSubscriberBackend,
	local::{self, Lan, Place, Role},
};

/// Only a renderer assigned a single dedicated subscription may take
/// companion motion. The shared tracking key, guests and other windows
/// must never receive it, even when a publisher sets a matching id.
pub fn accepts_subject(frame: &UNMotionFrame, dedicated_key: Option<&str>) -> bool {
	use un_motion_frame::SubjectKind;
	match frame.subject.kind {
		SubjectKind::Owner => true,
		SubjectKind::Companion => dedicated_key.is_some_and(|key| {
			let key = key.trim().trim_end_matches('/');
			!key.is_empty() && key != "un-motion/frame" && !key.contains('*') && frame.subject.id.as_deref() == Some(key)
		}),
		_ => false,
	}
}

#[cfg(feature = "zenoh-transport")]
pub mod peers;
#[cfg(feature = "zenoh-transport")]
pub use un_motion_frame_zenoh::lan;

/// Names the private place where the window of U.N. Avatar waits for the renderers it started.
pub const WINDOW_BUS_ENV: &str = "UN_AVATAR_WINDOW_BUS";

/// The window's side of the bus to the renderers it starts. `name` must be unique on this PC.
#[cfg(feature = "zenoh-transport")]
pub fn open_window(name: &str) -> Result<un_link_session::Session, Error> {
	let opened = local::open_in(&Place::new(name, 1)?, &[], Role::Sender, None)?;
	match (opened.seat, opened.refused) {
		(Some(_), _) => Ok(opened.session),
		(None, Some(error)) => Err(error.into()),
		(None, None) => Err(Error::transport(format!("the place {name} is taken"))),
	}
}

/// A renderer. It takes no seat, so any number of avatars leave the seats free for the apps that send to them.
#[cfg(feature = "zenoh-transport")]
pub fn open_renderer(window: Option<&str>) -> Result<un_link_session::Session, Error> {
	let opened = match window {
		Some(name) => local::open_in(&Place::new(name, 1)?, &[Place::shared()], Role::Receiver, None),
		None => local::open(Role::Receiver, None),
	}?;
	Ok(opened.session)
}

/// An app that sends to renderers.
#[cfg(feature = "zenoh-transport")]
pub fn open_sender() -> Result<un_link_session::Session, Error> {
	let opened = local::open(Role::Sender, None)?;
	if opened.seat.is_none() {
		let reason = opened.refused.map_or_else(|| "every seat is taken".to_string(), |e| e.to_string());
		eprintln!("[un-avatar-zenoh] no seat among the U.N. apps on this PC: {reason}");
	}
	Ok(opened.session)
}

/// Explicit motion endpoints replace the senders on this PC, so nobody else moves the avatar.
#[cfg(feature = "zenoh-transport")]
fn open_motion_backend(lan: &Lan) -> Result<ZenohSubscriberBackend, Error> {
	let session = if lan.connect.is_empty() {
		open_renderer(None)?
	} else {
		local::open_lan(lan)?
	};
	Ok(ZenohSubscriberBackend::from_session(session))
}

/// Decoded motion and its local queue-entry time. No sender-clock conversion.
pub struct TimedMotionFrame {
	pub frame: UNMotionFrame,
	/// After decode, before the receiver-to-renderer queue; not socket arrival.
	pub decoded_at: Instant,
}

/// レンダラー側がポーリングする受信ハンドル。drop時に受信ワーカーを停止する。
pub struct UnAvatarZenohReceiver {
	rx: Receiver<TimedMotionFrame>,
	shutdown: Arc<AtomicBool>,
	join: Option<JoinHandle<()>>,
	strategy: ZenohTopicStrategy,
}

impl UnAvatarZenohReceiver {
	/// 実 Zenoh セッションを既定設定で開いて Subscriber を作る。
	#[cfg(feature = "zenoh-transport")]
	pub fn declare_zenoh_default(strategy: ZenohTopicStrategy) -> Result<Self, Error> {
		let backend = open_motion_backend(&Lan::default())?;
		Self::declare_with_backend(backend, strategy)
	}

	/// `lan` の相手からだけ受け取る。相手が書かれていなければ、この PC の中から。
	#[cfg(feature = "zenoh-transport")]
	pub fn declare_zenoh(lan: &Lan, strategy: ZenohTopicStrategy) -> Result<Self, Error> {
		let backend = open_motion_backend(lan)?;
		Self::declare_with_backend(backend, strategy)
	}

	/// 一つのZenoh sessionを共有し、複数のUNMF/Z keyを購読する。
	#[cfg(feature = "zenoh-transport")]
	pub fn declare_zenoh_many(lan: &Lan, strategies: impl IntoIterator<Item = ZenohTopicStrategy>) -> Result<Vec<Self>, Error> {
		let backend = open_motion_backend(lan)?;
		let session = backend.session().clone();
		strategies
			.into_iter()
			.map(|strategy| Self::declare_with_backend(ZenohSubscriberBackend::from_session(session.clone()), strategy))
			.collect()
	}

	/// 任意の `SubscriberBackend` 実装を渡して Subscriber を作る。
	///
	/// テスト用途で `un_motion_frame_zenoh::InMemoryBackend` / `ReplayBackend` を渡すときに使う。
	pub fn declare_with_backend<B>(mut backend: B, strategy: ZenohTopicStrategy) -> Result<Self, Error>
	where
		B: SubscriberBackend + Send + 'static,
	{
		let subscriber = Subscriber::declare_with_v1(&mut backend, strategy.clone())?;
		// backend 自身を thread へ移し replicas / cleanup を握ってもらう (一部 backend は drop されると
		// subscription が消えるので保持しておく)。
		Self::start(subscriber, backend, strategy)
	}

	fn start<B: Send + 'static>(subscriber: Subscriber, backend_keep_alive: B, strategy: ZenohTopicStrategy) -> Result<Self, Error> {
		let (tx, rx) = crossbeam_channel::unbounded::<TimedMotionFrame>();
		let shutdown = Arc::new(AtomicBool::new(false));
		let s = Arc::clone(&shutdown);

		let join = std::thread::Builder::new()
			.name("un-avatar-zenoh-recv".into())
			.spawn(move || {
				// backend を所有することで、subscriber と一緒に生存させる。drop されない限り
				// 内部の Mutex / Channel が無効化されないので、無音区間でも問題ない。
				let _keep = backend_keep_alive;
				loop {
					if s.load(Ordering::Relaxed) {
						break;
					}
					match subscriber.recv_frame_timeout(Duration::from_millis(100)) {
						Ok(Some(frame)) => {
							if tx
								.send(TimedMotionFrame {
									frame,
									decoded_at: Instant::now(),
								})
								.is_err()
							{
								// 受信側 (renderer) が drop されている。スレッドを畳む。
								break;
							}
						}
						Ok(None) => {
							// timeout。次の loop で shutdown 確認 → 続行。
							continue;
						}
						Err(_e) => {
							// 個別 frame のデコードエラーは握り潰し、次の frame を待つ。
							// 連続失敗のメトリクスはこの crate では取らない。必要なら呼出側で `try_recv` 回数を計測する。
							continue;
						}
					}
				}
			})
			.map_err(|e| Error::transport(format!("spawn un-avatar-zenoh-recv thread failed: {e}")))?;

		Ok(Self {
			rx,
			shutdown,
			join: Some(join),
			strategy,
		})
	}

	pub fn strategy(&self) -> &ZenohTopicStrategy {
		&self.strategy
	}

	/// 直近の 1 フレームをノンブロッキングで取り出す。
	pub fn try_recv(&self) -> Option<UNMotionFrame> {
		match self.rx.try_recv() {
			Ok(frame) => Some(frame.frame),
			Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => None,
		}
	}

	/// 溜まっているフレームを **最新 1 件だけ** 取り出し、それより古い frame は捨てる。
	///
	/// 60Hz レンダリングに 30Hz 以上のソースを繋ぐと、何かの拍子に複数フレームが溜まっている
	/// ことがある。レンダラー視点ではほぼ常に最新を優先したいので、コンビニエンス API として
	/// 提供しておく。
	pub fn drain_latest(&self) -> Option<UNMotionFrame> {
		let mut latest = None;
		while let Ok(frame) = self.rx.try_recv() {
			latest = Some(frame.frame);
		}
		latest
	}

	/// 溜まっているフレームを受信順に取り出す。
	///
	/// 複数の UNMotion profile が同じ key expression へ publish している場合、最新 1 件だけを
	/// 適用すると profile 間の合成が崩れる。呼び出し側で順に適用できるよう、bounded batch として
	/// 返す。
	pub fn drain_available(&self, max_frames: usize) -> Vec<UNMotionFrame> {
		if max_frames == 0 {
			return Vec::new();
		}
		let mut frames = Vec::with_capacity(max_frames);
		while frames.len() < max_frames {
			match self.rx.try_recv() {
				Ok(frame) => frames.push(frame.frame),
				Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
			}
		}
		frames
	}

	/// 最初の 1 件だけ timeout 付きで待ち、続くフレームは受信順に即時 drain する。
	///
	/// 呼び出し側で固定 sleep polling を行うと、入力 FPS と表示 FPS の位相差が粗いバッチ間隔として
	/// 表面化しやすい。受信チャネル側で待つことで、無音時だけ低負荷にしつつ入力到着時は即座に渡す。
	pub fn recv_batch_timeout(&self, max_frames: usize, timeout: Duration) -> Vec<UNMotionFrame> {
		self.recv_timed_batch_timeout(max_frames, timeout)
			.into_iter()
			.map(|item| item.frame)
			.collect()
	}

	/// Same ordered batch, retaining the post-decode queue entry timestamp.
	pub fn recv_timed_batch_timeout(&self, max_frames: usize, timeout: Duration) -> Vec<TimedMotionFrame> {
		if max_frames == 0 {
			return Vec::new();
		}
		let mut frames = Vec::with_capacity(max_frames);
		match self.rx.recv_timeout(timeout) {
			Ok(frame) => frames.push(frame),
			Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => return frames,
		}
		while frames.len() < max_frames {
			match self.rx.try_recv() {
				Ok(frame) => frames.push(frame),
				Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
			}
		}
		frames
	}
}

impl Drop for UnAvatarZenohReceiver {
	fn drop(&mut self) {
		self.shutdown.store(true, Ordering::Relaxed);
		if let Some(handle) = self.join.take() {
			// 上限を切らずに join する。`recv_frame_timeout(100ms)` で抜けるので最大 100ms 程度。
			let _ = handle.join();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use un_motion_frame::{MotionSourceInfo, MotionSourceKind, TrackingState};
	use un_motion_frame_zenoh::{InMemoryBackend, Publisher, ZenohTopicStrategy};

	#[test]
	fn companion_needs_its_own_subscription() {
		use un_motion_frame::SubjectKind;
		let mut frame = UNMotionFrame::new(0);
		assert!(accepts_subject(&frame, None));
		frame.subject.kind = SubjectKind::Companion;
		for key in ["", "un-motion/frame", "un-motion/frame/**", "un-motion/frame/ai"] {
			frame.subject.id = Some(key.into());
			assert!(!accepts_subject(&frame, None));
			assert!(!accepts_subject(&frame, Some("un-motion/frame/other")));
			assert_eq!(accepts_subject(&frame, Some(key)), key.ends_with("/ai"));
		}
		frame.subject.kind = SubjectKind::Other;
		assert!(!accepts_subject(&frame, Some("un-motion/frame/ai")));
	}

	pub(crate) fn make_frame(seq: u64) -> UNMotionFrame {
		let mut frame = UNMotionFrame::new(seq);
		frame.sources.push(MotionSourceInfo {
			source_id: "test:cam0".to_string(),
			source_kind: MotionSourceKind::WebcamPose,
			display_name: None,
			confidence: 1.0,
			latency_ns: None,
			state: TrackingState::Valid,
		});
		frame
	}

	#[test]
	fn timed_queue_retains_entry_time_and_legacy_order_without_transport() {
		let (tx, rx) = crossbeam_channel::unbounded();
		let receiver = UnAvatarZenohReceiver {
			rx,
			shutdown: Arc::new(AtomicBool::new(false)),
			join: None,
			strategy: ZenohTopicStrategy::default(),
		};
		let first = Instant::now() - Duration::from_millis(200);
		let second = Instant::now() - Duration::from_millis(100);
		for (sequence, decoded_at) in [(1, first), (2, second)] {
			tx.send(TimedMotionFrame {
				frame: make_frame(sequence),
				decoded_at,
			})
			.unwrap();
		}
		let batch = receiver.recv_timed_batch_timeout(2, Duration::ZERO);
		assert_eq!(batch.iter().map(|x| x.frame.header.sequence).collect::<Vec<_>>(), vec![1, 2]);
		assert_eq!(batch[0].decoded_at, first);
		assert_eq!(batch[1].decoded_at, second);
		for sequence in 3..=5 {
			tx.send(TimedMotionFrame {
				frame: make_frame(sequence),
				decoded_at: Instant::now(),
			})
			.unwrap();
		}
		assert_eq!(receiver.try_recv().unwrap().header.sequence, 3);
		assert_eq!(receiver.recv_batch_timeout(1, Duration::ZERO)[0].header.sequence, 4);
		assert_eq!(receiver.drain_available(1)[0].header.sequence, 5);
		assert!(receiver.drain_latest().is_none());
	}

	#[test]
	fn shared_key_backlog_preserves_both_streams_across_apply_batches() {
		let (tx, rx) = crossbeam_channel::unbounded();
		let receiver = UnAvatarZenohReceiver {
			rx,
			shutdown: Arc::new(AtomicBool::new(false)),
			join: None,
			strategy: ZenohTopicStrategy::default(),
		};
		let start = Instant::now() - Duration::from_secs(1);
		// Simulate an apply-worker stall, with independent sequence counters on
		// the body and face publishers sharing one subscription key.
		for index in 0..130u64 {
			let mut frame = make_frame(index / 2 + 1);
			frame.header.stream_id = Some(if index % 2 == 0 { "body" } else { "face" }.into());
			tx.send(TimedMotionFrame {
				frame,
				decoded_at: start + Duration::from_millis(index),
			})
			.unwrap();
		}
		let mut received = Vec::new();
		for expected_len in [64, 64, 2] {
			let batch = receiver.recv_timed_batch_timeout(64, Duration::ZERO);
			assert_eq!(batch.len(), expected_len);
			received.extend(batch);
		}
		for (index, item) in received.iter().enumerate() {
			assert_eq!(
				item.frame.header.stream_id.as_deref(),
				Some(if index % 2 == 0 { "body" } else { "face" })
			);
			assert_eq!(item.frame.header.sequence, index as u64 / 2 + 1);
			assert_eq!(item.decoded_at, start + Duration::from_millis(index as u64));
		}
		assert!(receiver.recv_timed_batch_timeout(64, Duration::ZERO).is_empty());
	}

	#[test]
	fn receiver_forwards_frames_via_channel() {
		let backend = InMemoryBackend::new();
		let strategy = ZenohTopicStrategy::default();
		let receiver = UnAvatarZenohReceiver::declare_with_backend(backend.clone(), strategy.clone()).expect("declare");

		let mut publisher = Publisher::new(backend.clone()).with_strategy(strategy);
		publisher.send(&make_frame(1)).unwrap();
		publisher.send(&make_frame(2)).unwrap();
		publisher.send(&make_frame(3)).unwrap();

		// 軽くスピンしてスレッドが drain するのを待つ。
		let deadline = std::time::Instant::now() + Duration::from_secs(2);
		let mut got = Vec::new();
		while std::time::Instant::now() < deadline && got.len() < 3 {
			while let Some(f) = receiver.try_recv() {
				got.push(f.header.sequence);
			}
			std::thread::sleep(Duration::from_millis(10));
		}

		assert_eq!(got, vec![1, 2, 3]);
	}

	#[test]
	fn drain_latest_keeps_only_newest_frame() {
		let backend = InMemoryBackend::new();
		let strategy = ZenohTopicStrategy::default();
		let receiver = UnAvatarZenohReceiver::declare_with_backend(backend.clone(), strategy.clone()).expect("declare");

		let mut publisher = Publisher::new(backend.clone()).with_strategy(strategy);
		for i in 1..=5u64 {
			publisher.send(&make_frame(i)).unwrap();
		}

		// 受信スレッドが拾うのを待つ。
		let deadline = std::time::Instant::now() + Duration::from_secs(2);
		while std::time::Instant::now() < deadline {
			std::thread::sleep(Duration::from_millis(50));
			if let Some(frame) = receiver.drain_latest() {
				if frame.header.sequence == 5 {
					return;
				}
			}
		}
		panic!("drain_latest did not converge to seq=5");
	}

	#[test]
	fn drain_available_keeps_receive_order() {
		let backend = InMemoryBackend::new();
		let strategy = ZenohTopicStrategy::default();
		let receiver = UnAvatarZenohReceiver::declare_with_backend(backend.clone(), strategy.clone()).expect("declare");

		let mut publisher = Publisher::new(backend.clone()).with_strategy(strategy);
		for i in 1..=5u64 {
			publisher.send(&make_frame(i)).unwrap();
		}

		let deadline = std::time::Instant::now() + Duration::from_secs(2);
		while std::time::Instant::now() < deadline {
			std::thread::sleep(Duration::from_millis(50));
			let frames = receiver.drain_available(5);
			if frames.len() == 5 {
				let seqs = frames.into_iter().map(|f| f.header.sequence).collect::<Vec<_>>();
				assert_eq!(seqs, vec![1, 2, 3, 4, 5]);
				assert!(receiver.drain_available(5).is_empty());
				return;
			}
		}
		panic!("drain_available did not converge to 5 frames");
	}

	#[test]
	fn recv_batch_timeout_waits_for_first_frame_then_drains_available() {
		let backend = InMemoryBackend::new();
		let strategy = ZenohTopicStrategy::default();
		let receiver = UnAvatarZenohReceiver::declare_with_backend(backend.clone(), strategy.clone()).expect("receiver");
		let mut publisher = Publisher::new(backend.clone()).with_strategy(strategy);

		publisher.send(&make_frame(1)).expect("publish 1");
		publisher.send(&make_frame(2)).expect("publish 2");

		let mut seqs = Vec::new();
		for _ in 0..20 {
			let frames = receiver.recv_batch_timeout(8, Duration::from_millis(50));
			seqs.extend(frames.into_iter().map(|f| f.header.sequence));
			if seqs.len() >= 2 {
				assert_eq!(seqs, vec![1, 2]);
				return;
			}
		}
		panic!("recv_batch_timeout did not collect published frames");
	}
	#[cfg(all(windows, feature = "zenoh-transport"))]
	#[test]
	fn a_renderer_reaches_its_window() {
		use un_link_session::Wait as _;
		let name = format!("un-avatar-test.window.{}", std::process::id());
		let window = open_window(&name).unwrap();
		assert!(open_window(&name).is_err(), "a second window must not share the place");
		let renderer = local::open_in(&Place::new(&name, 1).unwrap(), &[], Role::Receiver, None)
			.unwrap()
			.session;
		let heard = window.declare_subscriber("un-avatar-test/local").wait().unwrap();
		let arrived = (0..80).any(|_| {
			renderer.put("un-avatar-test/local", "hi").wait().unwrap();
			matches!(heard.recv_timeout(Duration::from_millis(100)), Ok(Some(_)))
		});
		assert!(arrived, "the renderer must reach the window");
	}

	/// Use an isolated place for each startup order.
	#[cfg(all(windows, feature = "zenoh-transport"))]
	#[test]
	fn motion_reaches_the_avatar_whichever_starts_first() {
		use un_motion_frame_zenoh::ZenohSessionBackend;
		for motion_first in [true, false] {
			let place = Place::new(format!("startup-{}-{motion_first}", std::process::id()), 4).unwrap();
			let join = |role| local::open_in(&place, &[], role, None).unwrap().session;
			let strategy = ZenohTopicStrategy {
				base_key_expr: format!("un-avatar-test/{motion_first}"),
				..Default::default()
			};
			// 1人目は版2 だけ、2人目は版1 も送る。版2 が来ている間、版1 の写しは届かない。
			let open_motion = |v1: bool| {
				Publisher::new(ZenohSessionBackend::from_session(join(Role::Sender)))
					.with_strategy(strategy.clone())
					.with_v1(v1)
			};
			let early = motion_first.then(|| [open_motion(false), open_motion(true)]);
			let receiver = UnAvatarZenohReceiver::declare_with_backend(
				un_motion_frame_zenoh::ZenohSubscriberBackend::from_session(join(Role::Receiver)),
				strategy.clone(),
			)
			.unwrap();
			if !motion_first {
				std::thread::sleep(Duration::from_secs(3));
			}
			let started = Instant::now();
			let mut motion = early.unwrap_or_else(|| [open_motion(false), open_motion(true)]);
			let mut seen = std::collections::HashMap::<u64, usize>::new();
			let mut arrived = [false; 2];
			for seq in 0..100 {
				for (i, sender) in motion.iter_mut().enumerate() {
					sender.send(&make_frame(seq * 2 + i as u64)).unwrap();
				}
				for frame in receiver.recv_batch_timeout(8, Duration::from_millis(100)) {
					let sequence = frame.header.sequence;
					*seen.entry(sequence).or_default() += 1;
					if !std::mem::replace(&mut arrived[(sequence % 2) as usize], true) {
						println!(
							"motion_first={motion_first} sender {} arrived in {:?}",
							sequence % 2,
							started.elapsed()
						);
					}
				}
				if arrived == [true; 2] && seq > 10 {
					break;
				}
			}
			assert_eq!(arrived, [true; 2], "motion_first={motion_first}");
			assert!(seen.values().all(|n| *n == 1), "a frame sent in both versions must arrive once");
		}
	}

	#[test]
	fn a_sender_that_only_speaks_version_1_still_arrives() {
		let backend = InMemoryBackend::new();
		let strategy = ZenohTopicStrategy::default();
		let receiver = UnAvatarZenohReceiver::declare_with_backend(backend.clone(), strategy.clone()).unwrap();
		let mut frame = make_frame(7);
		frame.mouth = Some(un_motion_frame::MouthMotion {
			origin: un_motion_frame::MouthOrigin::Voice,
			state: un_motion_frame::MouthState::Active,
			vowels: [0.5, 0., 0., 0., 0.],
			..Default::default()
		});
		let payload = un_motion_frame_zenoh::encode_frame_v1(&frame).unwrap().unwrap();
		un_motion_frame_zenoh::PublisherBackend::put(
			&mut backend.clone(),
			&strategy.with_schema_major(1).key_expr_for_frame(&frame),
			&payload,
		)
		.unwrap();
		let got = receiver
			.recv_batch_timeout(1, Duration::from_secs(2))
			.pop()
			.expect("a version 1 frame");
		assert_eq!((got.header.sequence, got.mouth, got.face), (7, frame.mouth, None));
	}

	#[cfg(feature = "zenoh-transport")]
	#[test]
	fn explicit_upstream_delivers_multiple_streams_without_discovery() {
		let pass = un_link_session::lan::Pass::new(&un_link_session::lan::Code::parse("ABCD-EFGH-JKMN").unwrap()).unwrap();
		let reservation = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
		let endpoint = format!("quic/{}", reservation.local_addr().unwrap());
		drop(reservation);
		let publisher = un_link_session::local::open_lan(&Lan {
			pass: Some(pass.clone()),
			listen: vec![endpoint.clone()],
			..Default::default()
		})
		.unwrap();
		let strategies: Vec<_> = ["test/body", "test/face"]
			.into_iter()
			.map(|key| ZenohTopicStrategy {
				base_key_expr: key.into(),
				..Default::default()
			})
			.collect();
		let upstream = Lan {
			pass: Some(pass),
			connect: vec![endpoint],
			..Default::default()
		};
		let receivers = UnAvatarZenohReceiver::declare_zenoh_many(&upstream, strategies.clone()).unwrap();
		let mut seen = [false; 2];
		for seq in 1..=50 {
			for (i, strategy) in strategies.iter().enumerate() {
				publisher
					.motion(
						&strategy.subscribe_key_expr(),
						&un_motion_frame_zenoh::encode_frame(&make_frame(seq)).unwrap(),
					)
					.unwrap();
				seen[i] |= !receivers[i].recv_batch_timeout(4, Duration::from_millis(20)).is_empty();
			}
			if seen.iter().all(|s| *s) {
				return;
			}
		}
		panic!("explicit endpoint did not deliver both streams: {seen:?}");
	}

	#[cfg(feature = "zenoh-transport")]
	#[test]
	fn explicit_endpoints_receive_from_two_isolated_publishers() {
		let pass = un_link_session::lan::Pass::new(&un_link_session::lan::Code::parse("ABCD-EFGH-JKMN").unwrap()).unwrap();
		let mut publishers = Vec::new();
		let mut upstream = Lan {
			pass: Some(pass.clone()),
			..Default::default()
		};
		for _ in 0..2 {
			let port = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
			let endpoint = format!("quic/{}", port.local_addr().unwrap());
			drop(port);
			publishers.push(
				un_link_session::local::open_lan(&Lan {
					pass: Some(pass.clone()),
					listen: vec![endpoint.clone()],
					..Default::default()
				})
				.unwrap(),
			);
			upstream.connect.push(endpoint);
		}
		let strategy = ZenohTopicStrategy {
			base_key_expr: "test/isolated".into(),
			..Default::default()
		};
		let receiver = UnAvatarZenohReceiver::declare_zenoh(&upstream, strategy.clone()).unwrap();
		let mut seen = [false; 2];
		for _ in 0..50 {
			for (i, publisher) in publishers.iter().enumerate() {
				publisher
					.motion(
						&strategy.subscribe_key_expr(),
						&un_motion_frame_zenoh::encode_frame(&make_frame(i as u64)).unwrap(),
					)
					.unwrap();
			}
			for frame in receiver.recv_batch_timeout(8, Duration::from_millis(50)) {
				seen[frame.header.sequence as usize] = true;
			}
			if seen.iter().all(|s| *s) {
				return;
			}
		}
		panic!("both isolated producers must be received: {seen:?}");
	}
}
