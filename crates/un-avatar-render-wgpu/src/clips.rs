//! ポーズとダンスの再生。`.vrma` と、初めから持っている短い動き。
//!
//! 届いた動きと待ち姿の後に重ねる。動きの付いた骨だけを受け持ち、ほかの骨は届いたとおりに動き続ける。
//! 当てる前の姿を控え、次のコマの前に戻すので、終われば元の動きがそのまま続く。

use super::{Mat4, Quat, UnaDocument, UnaSceneNode, Vec3, humanoid_node_index, scene_parent_indices};
use std::{
	collections::{BTreeMap, HashSet},
	path::PathBuf,
	sync::{Arc, OnceLock},
	thread::JoinHandle,
	time::Instant,
};
use un_avatar_io_vrm::vrma::{BoneTrack, Clip, Ease, HUMAN_BONES, HipsTrack, Track, load};
use un_motion_frame::*;

const RISE: f32 = 0.35;
const FALL: f32 = 0.45;
/// これより短い物は、動かないポーズとして持ち続ける。
const STILL: f32 = 0.05;
/// 繰り返しの継ぎ目が離れている時に、つなぐ時間。
const SEAM: f32 = 0.3;

/// 人が足した動き。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct ClipFile {
	pub id: String,
	pub path: PathBuf,
	#[serde(rename = "loop")]
	pub repeat: bool,
}

enum Stored {
	Loading(JoinHandle<Result<Clip, String>>),
	Ready(Arc<Clip>),
	Failed,
}

struct Entry {
	file: ClipFile,
	stored: Stored,
}

/// アバターの骨1本分の当て方。向きは `before * (並びの積) * after`。
struct Joint {
	node: usize,
	before: Quat,
	after: Quat,
	/// `Clip::bones` の番号。アバターに無い親の骨の分も、親から順に掛ける。
	turns: Vec<usize>,
}

struct Layer {
	id: String,
	clip: Arc<Clip>,
	repeat: bool,
	/// 継ぎ目をならす秒数。
	seam: f32,
	time: f32,
	strength: f32,
	/// 次の動きが上に重なり切るまで待ってから、下がり始める。
	leave: Option<f32>,
	joints: Option<Vec<Joint>>,
	hips: Option<Hips>,
}

struct Hips {
	node: usize,
	/// 腰の高さ 1 分のずれを、親の骨から見たずれへ直す。
	within: glam::Mat3,
}

#[derive(Default)]
struct Kept {
	nodes: Vec<(usize, [f32; 16])>,
	faces: Vec<(String, Option<f32>)>,
}

#[derive(Default)]
pub(super) struct Clips {
	files: Vec<Entry>,
	layers: Vec<Layer>,
	/// 読み込みを待っている動き。
	wanted: Option<String>,
	kept: Kept,
	last: Option<Instant>,
}

/// 目と表情を当てるために、呼び手へ渡すコマ。
pub(super) struct Face {
	pub frame: UNMotionFrame,
	strength: f32,
}

impl Clips {
	/// 足した動きの一覧を替える。読み込みは別のスレッドで進む。
	pub fn set_files(&mut self, files: Vec<ClipFile>) {
		let mut old = std::mem::take(&mut self.files);
		for file in files {
			let entry = match old
				.iter()
				.position(|e| e.file.id == file.id && e.file.path == file.path && !matches!(e.stored, Stored::Failed))
			{
				Some(at) => Entry {
					stored: old.swap_remove(at).stored,
					file,
				},
				None => {
					let path = file.path.clone();
					let read = std::thread::spawn(move || load(&path).map_err(|e| e.to_string()));
					Entry {
						file,
						stored: Stored::Loading(read),
					}
				}
			};
			if let Some(layer) = self.layers.iter_mut().find(|l| l.id == entry.file.id) {
				layer.repeat = entry.file.repeat;
			}
			self.files.push(entry);
		}
		for gone in &old {
			if self.files.iter().all(|e| e.file.id != gone.file.id) {
				self.stop(&gone.file.id);
			}
		}
	}

	/// 読めなかった動きの ID。
	pub fn failed(&self) -> Vec<String> {
		self.files
			.iter()
			.filter(|e| matches!(e.stored, Stored::Failed))
			.map(|e| e.file.id.clone())
			.collect()
	}

	pub fn playing(&self) -> Option<&str> {
		self.wanted
			.as_deref()
			.or_else(|| self.layers.iter().rev().find(|l| l.leave.is_none()).map(|l| l.id.as_str()))
	}

	fn stop(&mut self, id: &str) {
		self.wanted.take_if(|w| w == id);
		for layer in self.layers.iter_mut().filter(|l| l.id == id && l.leave.is_none()) {
			layer.leave = Some(0.);
		}
	}

	/// 再生する。いま再生している物をもう一度選ぶか、`None` なら止める。
	pub fn play(&mut self, id: Option<&str>) -> Result<(), String> {
		let now = self.playing().map(String::from);
		let Some(id) = id.filter(|id| now.as_deref() != Some(id)) else {
			if let Some(now) = now {
				self.stop(&now);
			}
			return Ok(());
		};
		if let Some(clip) = built_in(id) {
			self.start(id, clip, false);
			return Ok(());
		}
		let entry = self
			.files
			.iter()
			.find(|e| e.file.id == id)
			.ok_or_else(|| format!("unknown motion `{id}`"))?;
		match &entry.stored {
			Stored::Ready(clip) => {
				let (clip, repeat) = (clip.clone(), entry.file.repeat);
				self.start(id, clip, repeat);
			}
			Stored::Loading(_) => self.wanted = Some(id.to_string()),
			Stored::Failed => return Err(format!("motion `{id}` could not be read")),
		}
		Ok(())
	}

	fn start(&mut self, id: &str, clip: Arc<Clip>, repeat: bool) {
		self.wanted = None;
		for layer in &mut self.layers {
			layer.leave.get_or_insert(RISE);
		}
		let seam = if clip.seconds > SEAM * 3. && jumps(&clip) { SEAM } else { 0. };
		self.layers.push(Layer {
			id: id.to_string(),
			clip,
			repeat,
			seam,
			time: 0.,
			strength: 0.,
			leave: None,
			joints: None,
			hips: None,
		});
	}

	/// 体が替わった。続きは、新しい体の骨に当て直す。
	pub fn reset_rig(&mut self) {
		self.kept = Kept::default();
		for layer in &mut self.layers {
			(layer.joints, layer.hips) = (None, None);
		}
	}

	pub fn active(&self) -> bool {
		!self.layers.is_empty()
			|| !self.kept.nodes.is_empty()
			|| !self.kept.faces.is_empty()
			|| self.files.iter().any(|e| matches!(e.stored, Stored::Loading(_)))
	}

	/// 届いた動きを当てる前に、重ねる前の姿へ戻す。
	pub fn restore(&mut self, doc: &mut UnaDocument) {
		let kept = std::mem::take(&mut self.kept);
		if let Some(scene) = &mut doc.scene {
			for (node, transform) in kept.nodes {
				scene.nodes[node].transform = transform;
			}
		}
		if let Some(weights) = &mut doc.expression_weights {
			for (name, value) in kept.faces {
				match value {
					Some(value) => weights.preset_weights.insert(name, value),
					None => weights.preset_weights.remove(&name),
				};
			}
		}
	}

	/// 時を進める。重ねる物があれば `true`。
	pub fn step(&mut self, now: Instant) -> bool {
		self.receive();
		let seconds = self
			.last
			.replace(now)
			.map_or(0., |last| now.saturating_duration_since(last).as_secs_f32().min(0.25));
		if self.layers.is_empty() {
			self.last = None;
			return false;
		}
		for layer in &mut self.layers {
			let still = layer.clip.seconds < STILL;
			let end = !still && !layer.repeat && layer.time >= layer.clip.seconds;
			// 終わる少し前から戻し始めると決めポーズが欠けるので、最後の姿のまま戻す。
			if end && layer.leave.is_none() {
				layer.leave = Some(0.);
			}
			match &mut layer.leave {
				Some(wait) if *wait > 0. => *wait -= seconds,
				Some(_) => layer.strength -= seconds / FALL,
				None => layer.strength = (layer.strength + seconds / RISE).min(1.),
			}
			layer.time += seconds;
			if layer.repeat && !still {
				while layer.time >= layer.clip.seconds {
					layer.time -= layer.clip.seconds;
				}
			}
		}
		self.layers.retain(|l| l.leave.is_none() || l.strength > 0.);
		!self.layers.is_empty()
	}

	fn receive(&mut self) {
		for entry in &mut self.files {
			if !matches!(&entry.stored, Stored::Loading(read) if read.is_finished()) {
				continue;
			}
			let Stored::Loading(read) = std::mem::replace(&mut entry.stored, Stored::Failed) else {
				continue;
			};
			match read.join().unwrap_or_else(|_| Err("the reader stopped".into())) {
				Ok(clip) => entry.stored = Stored::Ready(Arc::new(clip)),
				Err(error) => eprintln!("un-avatar-renderer: motion `{}`: {error}", entry.file.id),
			}
		}
		if let Some(id) = self.wanted.take()
			&& let Some(entry) = self.files.iter().find(|e| e.file.id == id)
		{
			match &entry.stored {
				Stored::Loading(_) => self.wanted = Some(id),
				Stored::Ready(clip) => {
					let (clip, repeat) = (clip.clone(), entry.file.repeat);
					self.start(&id, clip, repeat);
				}
				Stored::Failed => {}
			}
		}
	}

	/// 骨へ重ねる。`eyes` は、後で目の向きを当てる骨。返すコマは、下の層から順に当てる。
	pub fn lay(&mut self, doc: &mut UnaDocument, rest: &[UnaSceneNode], eyes: [Option<usize>; 2]) -> Vec<Face> {
		for layer in &mut self.layers {
			if layer.joints.is_none() {
				let (joints, hips) = bind(&layer.clip, doc, rest).unwrap_or_default();
				(layer.joints, layer.hips) = (Some(joints), hips);
			}
		}
		let Some(scene) = &mut doc.scene else { return Vec::new() };
		let mut seen = HashSet::new();
		for layer in &self.layers {
			let look = eyes.into_iter().flatten().filter(|_| layer.clip.look.is_some());
			for node in layer
				.joints
				.iter()
				.flatten()
				.map(|j| j.node)
				.chain(layer.hips.iter().map(|h| h.node))
				.chain(look)
			{
				if seen.insert(node) {
					self.kept.nodes.push((node, scene.nodes[node].transform));
				}
			}
		}
		let mut faces = Vec::new();
		for layer in &self.layers {
			let k = ease(layer.strength.clamp(0., 1.));
			for joint in layer.joints.iter().flatten() {
				let turn = joint
					.turns
					.iter()
					.fold(Quat::IDENTITY, |q, i| q * layer.bone(&layer.clip.bones[*i]));
				let node = &mut scene.nodes[joint.node].transform;
				let (scale, now, at) = Mat4::from_cols_array(node).to_scale_rotation_translation();
				let turn = now.slerp((joint.before * turn * joint.after).normalize(), k);
				*node = Mat4::from_scale_rotation_translation(scale, turn, at).to_cols_array();
			}
			if let (Some(hips), Some(track)) = (&layer.hips, &layer.clip.hips) {
				let shift = hips.within * layer.over_seam(|t| track.at(t), |a, b, k| a.lerp(b, k)) * k;
				let node = &mut scene.nodes[hips.node].transform;
				for (value, by) in node[12..15].iter_mut().zip(shift.to_array()) {
					*value += by;
				}
			}
			if let Some(frame) = layer.face() {
				faces.push(Face { frame, strength: k });
			}
		}
		faces
	}

	/// 表情と目を、`put` で当ててから、いまの強さで混ぜる。
	pub fn face(&mut self, doc: &mut UnaDocument, face: Face, eyes: [Option<usize>; 2], put: impl FnOnce(&mut UnaDocument, UNMotionFrame)) {
		let turn = |doc: &UnaDocument, node: usize| doc.scene.as_ref().map(|s| Mat4::from_cols_array(&s.nodes[node].transform));
		let weights = |doc: &UnaDocument| {
			doc.expression_weights
				.as_ref()
				.map(|w| w.preset_weights.clone())
				.unwrap_or_default()
		};
		let (before, looked) = (weights(doc), eyes.map(|e| Some((e?, turn(doc, e?)?))));
		put(doc, face.frame);
		for (node, old) in looked.into_iter().flatten() {
			if let Some(scene) = &mut doc.scene {
				let new = &mut scene.nodes[node].transform;
				let (scale, from, at) = old.to_scale_rotation_translation();
				let to = Mat4::from_cols_array(new).to_scale_rotation_translation().1;
				*new = Mat4::from_scale_rotation_translation(scale, from.slerp(to, face.strength), at).to_cols_array();
			}
		}
		for (name, value) in doc.expression_weights.iter_mut().flat_map(|w| &mut w.preset_weights) {
			let old = before.get(name).copied();
			if old == Some(*value) {
				continue;
			}
			if self.kept.faces.iter().all(|(known, _)| known != name) {
				self.kept.faces.push((name.clone(), old));
			}
			let from = old.unwrap_or(0.);
			*value = from + (*value - from) * face.strength;
		}
	}
}

impl Layer {
	/// 継ぎ目の手前では、始まりの姿へ寄せていく。
	fn over_seam<T>(&self, at: impl Fn(f32) -> T, mix: impl Fn(T, T, f32) -> T) -> T {
		let left = self.clip.seconds - self.time;
		if !self.repeat || self.seam <= 0. || left >= self.seam {
			return at(self.time);
		}
		mix(at(self.time), at(0.), ease((1. - left / self.seam).clamp(0., 1.)))
	}

	fn bone(&self, bone: &BoneTrack) -> Quat {
		self.over_seam(|t| bone.at(t), |a, b, k| a.slerp(b, k))
	}

	fn face(&self) -> Option<UNMotionFrame> {
		let (faces, look) = (&self.clip.faces, &self.clip.look);
		if faces.is_empty() && look.is_none() {
			return None;
		}
		let mut frame = UNMotionFrame::new(0);
		frame.header.coordinate_space = CoordinateSpace::UNMotion;
		frame.face = (!faces.is_empty()).then(|| FaceMotion {
			tracking_state: TrackingState::Valid,
			confidence: 1.,
			head: None,
			expressions: faces
				.iter()
				.map(|(name, track)| ExpressionSample {
					name: name.clone(),
					value: track.at(self.time).clamp(0., 1.),
					confidence: 1.,
					source_index: None,
					state: SampleState::Valid,
				})
				.collect(),
		});
		frame.eyes = look.as_ref().map(|track| {
			let front = track.at(self.time) * Vec3::Z;
			EyeMotion {
				tracking_state: TrackingState::Valid,
				confidence: 1.,
				left_gaze: None,
				right_gaze: None,
				combined_gaze: Some(GazeSample {
					origin: None,
					// UNMF は +X が本人の右。
					direction: Vec3f {
						x: -front.x,
						y: front.y,
						z: front.z,
					},
					target: None,
					confidence: 1.,
					source_index: None,
				}),
				blink_left: None,
				blink_right: None,
			}
		});
		Some(frame)
	}
}

fn ease(t: f32) -> f32 {
	t * t * (3. - 2. * t)
}

/// 始まりと終わりの姿が離れているか。
fn jumps(clip: &Clip) -> bool {
	clip.bones.iter().any(|b| b.at(0.).angle_between(b.at(clip.seconds)) > 0.05)
		|| clip.hips.as_ref().is_some_and(|h| h.at(0.).distance(h.at(clip.seconds)) > 0.02)
}

/// 名前の候補。親指の呼び方は、VRM 0.x と Unity では1つずつずれる。
fn names(bone: &str, old_thumb: bool) -> String {
	if !old_thumb {
		return bone.to_string();
	}
	bone.replace("ThumbProximal", "ThumbIntermediate")
		.replace("ThumbMetacarpal", "ThumbProximal")
}

fn bind(clip: &Clip, doc: &UnaDocument, rest: &[UnaSceneNode]) -> Option<(Vec<Joint>, Option<Hips>)> {
	let profile = doc.humanoid_profile.as_ref()?;
	let parents = scene_parent_indices(doc.scene.as_ref()?);
	let old_thumb = humanoid_node_index(profile, &["leftThumbIntermediate", "rightThumbIntermediate"]).is_some();
	let nodes: Vec<Option<usize>> = HUMAN_BONES
		.iter()
		.map(|(name, _)| humanoid_node_index(profile, &[&names(name, old_thumb)]).filter(|n| *n < rest.len()))
		.collect();
	let place = |node: usize| {
		let path = std::iter::successors(Some(node), |i| parents.get(*i).copied().flatten()).take(rest.len());
		path.fold(Mat4::IDENTITY, |m, i| Mat4::from_cols_array(&rest[i].transform) * m)
	};
	let turn = |node: Option<usize>| node.map_or(Quat::IDENTITY, |n| place(n).to_scale_rotation_translation().1.normalize());
	let of = |name: &str| HUMAN_BONES.iter().position(|(n, _)| *n == name);
	let at = |name: &str| Some(place(nodes[of(name)?]?).w_axis.truncate());
	// アバターの向き。左右の腕の付け根と腰から決める。
	let (left, right, hips) = (at("leftUpperArm")?, at("rightUpperArm")?, at("hips")?);
	let x = (left - right).try_normalize()?;
	let z = x.cross((left + right) * 0.5 - hips).try_normalize()?;
	let basis = Quat::from_mat3(&glam::Mat3::from_cols(x, z.cross(x), z)).normalize();
	// 腕を下げ気味に作られたアバターでも、同じ姿になるように、腕を真横へ伸ばす回し方を足す。
	let mut straight = vec![Quat::IDENTITY; HUMAN_BONES.len()];
	for (i, (name, parent)) in HUMAN_BONES.iter().enumerate() {
		let (side, sign) = if name.starts_with("left") { ("left", 1.) } else { ("right", -1.) };
		let next = match name.strip_prefix(side) {
			Some("UpperArm") => "LowerArm",
			Some("LowerArm") => "Hand",
			_ => {
				// 手と指は、腕に付いて行く。
				let hangs = name.ends_with("Hand") || ["Thumb", "Index", "Middle", "Ring", "Little"].iter().any(|f| name.contains(f));
				if let (true, Some(parent)) = (hangs, parent.and_then(of)) {
					straight[i] = straight[parent];
				}
				continue;
			}
		};
		if let (Some(from), Some(to)) = (at(name), at(&format!("{side}{next}")))
			&& let Some(along) = (to - from).try_normalize()
		{
			straight[i] = Quat::from_rotation_arc(along, basis * Vec3::new(sign, 0., 0.));
		}
	}
	let mut joints = Vec::new();
	for (i, node) in nodes.iter().enumerate() {
		let Some(node) = *node else { continue };
		let mut chain = vec![i];
		let mut parent = HUMAN_BONES[i].1.and_then(of);
		while let Some(p) = parent.filter(|p| nodes[*p].is_none()) {
			chain.push(p);
			parent = HUMAN_BONES[p].1.and_then(of);
		}
		let turns: Vec<usize> = chain
			.iter()
			.rev()
			.filter_map(|bone| clip.bones.iter().position(|b| b.bone == *bone))
			.collect();
		if turns.is_empty() || joints.iter().any(|j: &Joint| j.node == node) {
			continue;
		}
		let bent = parent.map_or(Quat::IDENTITY, |p| straight[p]);
		joints.push(Joint {
			node,
			before: (turn(parents[node]).inverse() * bent.inverse() * basis).normalize(),
			after: (basis.inverse() * straight[i] * turn(Some(node))).normalize(),
			turns,
		});
	}
	let hips = clip.hips.as_ref().and(nodes[0]).map(|node| {
		let within = parents[node].map_or(Mat4::IDENTITY, place);
		Hips {
			node,
			within: glam::Mat3::from_mat4(within).inverse() * glam::Mat3::from_quat(basis) * hips.y.max(1e-3),
		}
	});
	Some((joints, hips))
}

/// どのアバターでも使える、短い動き。
pub(crate) const BUILT_IN: [&str; 4] = ["wave", "bow", "nod", "cheer"];

fn built_in(id: &str) -> Option<Arc<Clip>> {
	static MADE: OnceLock<BTreeMap<&'static str, Arc<Clip>>> = OnceLock::new();
	MADE.get_or_init(|| BUILT_IN.map(|id| (id, Arc::new(make(id)))).into())
		.get(id)
		.cloned()
}

/// `(骨, [(秒, x, y, z の度数)])`。腕は、T ポーズから見た向き。
type Keys<'a> = (&'a str, &'a [(f32, [f32; 3])]);

fn make(id: &str) -> Clip {
	let turn = |[x, y, z]: [f32; 3]| {
		Quat::from_rotation_z(z.to_radians()) * Quat::from_rotation_y(y.to_radians()) * Quat::from_rotation_x(x.to_radians())
	};
	let clip = |keys: &[Keys<'_>], hips: &[(f32, f32)]| {
		let bones: Vec<_> = keys
			.iter()
			.map(|(name, keys)| BoneTrack {
				bone: HUMAN_BONES.iter().position(|(n, _)| n == name).expect("a VRM bone"),
				before: Quat::IDENTITY,
				track: Track {
					ease: Ease::Smooth,
					times: keys.iter().map(|k| k.0).collect(),
					values: keys.iter().map(|k| turn(k.1)).collect(),
				},
				after: Quat::IDENTITY,
			})
			.collect();
		let hips = (!hips.is_empty()).then(|| HipsTrack {
			within: Default::default(),
			track: Track {
				ease: Ease::Smooth,
				times: hips.iter().map(|k| k.0).collect(),
				values: hips.iter().map(|k| Vec3::new(0., 1. + k.1, 0.)).collect(),
			},
			height: 1.,
		});
		let seconds = keys.iter().filter_map(|(_, k)| k.last()).map(|k| k.0).fold(0., f32::max);
		Clip {
			seconds,
			bones,
			hips,
			..Default::default()
		}
	};
	const OPEN: &[(f32, [f32; 3])] = &[(0., [0.; 3])];
	match id {
		"wave" => clip(
			&[
				("rightUpperArm", &[(0., [0., 22., 42.]), (2.6, [0., 22., 42.])]),
				(
					"rightLowerArm",
					&[
						(0., [-80., 0., -128.]),
						(0.45, [-80., 0., -146.]),
						(0.8, [-80., 0., -108.]),
						(1.15, [-80., 0., -146.]),
						(1.5, [-80., 0., -108.]),
						(1.85, [-80., 0., -146.]),
						(2.2, [-80., 0., -112.]),
						(2.6, [-80., 0., -128.]),
					],
				),
				(
					"rightHand",
					&[
						(0., [0.; 3]),
						(0.45, [0., 0., -8.]),
						(0.8, [0., 0., 10.]),
						(1.15, [0., 0., -8.]),
						(1.5, [0., 0., 10.]),
						(1.85, [0., 0., -8.]),
						(2.2, [0., 0., 8.]),
						(2.6, [0.; 3]),
					],
				),
				("rightIndexProximal", OPEN),
				("rightIndexIntermediate", OPEN),
				("rightIndexDistal", OPEN),
				("rightMiddleProximal", OPEN),
				("rightMiddleIntermediate", OPEN),
				("rightMiddleDistal", OPEN),
				("rightRingProximal", OPEN),
				("rightRingIntermediate", OPEN),
				("rightRingDistal", OPEN),
				("rightLittleProximal", OPEN),
				("rightLittleIntermediate", OPEN),
				("rightLittleDistal", OPEN),
			],
			&[],
		),
		"bow" => clip(
			&[
				(
					"spine",
					&[(0., [0.; 3]), (0.7, [20., 0., 0.]), (1.4, [20., 0., 0.]), (2.2, [0.; 3])],
				),
				(
					"chest",
					&[(0., [0.; 3]), (0.7, [16., 0., 0.]), (1.4, [16., 0., 0.]), (2.2, [0.; 3])],
				),
				("neck", &[(0., [0.; 3]), (0.7, [8., 0., 0.]), (1.4, [8., 0., 0.]), (2.2, [0.; 3])]),
				("head", &[(0., [0.; 3]), (0.7, [9., 0., 0.]), (1.4, [9., 0., 0.]), (2.2, [0.; 3])]),
			],
			&[],
		),
		"nod" => clip(
			&[
				(
					"neck",
					&[
						(0., [0.; 3]),
						(0.22, [7., 0., 0.]),
						(0.48, [0.; 3]),
						(0.72, [6., 0., 0.]),
						(1.05, [0.; 3]),
					],
				),
				(
					"head",
					&[
						(0., [0.; 3]),
						(0.22, [13., 0., 0.]),
						(0.48, [-1., 0., 0.]),
						(0.72, [11., 0., 0.]),
						(1.05, [0.; 3]),
					],
				),
			],
			&[],
		),
		_ => clip(
			&[
				(
					"leftUpperArm",
					&[
						(0., [0., -10., 40.]),
						(0.35, [0., -10., 58.]),
						(0.7, [0., -10., 44.]),
						(1.05, [0., -10., 58.]),
						(2., [0., -10., 54.]),
					],
				),
				(
					"rightUpperArm",
					&[
						(0., [0., 10., -40.]),
						(0.35, [0., 10., -58.]),
						(0.7, [0., 10., -44.]),
						(1.05, [0., 10., -58.]),
						(2., [0., 10., -54.]),
					],
				),
				(
					"leftLowerArm",
					&[
						(0., [0., 0., 40.]),
						(0.35, [0., 0., 14.]),
						(0.7, [0., 0., 34.]),
						(1.05, [0., 0., 14.]),
						(2., [0., 0., 18.]),
					],
				),
				(
					"rightLowerArm",
					&[
						(0., [0., 0., -40.]),
						(0.35, [0., 0., -14.]),
						(0.7, [0., 0., -34.]),
						(1.05, [0., 0., -14.]),
						(2., [0., 0., -18.]),
					],
				),
				("chest", &[(0., [0.; 3]), (0.35, [-5., 0., 0.]), (2., [-4., 0., 0.])]),
				("head", &[(0., [0.; 3]), (0.35, [-5., 0., 0.]), (2., [-3., 0., 0.])]),
			],
			&[(0., 0.), (0.35, 0.06), (0.65, 0.), (0.75, 0.), (1.05, 0.06), (1.35, 0.)],
		),
	}
}

#[cfg(test)]
#[path = "clips_tests.rs"]
mod tests;
