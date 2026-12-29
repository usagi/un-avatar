//! VRM アニメーション（`.vrma`、`VRMC_vrm_animation` 1.0）を読む。
//!
//! 骨の向きは、T ポーズを基準にした向きへ直して持つ。どのアバターの骨にも、同じ値から当てられる。
//! 座標は VRM 1.0 と同じ: +X がアバターの左、+Y が上、+Z が前。

use glam::{Affine3A, Mat4, Quat, Vec3};
use gltf::animation::{Interpolation, util::ReadOutputs};
use serde_json::Value;
use std::path::Path;
use un_avatar_io::ImportError;

/// VRM 1.0 の骨と、その親。親は必ず先に並ぶ。
pub const HUMAN_BONES: [(&str, Option<&str>); 53] = [
	("hips", None),
	("spine", Some("hips")),
	("chest", Some("spine")),
	("upperChest", Some("chest")),
	("neck", Some("upperChest")),
	("head", Some("neck")),
	("jaw", Some("head")),
	("leftUpperLeg", Some("hips")),
	("leftLowerLeg", Some("leftUpperLeg")),
	("leftFoot", Some("leftLowerLeg")),
	("leftToes", Some("leftFoot")),
	("rightUpperLeg", Some("hips")),
	("rightLowerLeg", Some("rightUpperLeg")),
	("rightFoot", Some("rightLowerLeg")),
	("rightToes", Some("rightFoot")),
	("leftShoulder", Some("upperChest")),
	("leftUpperArm", Some("leftShoulder")),
	("leftLowerArm", Some("leftUpperArm")),
	("leftHand", Some("leftLowerArm")),
	("rightShoulder", Some("upperChest")),
	("rightUpperArm", Some("rightShoulder")),
	("rightLowerArm", Some("rightUpperArm")),
	("rightHand", Some("rightLowerArm")),
	("leftThumbMetacarpal", Some("leftHand")),
	("leftThumbProximal", Some("leftThumbMetacarpal")),
	("leftThumbDistal", Some("leftThumbProximal")),
	("leftIndexProximal", Some("leftHand")),
	("leftIndexIntermediate", Some("leftIndexProximal")),
	("leftIndexDistal", Some("leftIndexIntermediate")),
	("leftMiddleProximal", Some("leftHand")),
	("leftMiddleIntermediate", Some("leftMiddleProximal")),
	("leftMiddleDistal", Some("leftMiddleIntermediate")),
	("leftRingProximal", Some("leftHand")),
	("leftRingIntermediate", Some("leftRingProximal")),
	("leftRingDistal", Some("leftRingIntermediate")),
	("leftLittleProximal", Some("leftHand")),
	("leftLittleIntermediate", Some("leftLittleProximal")),
	("leftLittleDistal", Some("leftLittleIntermediate")),
	("rightThumbMetacarpal", Some("rightHand")),
	("rightThumbProximal", Some("rightThumbMetacarpal")),
	("rightThumbDistal", Some("rightThumbProximal")),
	("rightIndexProximal", Some("rightHand")),
	("rightIndexIntermediate", Some("rightIndexProximal")),
	("rightIndexDistal", Some("rightIndexIntermediate")),
	("rightMiddleProximal", Some("rightHand")),
	("rightMiddleIntermediate", Some("rightMiddleProximal")),
	("rightMiddleDistal", Some("rightMiddleIntermediate")),
	("rightRingProximal", Some("rightHand")),
	("rightRingIntermediate", Some("rightRingProximal")),
	("rightRingDistal", Some("rightRingIntermediate")),
	("rightLittleProximal", Some("rightHand")),
	("rightLittleIntermediate", Some("rightLittleProximal")),
	("rightLittleDistal", Some("rightLittleIntermediate")),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ease {
	Step,
	Linear,
	Cubic,
	/// 止めと止めの間を、ゆっくり始めてゆっくり終える。
	Smooth,
}

/// 時刻の順に並ぶ値。`Cubic` は、1つの時刻に入り・値・出の3つを持つ。
#[derive(Clone, Debug, PartialEq)]
pub struct Track<T> {
	pub ease: Ease,
	pub times: Vec<f32>,
	pub values: Vec<T>,
}

pub trait Mix: Copy {
	fn mix(self, to: Self, k: f32) -> Self;
	/// 三次の補間。係数は、始まりの値・出の傾き・終わりの値・入りの傾きの順。
	fn cubic(parts: [Self; 4], k: [f32; 4]) -> Self;
}

impl Mix for f32 {
	fn mix(self, to: Self, k: f32) -> Self {
		self + (to - self) * k
	}
	fn cubic(p: [Self; 4], k: [f32; 4]) -> Self {
		p[0] * k[0] + p[1] * k[1] + p[2] * k[2] + p[3] * k[3]
	}
}

impl Mix for Vec3 {
	fn mix(self, to: Self, k: f32) -> Self {
		self.lerp(to, k)
	}
	fn cubic(p: [Self; 4], k: [f32; 4]) -> Self {
		p[0] * k[0] + p[1] * k[1] + p[2] * k[2] + p[3] * k[3]
	}
}

impl Mix for Quat {
	fn mix(self, to: Self, k: f32) -> Self {
		self.slerp(to, k)
	}
	fn cubic(p: [Self; 4], k: [f32; 4]) -> Self {
		let q = p[0] * k[0] + p[1] * k[1] + p[2] * k[2] + p[3] * k[3];
		if q.length_squared() > 1e-12 { q.normalize() } else { p[0] }
	}
}

impl<T: Mix> Track<T> {
	fn check(self) -> Option<Self> {
		let each = if self.ease == Ease::Cubic { 3 } else { 1 };
		let sound = !self.times.is_empty()
			&& self.values.len() == self.times.len() * each
			&& self.times.iter().all(|t| t.is_finite() && *t >= 0.)
			&& self.times.is_sorted();
		sound.then_some(self)
	}

	pub fn at(&self, time: f32) -> T {
		let value = |i: usize| self.values[if self.ease == Ease::Cubic { i * 3 + 1 } else { i }];
		let next = self.times.partition_point(|t| *t <= time);
		if next == 0 {
			return value(0);
		}
		if next == self.times.len() {
			return value(next - 1);
		}
		let (a, b) = (next - 1, next);
		let span = self.times[b] - self.times[a];
		let k = (time - self.times[a]) / span;
		match self.ease {
			Ease::Step => value(a),
			Ease::Linear => value(a).mix(value(b), k),
			Ease::Smooth => value(a).mix(value(b), k * k * (3. - 2. * k)),
			Ease::Cubic => {
				let (k2, k3) = (k * k, k * k * k);
				let parts = [value(a), self.values[a * 3 + 2], value(b), self.values[b * 3]];
				T::cubic(
					parts,
					[
						2. * k3 - 3. * k2 + 1.,
						span * (k3 - 2. * k2 + k),
						3. * k2 - 2. * k3,
						span * (k3 - k2),
					],
				)
			}
		}
	}
}

/// 1つの骨の向き。`before * 値 * after` が、T ポーズを基準にした向き。
#[derive(Clone, Debug, PartialEq)]
pub struct BoneTrack {
	/// [`HUMAN_BONES`] の番号。
	pub bone: usize,
	pub before: Quat,
	pub track: Track<Quat>,
	pub after: Quat,
}

impl BoneTrack {
	pub fn at(&self, time: f32) -> Quat {
		(self.before * self.track.at(time) * self.after).normalize()
	}
}

/// 腰の移動。`within` で、床を基準にした位置になる。
#[derive(Clone, Debug, PartialEq)]
pub struct HipsTrack {
	pub within: Affine3A,
	pub track: Track<Vec3>,
	/// T ポーズでの腰の高さ。
	pub height: f32,
}

impl HipsTrack {
	/// 腰の高さを 1 とした、T ポーズからのずれ。
	pub fn at(&self, time: f32) -> Vec3 {
		self.within.transform_point3(self.track.at(time)) / self.height - Vec3::Y
	}
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
	/// 秒。0 に近ければ、動かないポーズ。
	pub seconds: f32,
	pub bones: Vec<BoneTrack>,
	pub hips: Option<HipsTrack>,
	pub faces: Vec<(String, Track<f32>)>,
	/// 正面から見た、目の向き。
	pub look: Option<Track<Quat>>,
}

fn bad(text: impl Into<String>) -> ImportError {
	ImportError::Message(text.into())
}

pub fn load(path: &Path) -> Result<Clip, ImportError> {
	let bytes = std::fs::read(path).map_err(|e| bad(format!("read {}: {e}", path.display())))?;
	parse(&bytes)
}

pub fn parse(bytes: &[u8]) -> Result<Clip, ImportError> {
	let root = super::gltf_root_json_from_bytes(bytes)?;
	let extension = root["extensions"]
		.get("VRMC_vrm_animation")
		.ok_or_else(|| bad("not a VRM animation"))?;
	let (document, buffers, _) = gltf::import_slice(bytes).map_err(|e| bad(e.to_string()))?;
	let animation = document.animations().next().ok_or_else(|| bad("no animation in the file"))?;
	let nodes = Nodes::of(&document)?;

	let mut turns: Vec<Option<Track<Quat>>> = vec![None; nodes.local.len()];
	let mut moves: Vec<Option<Track<Vec3>>> = vec![None; nodes.local.len()];
	for channel in animation.channels() {
		let ease = match channel.sampler().interpolation() {
			Interpolation::Step => Ease::Step,
			Interpolation::Linear => Ease::Linear,
			Interpolation::CubicSpline => Ease::Cubic,
		};
		let reader = channel.reader(|buffer| buffers.get(buffer.index()).map(|data| &data.0[..]));
		let (Some(times), Some(outputs)) = (reader.read_inputs(), reader.read_outputs()) else {
			continue;
		};
		let (times, node) = (times.collect(), channel.target().node().index());
		match outputs {
			ReadOutputs::Rotations(values) => {
				let values = values.into_f32().map(Quat::from_array);
				// 傾きは長さ 1 ではないので、そのまま持つ。
				let values = if ease == Ease::Cubic {
					values.collect()
				} else {
					values.map(|q| q.try_normalize_or_identity()).collect()
				};
				turns[node] = Track { ease, times, values }.check();
			}
			ReadOutputs::Translations(values) => {
				moves[node] = Track {
					ease,
					times,
					values: values.map(Vec3::from_array).collect(),
				}
				.check()
			}
			_ => {}
		}
	}

	let mut clip = Clip::default();
	for (bone, (name, _)) in HUMAN_BONES.iter().enumerate() {
		let Some(node) = node_of(&extension["humanoid"]["humanBones"][name]).filter(|n| *n < nodes.local.len()) else {
			continue;
		};
		let rest = nodes.world_turn(node);
		if let Some(track) = turns[node].take() {
			let before = nodes.parent[node].map_or(Quat::IDENTITY, |p| nodes.world_turn(p));
			clip.bones.push(BoneTrack {
				bone,
				before,
				track,
				after: rest.inverse(),
			});
		}
		let height = nodes.world[node].w_axis.y;
		if *name == "hips"
			&& height > 1e-4
			&& let Some(track) = moves[node].take()
		{
			let within = nodes.parent[node].map_or(Mat4::IDENTITY, |p| nodes.world[p]);
			clip.hips = Some(HipsTrack {
				within: Affine3A::from_mat4(within),
				track,
				height,
			});
		}
	}
	for kind in ["preset", "custom"] {
		for (name, to) in extension["expressions"][kind].as_object().into_iter().flatten() {
			if let Some(track) = node_of(to).and_then(|n| moves.get_mut(n)?.take()) {
				let values = track.values.iter().map(|v| v.x).collect();
				clip.faces.push((
					name.clone(),
					Track {
						ease: track.ease,
						times: track.times,
						values,
					},
				));
			}
		}
	}
	clip.look = node_of(&extension["lookAt"]).and_then(|n| turns.get_mut(n)?.take());
	if clip.bones.is_empty() && clip.hips.is_none() && clip.faces.is_empty() && clip.look.is_none() {
		return Err(bad("nothing in the animation moves an avatar"));
	}
	let ends = clip
		.bones
		.iter()
		.map(|b| &b.track.times)
		.chain(clip.hips.iter().map(|h| &h.track.times));
	let ends = ends
		.chain(clip.faces.iter().map(|(_, t)| &t.times))
		.chain(clip.look.iter().map(|t| &t.times));
	clip.seconds = ends.filter_map(|t| t.last().copied()).fold(0., f32::max);
	Ok(clip)
}

fn node_of(entry: &Value) -> Option<usize> {
	entry["node"].as_u64().and_then(|n| usize::try_from(n).ok())
}

trait Tidy {
	fn try_normalize_or_identity(self) -> Quat;
}

impl Tidy for Quat {
	fn try_normalize_or_identity(self) -> Quat {
		if self.is_finite() && self.length_squared() > 1e-8 {
			self.normalize()
		} else {
			Quat::IDENTITY
		}
	}
}

struct Nodes {
	parent: Vec<Option<usize>>,
	local: Vec<(Quat, Mat4)>,
	world: Vec<Mat4>,
}

impl Nodes {
	fn of(document: &gltf::Document) -> Result<Self, ImportError> {
		let count = document.nodes().len();
		let mut nodes = Self {
			parent: vec![None; count],
			local: Vec::with_capacity(count),
			world: vec![Mat4::IDENTITY; count],
		};
		for node in document.nodes() {
			let (at, turn, scale) = node.transform().decomposed();
			let turn = Quat::from_array(turn).try_normalize_or_identity();
			nodes
				.local
				.push((turn, Mat4::from_scale_rotation_translation(scale.into(), turn, at.into())));
			for child in node.children() {
				nodes.parent[child.index()] = Some(node.index());
			}
		}
		for i in 0..count {
			nodes.world[i] = nodes.up(i)?.into_iter().rev().fold(Mat4::IDENTITY, |m, n| m * nodes.local[n].1);
		}
		Ok(nodes)
	}

	/// 自分から根まで。
	fn up(&self, from: usize) -> Result<Vec<usize>, ImportError> {
		let path: Vec<_> = std::iter::successors(Some(from), |i| self.parent[*i])
			.take(self.parent.len() + 1)
			.collect();
		if path.len() > self.parent.len() {
			Err(bad("the nodes form a ring"))
		} else {
			Ok(path)
		}
	}

	fn world_turn(&self, node: usize) -> Quat {
		std::iter::successors(Some(node), |i| self.parent[*i])
			.fold(Quat::IDENTITY, |q, i| self.local[i].0 * q)
			.normalize()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 腰と左腕だけの、骨の向きをわざと回したファイル。腰の親は 100 分の 1。
	fn file(extension: &str) -> Vec<u8> {
		let turned = Quat::from_rotation_x(1.2);
		let mut data: Vec<f32> = vec![0., 2.];
		data.extend(turned.inverse().to_array());
		// 左腕を、前後の軸で 90 度下ろす。
		data.extend((turned.inverse() * Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2)).to_array());
		data.extend([0., 100., 0., 0., 80., 50., 0.25, 0., 0., 1., 0., 0.]);
		let bytes: Vec<u8> = data.iter().flat_map(|v| v.to_le_bytes()).collect();
		let t = turned.to_array();
		// 腕は、親の回転を打ち消して T ポーズになる。
		let json = format!(
			r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0,3]}}],{extension}
			"nodes":[{{"scale":[0.01,0.01,0.01],"children":[1]}},{{"translation":[0,100,0],"rotation":[{},{},{},{}],"children":[2]}},{{"rotation":[{},{},{},{}]}},{{}}],
			"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteLength":{}}}],
			"accessors":[
				{{"bufferView":0,"componentType":5126,"count":2,"type":"SCALAR","min":[0],"max":[2]}},
				{{"bufferView":0,"byteOffset":8,"componentType":5126,"count":2,"type":"VEC4"}},
				{{"bufferView":0,"byteOffset":40,"componentType":5126,"count":2,"type":"VEC3"}},
				{{"bufferView":0,"byteOffset":64,"componentType":5126,"count":2,"type":"VEC3"}}],
			"animations":[{{"samplers":[{{"input":0,"output":1}},{{"input":0,"output":2}},{{"input":0,"output":3}}],
				"channels":[{{"sampler":0,"target":{{"node":2,"path":"rotation"}}}},{{"sampler":1,"target":{{"node":1,"path":"translation"}}}},{{"sampler":2,"target":{{"node":3,"path":"translation"}}}}]}}]}}"#,
			t[0],
			t[1],
			t[2],
			t[3],
			-t[0],
			-t[1],
			-t[2],
			t[3],
			bytes.len(),
			bytes.len()
		);
		let mut json = json.into_bytes();
		json.resize(json.len().next_multiple_of(4), b' ');
		let mut out = b"glTF".to_vec();
		for n in [2, 12 + 8 + json.len() + 8 + bytes.len(), json.len()] {
			out.extend((n as u32).to_le_bytes());
		}
		out.extend(b"JSON");
		out.extend(json);
		out.extend((bytes.len() as u32).to_le_bytes());
		out.extend(b"BIN\0");
		out.extend(bytes);
		out
	}

	const EXTENSION: &str = r#""extensionsUsed":["VRMC_vrm_animation"],"extensions":{"VRMC_vrm_animation":{"specVersion":"1.0",
		"humanoid":{"humanBones":{"hips":{"node":1},"leftUpperArm":{"node":2}}},"expressions":{"preset":{"happy":{"node":3}}}}},"#;

	#[test]
	fn turns_are_told_from_the_t_pose_whatever_way_the_bones_point() {
		let clip = parse(&file(EXTENSION)).unwrap();
		assert_eq!(
			(clip.seconds, clip.bones.len(), HUMAN_BONES[clip.bones[0].bone].0),
			(2., 1, "leftUpperArm")
		);
		assert!(clip.bones[0].at(0.).angle_between(Quat::IDENTITY) < 1e-3);
		assert!((clip.bones[0].at(2.) * Vec3::X - Vec3::NEG_Y).length() < 1e-3);
		assert!((clip.bones[0].at(1.) * Vec3::X - Vec3::new(1., -1., 0.).normalize()).length() < 1e-3);
		let hips = clip.hips.unwrap();
		assert!(hips.at(0.).length() < 1e-4 && (hips.at(2.) - Vec3::new(0., -0.2, 0.5)).length() < 1e-4);
		assert_eq!((clip.faces[0].0.as_str(), clip.faces[0].1.at(1.)), ("happy", 0.625));
	}

	#[test]
	fn other_files_are_refused() {
		assert!(parse(&file("")).is_err());
		assert!(parse(b"glTF").is_err());
		assert!(parse(b"hello").is_err());
	}

	#[test]
	fn tracks_hold_their_ends_and_follow_their_curves() {
		let of = |ease, values: Vec<f32>| Track {
			ease,
			times: vec![1., 3.],
			values,
		};
		let line = of(Ease::Linear, vec![0., 4.]);
		assert_eq!([0., 1., 2., 3., 9.].map(|t| line.at(t)), [0., 0., 2., 4., 4.]);
		assert_eq!([2.9, 3.].map(|t| of(Ease::Step, vec![0., 4.]).at(t)), [0., 4.]);
		// 傾きが直線と同じなら、三次でも直線になる。
		let curve = of(Ease::Cubic, vec![9., 0., 2., 2., 4., 9.]);
		assert!([1.5, 2., 2.5].iter().all(|t| (curve.at(*t) - line.at(*t)).abs() < 1e-5));
		assert!(of(Ease::Cubic, vec![0., 4.]).check().is_none());
	}
}
