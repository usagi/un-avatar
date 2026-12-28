use std::time::{Duration, Instant};
use un_avatar_core::{UnaDocument, UnaExpressionPreset};
use un_motion_frame::{MouthOrigin, SampleState, UNMotionFrame};
use un_motion_lipsync::{Mouth, MouthMixer};

const VRC: [&str; 6] = ["vrc.v_aa", "vrc.v_ih", "vrc.v_ou", "vrc.v_e", "vrc.v_oh", "vrc.v_pp"];
const FCL: [&str; 6] = ["Fcl_MTH_A", "Fcl_MTH_I", "Fcl_MTH_U", "Fcl_MTH_E", "Fcl_MTH_O", "Fcl_MTH_Close"];
const VRM1: [&str; 6] = ["aa", "ih", "ou", "ee", "oh", ""];
const VRM0: [&str; 6] = ["a", "i", "u", "e", "o", ""];
const TRACK: [&str; 4] = ["JawOpen", "MouthClose", "MouthPucker", "MouthFunnel"];

fn key(name: &str, target: &str) -> bool {
	name.bytes()
		.filter(u8::is_ascii_alphanumeric)
		.map(|b| b.to_ascii_lowercase())
		.eq(target.bytes().map(|b| b.to_ascii_lowercase()))
}
pub(super) fn is_jaw(name: &str) -> bool {
	key(name, TRACK[0])
}

// Compare peak-to-peak local Y deltas only on the same primitive. No gain
// increase, cross-mesh inference or calibration of physical tracking.
fn gain(doc: &UnaDocument, jaw: &UnaExpressionPreset, vowel: &UnaExpressionPreset) -> f32 {
	let span = |p: &UnaExpressionPreset| {
		let b = p.binds.first()?;
		let mesh = doc.scene.as_ref()?.meshes.get(b.mesh_index)?.get(b.primitive_index)?;
		let mut lo = 0f32;
		let mut hi = 0f32;
		for v in &mesh.morph_targets.get(b.morph_target_index)?.position_deltas {
			lo = lo.min(v[1]);
			hi = hi.max(v[1]);
		}
		Some((hi - lo) * b.weight_scale.abs())
	};
	let Some((a, b)) = jaw.binds.first().zip(vowel.binds.first()) else {
		return 1.;
	};
	if a.mesh_index != b.mesh_index || a.primitive_index != b.primitive_index || a.morph_target_index == b.morph_target_index {
		return 1.;
	}
	match (span(jaw), span(vowel)) {
		(Some(j), Some(v)) if j > 1e-6 && v > j && v.is_finite() => j / v,
		_ => 1.,
	}
}

pub(super) struct Speech {
	names: [Option<String>; 6],
	track: [Option<String>; 4],
	scale: [f32; 5],
	start: Instant,
	mixer: MouthMixer<4>,
	pose: [Option<(Duration, f32)>; 4],
	last: Option<Duration>,
	previous_frame: Option<Duration>,
	remote_voice: Option<Duration>,
	remote_mic: Option<(Duration, Mouth)>,
}
impl Speech {
	pub(super) fn release_remote_mic(&mut self) {
		self.remote_mic = None;
	}

	pub(super) fn new(doc: &UnaDocument) -> Option<Self> {
		let input = doc.runtime_model().humanoid_retarget_inputs();
		let catalog = &input.expression_catalog?.presets;
		let find = |n: &str| catalog.iter().find(|p| p.name.eq_ignore_ascii_case(n) && !p.binds.is_empty());
		let native = find("JawOpen").or_else(|| catalog.iter().find(|p| is_jaw(&p.name) && !p.binds.is_empty()));
		let mut sets = [VRC, FCL, VRM1, VRM0];
		if input.mouth_open_shape.is_some_and(|n| n.eq_ignore_ascii_case(FCL[0])) {
			sets.swap(0, 1);
		}
		let selected = sets.into_iter().find(|set| set[..5].iter().all(|n| find(n).is_some()));
		// VRM's standard mouth has no jaw of its own: a tracked jaw opens the "a" shape.
		let vrm_open = selected.filter(|set| *set == VRM1 || *set == VRM0).map(|set| set[0]);
		let jaw = native.or_else(|| input.mouth_open_shape.or(vrm_open).and_then(find));
		let mut scale = [1.; 5];
		if let (Some(set), Some(j)) = (selected, native) {
			for i in [0, 4] {
				scale[i] = gain(doc, j, find(set[i])?);
			}
		}
		let names = std::array::from_fn(|i| selected.and_then(|set| find(set[i])).map(|p| p.name.clone()));
		let track = std::array::from_fn(|i| {
			if i == 0 {
				jaw
			} else {
				catalog.iter().find(|p| key(&p.name, TRACK[i]))
			}
			.map(|p| p.name.clone())
		});
		if selected.is_none() && jaw.is_none() {
			return None;
		}
		eprintln!("[UNA speech] vowels={names:?} jaw={:?} scale={scale:?}", track[0]);
		Some(Self {
			names,
			track,
			scale,
			start: Instant::now(),
			mixer: Default::default(),
			pose: [None; 4],
			last: None,
			previous_frame: None,
			remote_voice: None,
			remote_mic: None,
		})
	}
	fn remote_active(&self, now: Duration) -> bool {
		self.remote_voice
			.is_some_and(|t| now.saturating_sub(t) < Duration::from_millis(160))
	}
	pub(super) fn microphone_priority(&self) -> Option<&'static str> {
		self.priority_at(self.start.elapsed())
	}
	fn priority_at(&self, now: Duration) -> Option<&'static str> {
		if self.mixer.sample(now).tracked_weight > 0.0 {
			Some("tracked_jaw")
		} else if self.remote_active(now) {
			Some("auto_viseme")
		} else if self.network_mic(now).is_some() {
			Some("unm_microphone")
		} else {
			None
		}
	}
	fn network_mic(&self, now: Duration) -> Option<Mouth> {
		self.remote_mic
			.filter(|(t, _)| now.saturating_sub(*t) < Duration::from_millis(100))
			.map(|(_, m)| m)
	}
	pub(super) fn active(&self) -> bool {
		self.last.is_some()
	}
	pub(super) fn update(&mut self, doc: &mut UnaDocument, frames: &[UNMotionFrame], mic: Option<Mouth>) -> bool {
		self.mix(doc, frames, self.start.elapsed(), mic)
	}
	#[cfg(test)]
	fn update_at(&mut self, doc: &mut UnaDocument, frames: &[UNMotionFrame], now: Duration) -> bool {
		self.mix(doc, frames, now, None)
	}
	fn mix(&mut self, doc: &mut UnaDocument, frames: &[UNMotionFrame], now: Duration, mic: Option<Mouth>) -> bool {
		let mut tracked = false;
		let mut speech = None;
		for f in frames {
			if let Some(m) = &f.mouth {
				let mouth = Mouth {
					vowels: m.vowels,
					closure: m.closed,
				};
				match m.origin {
					MouthOrigin::Voice => self.remote_mic = Some((now, mouth)),
					MouthOrigin::Speech => speech = Some(mouth),
					MouthOrigin::Unknown => {}
				}
			}
			let Some(face) = &f.face else { continue };
			if face.tracking_state == un_motion_frame::TrackingState::Lost {
				continue;
			}
			for e in &face.expressions {
				if e.state != SampleState::Valid || !e.value.is_finite() {
					continue;
				}
				if let Some(i) = TRACK.iter().position(|&n| key(&e.name, n)) {
					self.pose[i] = Some((now, e.value));
					tracked |= i == 0;
				}
			}
		}
		if tracked {
			// A jaw-only reacquisition must not revive old lip contacts or pucker.
			let pose = self.pose.map(|sample| {
				sample
					.filter(|(t, _)| now.saturating_sub(*t) < Duration::from_millis(100))
					.map_or(0., |(_, value)| value)
			});
			self.mixer.observe_tracking_frame(now, self.previous_frame, pose);
		}
		self.previous_frame = Some(now);
		// VAC sends neutral packets while idle. Reserve short intra-word pauses,
		// but do not let permanent zero traffic silence local audio.
		if speech.is_some_and(|m| m != Mouth::default()) {
			self.remote_voice = Some(now);
		}
		let mic = self.network_mic(now).or(mic);
		if mic.is_some() && !self.remote_active(now) {
			speech = mic;
		}
		if let Some(m) = speech
			&& self.mixer.observe_playback_frame(now, m)
		{
			self.last = Some(now);
		}
		let Some(last) = self.last else { return false };
		let mixed = self.mixer.sample(now);
		let mut runtime = doc.runtime_model_mut();
		let w = &mut runtime.expression_weights_mut().preset_weights;
		let mut write = |name: &Option<String>, v: f32| {
			if let Some(n) = name {
				if let Some(x) = w.get_mut(n) {
					*x = v;
				} else {
					w.insert(n.clone(), v);
				}
			}
		};
		for i in 1..4 {
			write(&self.track[i], mixed.tracked[i]);
		}
		let mut jaw = mixed.tracked[0];
		if self.names[0].is_some() {
			for i in 0..5 {
				let v = mixed.speech.vowels[i] * self.scale[i];
				if self.names[i] == self.track[0] {
					jaw += v;
				} else {
					write(&self.names[i], v);
				}
			}
			write(&self.names[5], mixed.speech.closure);
		} else {
			jaw += mixed.speech.vowels.iter().sum::<f32>();
		}
		write(&self.track[0], jaw.min(1.));
		if now.saturating_sub(last) >= Duration::from_millis(200) {
			self.last = None;
		}
		true
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use un_avatar_core::{UnaExpressionCatalog, UnaMorphTargetBind};
	use un_motion_frame::{ExpressionSample, FaceMotion, MouthMotion, TrackingState};
	/// Stand-ins for the two origins, so that a test can mix them with expression names.
	const AUTO: [&str; 6] = ["speech", "", "", "", "", ""];
	const MIC: [&str; 6] = ["voice", "", "", "", "", ""];
	fn doc(names: &[&str]) -> UnaDocument {
		UnaDocument {
			expression_catalog: Some(UnaExpressionCatalog {
				presets: names
					.iter()
					.enumerate()
					.map(|(i, n)| UnaExpressionPreset {
						name: n.to_string(),
						binds: vec![UnaMorphTargetBind {
							mesh_index: 0,
							primitive_index: 0,
							morph_target_index: i,
							weight_scale: 1.,
						}],
						..Default::default()
					})
					.collect(),
			}),
			..Default::default()
		}
	}
	fn frame(names: &[&str], value: f32) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(0);
		let origin = [(AUTO, MouthOrigin::Speech), (MIC, MouthOrigin::Voice)];
		if let Some((_, origin)) = origin.into_iter().find(|(n, _)| n == names) {
			f.mouth = Some(MouthMotion {
				origin,
				vowels: [value, 0., 0., 0., 0.],
				..Default::default()
			});
			return f;
		}
		f.face = Some(FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			head: None,
			expressions: names
				.iter()
				.enumerate()
				.map(|(i, n)| ExpressionSample {
					name: n.to_string(),
					value: if i == 0 { value } else { 0. },
					confidence: 1.,
					source_index: None,
					state: SampleState::Valid,
				})
				.collect(),
		});
		f
	}
	#[test]
	#[ignore = "paired loopback with UNM, set UN_MIC_TEST_PORT"]
	fn microphone_loopback_receiver() {
		use un_motion_frame_zenoh::{TopicMode, ZenohSessionConfig, ZenohSubscriberBackend, ZenohTopicStrategy};
		let port = std::env::var("UN_MIC_TEST_PORT").unwrap().parse::<u16>().unwrap();
		let session = ZenohSessionConfig::default()
			.with_multicast_scouting(false)
			.with_listen_endpoint("tcp/127.0.0.1:0")
			.with_connect_endpoint(format!("tcp/127.0.0.1:{port}"));
		let backend = ZenohSubscriberBackend::open(&session).unwrap();
		let rx = un_avatar_zenoh::UnAvatarZenohReceiver::declare_with_backend(
			backend,
			ZenohTopicStrategy::new("un-tests/mic", TopicMode::Frame),
		)
		.unwrap();
		let mut d = doc(&VRC);
		let mut speech = Speech::new(&d).unwrap();
		let mut playback = super::super::motion_playback::Playback::default();
		let start = Instant::now();
		let mut opened = 0;
		let mut closed = 0;
		let mut received = 0;
		while start.elapsed() < Duration::from_secs(7) {
			let frames = rx.recv_batch_timeout(10, Duration::from_millis(50));
			if frames.is_empty() {
				continue;
			}
			let now = start.elapsed();
			let tick = now.as_nanos() as u64;
			for f in &frames {
				playback.push(f, tick);
				received += 1;
			}
			let mut played = Vec::new();
			playback.sample(tick, &mut played);
			speech.mix(&mut d, &played, now, None);
			let sum: f32 = VRC[..5]
				.iter()
				.map(|name| {
					d.expression_weights
						.as_ref()
						.unwrap()
						.preset_weights
						.get(*name)
						.copied()
						.unwrap_or_default()
				})
				.sum();
			if sum > 0.05 {
				opened += 1;
				closed = 0;
			} else if opened > 0 {
				closed += 1;
			}
			if closed >= 15 {
				break;
			}
		}
		println!("received={received} open={opened} final_silent={closed}");
		assert!(opened >= 10 && closed >= 15);
	}

	#[test]
	fn network_mic_is_atomic_and_yields_to_playback_and_closed_jaw() {
		for names in [VRC, FCL] {
			let mut d = doc(&names);
			let mut s = Speech::new(&d).unwrap();
			let local = Mouth {
				vowels: [0.3, 0., 0., 0., 0.],
				closure: 0.,
			};
			let mut sample = |ms, frames: &[UNMotionFrame]| {
				s.mix(&mut d, frames, Duration::from_millis(ms), Some(local));
				d.expression_weights.as_ref().unwrap().preset_weights[names[0]]
			};
			assert_eq!(sample(0, &[frame(&MIC[..5], 0.9)]), 0.3);
			assert_eq!(sample(10, &[frame(&MIC, 0.6)]), 0.6);
			assert_eq!(sample(90, &[]), 0.6);
			assert_eq!(sample(110, &[]), 0.3);
			assert_eq!(sample(120, &[frame(&AUTO, 0.8), frame(&MIC, 0.5)]), 0.8);
			assert_eq!(sample(140, &[frame(&MIC, 0.5), frame(&AUTO, 0.)]), 0.);
			// VAC continues publishing neutral poses through the reserved pause.
			for ms in (160..280).step_by(20) {
				assert_eq!(sample(ms, &[frame(&MIC, 0.5), frame(&AUTO, 0.)]), 0.);
			}
			assert_eq!(sample(280, &[frame(&MIC, 0.5), frame(&AUTO, 0.)]), 0.5);
			assert_eq!(sample(300, &[frame(&MIC, 0.5)]), 0.5);
			for ms in (320..480).step_by(20) {
				sample(ms, &[frame(&MIC, 0.5), frame(&["JawOpen"], 0.)]);
			}
			assert_eq!(sample(480, &[frame(&MIC, 0.5), frame(&["JawOpen"], 0.)]), 0.);
		}
	}
	#[test]
	fn mic_fills_idle_but_yields_to_speech_and_tracking() {
		for names in [VRC, FCL] {
			let mut d = doc(&names);
			let mut s = Speech::new(&d).unwrap();
			let mic = Mouth {
				vowels: [0.3, 0., 0., 0., 0.],
				closure: 0.,
			};
			let mut sample = |ms, frames: &[UNMotionFrame], local| {
				s.mix(&mut d, frames, Duration::from_millis(ms), local);
				d.expression_weights.as_ref().unwrap().preset_weights[names[0]]
			};
			assert_eq!(sample(0, &[frame(&AUTO, 0.)], Some(mic)), 0.3);
			assert_eq!(sample(20, &[frame(&AUTO, 0.8)], Some(mic)), 0.8);
			assert_eq!(sample(40, &[frame(&AUTO, 0.)], Some(mic)), 0.);
			for ms in (60..180).step_by(20) {
				assert_eq!(sample(ms, &[frame(&AUTO, 0.)], Some(mic)), 0.);
			}
			assert_eq!(sample(180, &[frame(&AUTO, 0.)], Some(mic)), 0.3);
			for ms in (200..300).step_by(20) {
				assert!((0.0..=0.3).contains(&sample(ms, &[frame(&["JawOpen"], 0.)], Some(mic))));
			}
			assert_eq!(sample(300, &[frame(&["JawOpen"], 0.)], Some(mic)), 0.);
			for ms in (320..800).step_by(20) {
				assert!((0.0..=0.3).contains(&sample(ms, &[], Some(mic))));
			}
			assert_eq!(sample(800, &[], Some(mic)), 0.3);
			assert_eq!(sample(1150, &[], None), 0.);
		}
	}
	#[test]
	fn microphone_priority_reports_closed_jaw_and_vac_pause_then_releases() {
		let mut d = doc(&VRC);
		let mut s = Speech::new(&d).unwrap();
		let ms = Duration::from_millis;
		let mic = Some(Mouth {
			vowels: [0.3, 0., 0., 0., 0.],
			closure: 0.,
		});
		s.mix(&mut d, &[frame(&AUTO, 0.)], ms(0), mic);
		assert_eq!(s.priority_at(ms(0)), None);
		s.mix(&mut d, &[frame(&AUTO, 0.5)], ms(10), mic);
		s.mix(&mut d, &[frame(&AUTO, 0.)], ms(20), mic);
		assert_eq!(s.priority_at(ms(169)), Some("auto_viseme"));
		assert_eq!(s.priority_at(ms(170)), None);
		for t in (180..=300).step_by(20) {
			s.mix(&mut d, &[frame(&["JawOpen"], 0.), frame(&AUTO, 0.5)], ms(t), mic);
		}
		assert_eq!(s.priority_at(ms(300)), Some("tracked_jaw"));
		s.mix(&mut d, &[frame(&AUTO, 0.6)], ms(480), mic);
		assert_eq!(s.priority_at(ms(510)), Some("auto_viseme"));
		assert_eq!(s.priority_at(ms(640)), None);
	}
	#[test]
	fn standard_vrm_mouths_speak_and_follow_a_tracked_jaw() {
		for names in [VRM1, VRM0, ["A", "I", "U", "E", "O", ""]] {
			let mut d = doc(&names[..5]);
			let mut s = Speech::new(&d).unwrap();
			let mic = Mouth {
				vowels: [0.6, 0., 0., 0., 0.3],
				closure: 0.,
			};
			assert!(s.mix(&mut d, &[], Duration::ZERO, Some(mic)));
			let w = d.expression_weights.as_ref().unwrap().preset_weights.clone();
			assert_eq!((w[names[0]], w[names[1]], w[names[4]]), (0.6, 0., 0.3));
			assert_eq!(w.len(), 5);
			for ms in (20..=200).step_by(20) {
				s.mix(&mut d, &[frame(&["jawOpen"], 0.2)], Duration::from_millis(ms), Some(mic));
			}
			let w = &d.expression_weights.as_ref().unwrap().preset_weights;
			assert!((w[names[0]] - 0.2).abs() < 1e-6 && w[names[4]] == 0.);
		}
	}
	#[test]
	fn only_complete_sets_and_packets_drive_speech() {
		assert!(Speech::new(&doc(&VRC[..4])).is_none());
		for names in [VRC, FCL] {
			let mut d = doc(&names[..5]);
			let mut s = Speech::new(&d).unwrap();
			assert!(!s.update(&mut d, &[frame(&AUTO[..5], 0.6)], None));
			assert!(s.update(&mut d, &[frame(&AUTO, 0.6)], None));
			assert_eq!(d.expression_weights.unwrap().preset_weights[names[0]], 0.6);
		}
	}
	#[test]
	fn separate_mic_and_jaw_release_and_recover_without_reviving_lip_contacts() {
		for reverse in [false, true] {
			let mut d = doc(&["JawOpen", "MouthClose"]);
			let mut s = Speech::new(&d).unwrap();
			for ms in (0..=560).step_by(20) {
				let now = Duration::from_millis(ms);
				let mut frames = vec![frame(&MIC, 0.8)];
				if ms <= 100 {
					frames.push(frame(&["JawOpen"], 0.4));
					frames.push(frame(&["MouthClose"], 0.3));
				} else if ms >= 400 {
					frames.push(frame(&["JawOpen"], 0.));
				}
				if reverse {
					frames.reverse()
				}
				s.update_at(&mut d, &frames, now);
				let w = &d.expression_weights.as_ref().unwrap().preset_weights;
				let v = w["JawOpen"];
				assert!((0.0..=0.80001).contains(&v));
				if ms <= 200 {
					assert_eq!(v, 0.4);
					assert_eq!(w["MouthClose"], 0.3);
				}
				if (300..=400).contains(&ms) {
					assert_eq!(v, 0.8);
				}
				if ms >= 500 {
					assert_eq!(v, 0.);
					assert_eq!(w["MouthClose"], 0.);
				}
			}
		}
	}
	#[test]
	fn fresh_closed_jaw_after_a_skipped_tick_keeps_audio_suppressed() {
		let mut d = doc(&["JawOpen"]);
		let mut s = Speech::new(&d).unwrap();
		for tick in 0..=45 {
			let now = Duration::from_nanos(tick * 1_000_000_000 / 60);
			let mut frames = vec![frame(&AUTO, 0.8)];
			if tick == 0 || (15..=27).contains(&tick) || tick >= 34 {
				frames.push(frame(&["JawOpen"], 0.));
			}
			s.update_at(&mut d, &frames, now);
			let jaw = d.expression_weights.as_ref().unwrap().preset_weights["JawOpen"];
			if tick == 15 {
				assert_eq!(jaw, 0.8);
			}
			if tick >= 21 {
				assert_eq!(jaw, 0.);
			}
		}
	}

	#[test]
	fn tracked_zero_beats_audio_in_both_orders() {
		for reverse in [true, false] {
			let mut d = doc(&["jawOpen"]);
			let mut s = Speech::new(&d).unwrap();
			let mut inputs = [frame(&AUTO, 0.9), frame(&["Jaw_Open"], 0.)];
			if reverse {
				inputs.reverse();
			}
			assert!(s.update(&mut d, &inputs, None));
			assert_eq!(d.expression_weights.unwrap().preset_weights["jawOpen"], 0.);
		}
	}

	#[test]
	fn single_contact_survives_phase_offsets_then_releases_to_a() {
		for fps in [15u64, 20, 24, 30, 60] {
			for phase in 0..20 {
				let mut d = doc(&VRC);
				let mut s = Speech::new(&d).unwrap();
				let mut playback = super::super::motion_playback::Playback::default();
				let mut out = Vec::new();
				let mut j = 0u64;
				let mut closed = false;
				let mut reopened = false;
				for k in 0..fps / 2 {
					let now = (20 * k + phase) * 1_000_000_000 / (20 * fps);
					while j * 1_000_000_000 / 30 <= now {
						let mut f = frame(&AUTO, if j == 8 { 0. } else { 0.8 });
						f.header.sequence = j;
						f.header.expected_dt_ns = Some(33_333_333);
						if j == 8 {
							f.mouth.as_mut().unwrap().closed = 1.;
						}
						playback.push(&f, j * 1_000_000_000 / 30);
						j += 1;
					}
					out.clear();
					playback.sample(now, &mut out);
					s.update_at(&mut d, &out, Duration::from_nanos(now));
					let w = &d.expression_weights.as_ref().unwrap().preset_weights;
					if w[VRC[5]] == 1. {
						assert_eq!(w[VRC[0]], 0.);
						assert!(now.abs_diff(316_666_666) <= 33_333_334);
						closed = true;
					}
					if closed && w[VRC[0]] > 0.6 && now < 440_000_000 {
						reopened = true;
					}
				}
				assert!(closed && reopened, "{fps} fps, phase {phase}");
			}
		}
	}
}
