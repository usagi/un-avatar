//! 手の合図。届いた指の形を VRChat と同じ8つに分け、アバターが持つ FX の段で表情を選ぶ。
//!
//! FX のうち動かすのは、手の合図で顔の形が変わる段だけ。ほかの段は小物やメニューの物で、別の所が受け持つ。
//! 素の顔と違う形だけを書き、口の動きなど、合図が触らない所は届いた動きに任せる。

use glam::{Quat, Vec3};
use serde_json::Value;
use std::{
	collections::{BTreeMap, BTreeSet},
	sync::{Arc, RwLock, Weak},
	time::{Duration, Instant},
};
use un_avatar_core::{UnaDocument, UnaMeshBuffers, UnaSceneSnapshot};
use un_motion_frame::{Finger, HandMotion, TrackingState, UNMotionFrame};

type Values = BTreeMap<String, f32>;

const NONE: u8 = 0;
/// 選んだ顔へ移る秒数。
const CHOOSE_SECONDS: f32 = 0.15;
const FIST: u8 = 1;
const OPEN: u8 = 2;
const POINT: u8 = 3;
const VICTORY: u8 = 4;
const ROCK: u8 = 5;
const GUN: u8 = 6;
const THUMB_UP: u8 = 7;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Bend {
	Straight,
	#[default]
	Between,
	Folded,
}

impl Bend {
	/// 境目で行き来しないよう、いまの形に留まりやすくする。値は曲がりの合計、単位は度。
	fn next(self, degrees: f32, straight: f32, folded: f32) -> Self {
		const STAY: f32 = 12.;
		let (straight, folded) = match self {
			Self::Straight => (straight + STAY, folded),
			Self::Between => (straight, folded),
			Self::Folded => (straight, folded - STAY),
		};
		if degrees < straight {
			Self::Straight
		} else if degrees > folded {
			Self::Folded
		} else {
			Self::Between
		}
	}
}

#[derive(Default)]
struct Hand {
	fingers: [Bend; 5],
	/// 4本の指が伸び、しかも開いている。力を抜いた手と見分ける。
	spread: bool,
	shown: u8,
	next: Option<(u8, Instant)>,
	seen: Option<Instant>,
}

impl Hand {
	fn read(&mut self, hand: &HandMotion, now: Instant) {
		// 見失った後に送られてくる「前の形のまま」は、新しい合図にしない。
		if !matches!(
			hand.tracking_state,
			TrackingState::Valid | TrackingState::Partial | TrackingState::Unknown
		) {
			return;
		}
		let mut bent = [None; 5];
		let mut side = [0f32; 5];
		let mut moved = false;
		for finger in &hand.fingers {
			let i = finger.finger as usize;
			if i >= bent.len() {
				continue;
			}
			let mut sum = 0.;
			for (j, joint) in finger.joints.iter().enumerate() {
				let Some(q) = joint.rotation else { continue };
				let q = Quat::from_xyzw(q.x, q.y, q.z, q.w);
				if !q.is_finite() || q.length_squared() < 1e-6 {
					continue;
				}
				let q = q.normalize();
				moved |= q.angle_between(Quat::IDENTITY) > 0.005;
				let tip = q * Vec3::X;
				if finger.finger == Finger::Thumb {
					// 付け根は手のひらに添える向きを表し、伸ばしていても大きく回る。
					if j > 0 {
						sum += q.angle_between(Quat::IDENTITY);
					}
				} else {
					sum += tip.y.abs().atan2(tip.x);
					if j == 0 {
						side[i] = tip.z.atan2(tip.x);
					}
				}
			}
			if !finger.joints.is_empty() {
				bent[i] = Some(sum.to_degrees());
			}
		}
		// 指を測らない送り手は、全部の指を「回っていない」と送ってくる。
		let ([thumb, Some(index), Some(middle), Some(ring), Some(little)], true) = (bent, moved) else {
			return;
		};
		self.seen = Some(now);
		for (finger, degrees) in self.fingers.iter_mut().skip(1).zip([index, middle, ring, little]) {
			*finger = finger.next(degrees, 45., 85.);
		}
		self.fingers[0] = thumb.map_or(Bend::Between, |degrees| self.fingers[0].next(degrees, 45., 60.));
		let bend = [index, middle, ring, little].into_iter().fold(0f32, f32::max);
		let wide = (side[1] - side[4]).abs().to_degrees();
		self.spread = if self.spread {
			bend < 26. && wide > 9.
		} else {
			bend < 14. && wide > 15.
		};
		let sign = self.sign();
		if sign == self.shown {
			self.next = None;
		} else if self.next.is_none_or(|(next, _)| next != sign) {
			self.next = Some((sign, now));
		}
	}

	fn sign(&self) -> u8 {
		use Bend::{Folded as F, Straight as S};
		let thumb = self.fingers[0];
		match self.fingers[1..] {
			// 親指だけが迷っている間は、いまの合図を続ける。
			[F, F, F, F] if thumb == S || (thumb == Bend::Between && self.shown == THUMB_UP) => THUMB_UP,
			[F, F, F, F] => FIST,
			[S, F, F, F] if thumb == S || (thumb == Bend::Between && self.shown == GUN) => GUN,
			[S, F, F, F] => POINT,
			[S, S, F, F] => VICTORY,
			[S, F, F, S] => ROCK,
			[S, S, S, S] if self.spread && thumb != F => OPEN,
			_ => NONE,
		}
	}

	/// 形が落ち着いた合図だけを出す。手が見えなくなった時は、少し待ってから下ろす。
	fn settle(&mut self, now: Instant) -> bool {
		let since = |at: Instant| now.saturating_duration_since(at);
		if self.seen.is_some_and(|at| since(at) > Duration::from_millis(400)) {
			let changed = self.shown != NONE;
			*self = Self::default();
			return changed;
		}
		let Some((sign, at)) = self.next else { return false };
		let wait = match sign {
			NONE => 200,
			// 開いた手は、ほかの形へ移る途中でも通る。
			OPEN => 300,
			_ => 130,
		};
		if since(at) < Duration::from_millis(wait) {
			return false;
		}
		(self.shown, self.next) = (sign, None);
		true
	}
}

struct Edge {
	/// なければ、入口に戻る。
	to: Option<usize>,
	when: Vec<(String, String, f32)>,
	seconds: f32,
}

struct Curve {
	key: String,
	/// 1つなら動かない値。並んでいれば `State::dial` の値か、出してからの時間で引く。
	samples: Vec<f32>,
	/// 素の顔での値。
	natural: f32,
}

/// 混ぜる仕組み（Blend Tree）の、ある動きが効く値の幅。隣の動きの所で 0 になる。
#[derive(Clone)]
struct Share {
	name: String,
	below: Option<f32>,
	at: f32,
	above: Option<f32>,
}

impl Share {
	fn of(&self, value: f32) -> f32 {
		let slope = |far: Option<f32>| far.map_or(1., |far| ((value - far) / (self.at - far)).clamp(0., 1.));
		slope(if value < self.at { self.below } else { self.above })
	}
}

#[derive(Default)]
struct Clip {
	shares: Vec<Share>,
	curves: Vec<Curve>,
}

#[derive(Default)]
struct State {
	name: String,
	/// 顔の形を変えるなら、作者が付けた動きの名前。
	face: Option<String>,
	/// 混ぜる仕組みでなければ1つ。
	clips: Vec<Clip>,
	dial: Option<String>,
	/// 出している間も動く顔の、1回分の秒数と、繰り返すか。
	play: Option<(f32, bool)>,
	edges: Vec<Edge>,
	/// まぶたをこの状態が決めるか。書かれていなければ `None`。
	holds_eyes: Option<bool>,
	/// 目の周りを動かすか。
	on_eyes: bool,
	/// 粒を出す物と、出すかどうか。
	sparks: Vec<(usize, bool)>,
}

struct Layer {
	name: String,
	/// 顔の形を変える段か。そうでなければ、粒だけを出す。
	on_face: bool,
	weight: f32,
	states: Vec<State>,
	any: Vec<Edge>,
	entry: Vec<Edge>,
	start: Option<usize>,
	/// 手を下ろしている時の状態。ここでは顔に触らない。
	rest: Option<usize>,
	at: Option<usize>,
	from: Values,
	began: Instant,
	seconds: f32,
}

/// 段の条件から見える値。
struct Inputs<'a> {
	hands: [u8; 2],
	params: &'a Values,
	defaults: &'a Values,
}

impl Inputs<'_> {
	fn get(&self, name: &str) -> f32 {
		let [left, right] = self.hands;
		match name {
			"GestureLeft" => f32::from(left),
			"GestureRight" => f32::from(right),
			"GestureLeftWeight" => f32::from(left != NONE),
			"GestureRightWeight" => f32::from(right != NONE),
			"IsLocal" => 1.,
			_ => self.params.get(name).or_else(|| self.defaults.get(name)).copied().unwrap_or(0.),
		}
	}

	fn holds(&self, edge: &Edge) -> bool {
		edge.when.iter().all(|(name, mode, threshold)| {
			let value = self.get(name);
			match mode.as_str() {
				"If" => value > 0.5,
				"IfNot" => value <= 0.5,
				"Greater" => value > *threshold,
				"Less" => value < *threshold,
				"Equals" => (value - threshold).abs() < 0.01,
				"NotEqual" => (value - threshold).abs() >= 0.01,
				_ => false,
			}
		})
	}
}

impl State {
	fn curves(&self) -> impl Iterator<Item = &Curve> {
		self.clips.iter().flat_map(|c| &c.curves)
	}

	fn pose(&self, inputs: &Inputs, shown: f32) -> Values {
		let at = match (&self.dial, self.play) {
			(Some(name), _) => inputs.get(name).clamp(0., 1.),
			(None, Some((seconds, true))) => (shown / seconds).fract(),
			(None, Some((seconds, false))) => (shown / seconds).min(1.),
			(None, None) => 1.,
		};
		let mut out = Values::new();
		for clip in &self.clips {
			let share: f32 = clip.shares.iter().map(|s| s.of(inputs.get(&s.name))).product();
			for c in &clip.curves {
				let x = at * (c.samples.len() - 1) as f32;
				let (a, b) = (c.samples[x as usize], c.samples[(x.ceil() as usize).min(c.samples.len() - 1)]);
				// ほかの動きが書かない所は、その分だけ素の顔になる。
				*out.entry(c.key.clone()).or_insert(c.natural) += share * (a + (b - a) * x.fract() - c.natural);
			}
		}
		out
	}
}

impl Layer {
	fn enter(&self, inputs: &Inputs) -> Option<usize> {
		let entry = self.entry.iter().find(|e| e.to.is_some() && inputs.holds(e));
		entry.map_or(self.start, |e| e.to)
	}

	/// いまの値で移れる所まで移る。戻り値は、行き先と移る時間。
	fn walk(&self, inputs: &Inputs) -> (Option<usize>, f32) {
		let (mut at, mut seconds) = (self.at.or_else(|| self.enter(inputs)), 0.);
		for _ in 0..self.states.len() + 2 {
			let any = self.any.iter().find(|e| e.to != at && !e.when.is_empty() && inputs.holds(e));
			let own = || {
				let edges = at.map(|at| self.states[at].edges.as_slice()).unwrap_or_default();
				edges.iter().find(|e| !e.when.is_empty() && inputs.holds(e))
			};
			let Some(edge) = any.or_else(own) else { break };
			let to = edge.to.or_else(|| self.enter(inputs));
			if to == at {
				break;
			}
			(at, seconds) = (to, edge.seconds);
		}
		(at, seconds)
	}

	fn shows(&self) -> Option<&State> {
		self.at.filter(|_| self.at != self.rest).map(|at| &self.states[at])
	}

	fn elapsed(&self, now: Instant) -> f32 {
		now.saturating_duration_since(self.began).as_secs_f32()
	}

	/// 時間で値が変わっている最中か。
	fn moving(&self, now: Instant) -> bool {
		let playing = |s: &State| s.dial.is_none() && s.play.is_some_and(|(seconds, again)| again || self.elapsed(now) < seconds);
		self.part(now) < 1. || self.shows().is_some_and(playing)
	}

	fn part(&self, now: Instant) -> f32 {
		if self.seconds <= 0. {
			return 1.;
		}
		(self.elapsed(now) / self.seconds).min(1.)
	}

	/// この段だけの形。書かない所は `under` のまま。
	fn pose(&self, now: Instant, inputs: &Inputs, under: impl Fn(&str) -> f32) -> Values {
		let mut out: Values = self.shows().map(|s| s.pose(inputs, self.elapsed(now))).unwrap_or_default();
		let part = self.part(now);
		if part < 1. {
			for key in self.from.keys() {
				out.entry(key.clone()).or_insert_with(|| under(key));
			}
			for (key, value) in &mut out {
				let from = self.from.get(key).copied().unwrap_or_else(|| under(key));
				*value = from + (*value - from) * part;
			}
		}
		out
	}
}

/// アバターの顔。
struct Face {
	layers: Vec<Layer>,
	/// 人が選べる顔。名前と、段と状態の番号。
	made: Vec<(String, (usize, usize))>,
	defaults: Values,
	/// 素の顔での値。
	natural: Values,
	/// 目を閉じる形。合図が目を決めている間は、届いたまばたきを重ねない。
	lids: BTreeSet<String>,
}

fn is_lid(name: &str) -> bool {
	let name: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
	let name = name.strip_prefix("vrc").unwrap_or(&name);
	["eyeblink", "eyesquint", "eyewide"].iter().any(|p| name.starts_with(p))
		|| matches!(name, "blink" | "blinkl" | "blinkr" | "blinkleft" | "blinkright" | "まばたき")
}

fn edges(list: &Value, states: &[Value]) -> Vec<Edge> {
	let mut out = Vec::new();
	for edge in list.as_array().into_iter().flatten().filter(|e| e["mute"] != true) {
		let to = if edge["isExit"] == true {
			None
		} else {
			let name = &edge["destinationState"];
			let mut found = states.iter().enumerate().filter(|(_, s)| s["name"] == *name);
			// 同じ名前が2つあると、行き先が決まらない。
			let (Some((to, _)), None) = (found.next(), found.next()) else {
				continue;
			};
			Some(to)
		};
		let when = edge["conditions"].as_array().into_iter().flatten().filter_map(|c| {
			let threshold = c["threshold"].as_f64().unwrap_or(0.) as f32;
			Some((c["parameter"].as_str()?.to_string(), c["mode"].as_str()?.to_string(), threshold))
		});
		out.push(Edge {
			to,
			when: when.collect(),
			seconds: edge["duration"].as_f64().unwrap_or(0.).clamp(0., 1.) as f32,
		});
	}
	out
}

/// 動きと、それが効く値の幅。1つの値で混ぜる物だけを扱う。
fn clips<'a>(motion: &'a Value, shares: &[Share], out: &mut Vec<(Vec<Share>, &'a Value)>) {
	if motion["motionType"] != "BlendTree" {
		out.push((shares.to_vec(), motion));
		return;
	}
	let Some(name) = motion["blendParameter"].as_str().filter(|_| motion["blendType"] == "Simple1D") else {
		return;
	};
	let at = |v: &Value| v["threshold"].as_f64().unwrap_or(0.) as f32;
	let children: Vec<_> = motion["children"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|c| c.is_object())
		.collect();
	for child in &children {
		let own = at(child);
		let others = || children.iter().map(|c| at(c));
		let mut shares = shares.to_vec();
		shares.push(Share {
			name: name.to_string(),
			below: others().filter(|v| *v < own).reduce(f32::max),
			at: own,
			above: others().filter(|v| *v > own).reduce(f32::min),
		});
		clips(child, &shares, out);
	}
}

/// 粒を持つ物と、その親の場所。
fn emitters(source: &Value, scene: &UnaSceneSnapshot) -> BTreeMap<String, usize> {
	let ids: BTreeSet<&str> = source["particles"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|p| p["nodeId"].as_str())
		.collect();
	let parents = super::scene_parent_indices(scene);
	let mut near = BTreeSet::new();
	for (i, _) in scene
		.nodes
		.iter()
		.enumerate()
		.filter(|(_, n)| n.source_node_id.as_deref().is_some_and(|id| ids.contains(id)))
	{
		let mut at = Some(i);
		while let Some(i) = at.filter(|i| near.insert(*i)) {
			at = parents.get(i).copied().flatten();
		}
	}
	let mut out = BTreeMap::new();
	for (i, path) in super::scene_node_paths_by_index(scene)
		.into_iter()
		.enumerate()
		.filter(|(i, _)| near.contains(i))
	{
		let Some(path) = path else { continue };
		if let Some((_, short)) = path.split_once('/') {
			out.entry(short.to_string()).or_insert(i);
		}
		out.insert(path, i);
	}
	out
}

fn signals(edge: &Edge) -> bool {
	edge.when
		.iter()
		.any(|(name, mode, value)| matches!(name.as_str(), "GestureLeft" | "GestureRight") && !(*value == 0. && mode == "Equals"))
}

/// 部品の場所と、その形の素の値。根の名前は、あってもなくても引ける。
fn shapes(scene: &UnaSceneSnapshot) -> BTreeMap<String, Values> {
	let mut out: BTreeMap<String, Values> = BTreeMap::new();
	for (path, node) in super::scene_node_paths_by_index(scene).into_iter().zip(&scene.nodes) {
		let (Some(path), Some(mesh)) = (path, node.mesh.and_then(|m| scene.meshes.get(m))) else {
			continue;
		};
		let mut found = Values::new();
		for primitive in mesh {
			for (i, name) in primitive.morph_target_names.iter().enumerate().take(primitive.morph_targets.len()) {
				found.insert(name.clone(), primitive.default_morph_weights.get(i).copied().unwrap_or(0.));
			}
		}
		if found.is_empty() {
			continue;
		}
		if let Some((_, short)) = path.split_once('/') {
			out.entry(short.to_string()).or_insert_with(|| found.clone());
		}
		out.insert(path, found);
	}
	out
}

/// まばたきの形が動かす頂点。
struct Lids<'a> {
	path: &'a str,
	mesh: &'a [UnaMeshBuffers],
	/// primitive・頂点・動く長さ。
	moved: Vec<(usize, usize, f32)>,
}

impl<'a> Lids<'a> {
	fn find(scene: &'a UnaSceneSnapshot, (path, shape): (&'a str, &str)) -> Option<Self> {
		let ends = |p: &str| p == path || p.split_once('/').is_some_and(|(_, short)| short == path);
		let paths = super::scene_node_paths_by_index(scene);
		let mut nodes = paths.iter().zip(&scene.nodes);
		let (_, node) = nodes.find(|(p, n)| n.mesh.is_some() && p.as_deref().is_some_and(ends))?;
		let mesh = scene.meshes.get(node.mesh?)?.as_slice();
		let mut moved = Vec::new();
		for (i, primitive) in mesh.iter().enumerate() {
			for (v, delta) in deltas(primitive, shape).unwrap_or_default().iter().enumerate() {
				let far = Vec3::from(*delta).length();
				if far > 1e-4 {
					moved.push((i, v, far));
				}
			}
		}
		(!moved.is_empty()).then_some(Self { path, mesh, moved })
	}

	/// この形もまぶたを動かすか。眉や口だけの顔なら、まばたきは続けてよい。
	fn follow(&self, key: &str) -> bool {
		let Some((_, shape)) = key.split_once('\0').filter(|(path, _)| *path == self.path) else {
			return true;
		};
		let own: Vec<_> = self.mesh.iter().map(|p| deltas(p, shape).unwrap_or_default()).collect();
		// 頬を膨らませる形なども、まぶたを少しだけ動かす。
		let far = |(i, v, lid): &&(usize, usize, f32)| own[*i].get(*v).is_some_and(|d| Vec3::from(*d).length() > lid * 0.2);
		self.moved.iter().filter(far).count() * 5 > self.moved.len()
	}
}

fn deltas<'a>(primitive: &'a UnaMeshBuffers, shape: &str) -> Option<&'a [[f32; 3]]> {
	let i = primitive.morph_target_names.iter().position(|n| n == shape)?;
	Some(&primitive.morph_targets.get(i)?.position_deltas)
}

/// 手の合図のために作者が仕上げた顔。左右の手や、同じ動きを使い回す所は、1つにまとめる。
fn made(layers: &[Layer]) -> Vec<(String, (usize, usize))> {
	let mut out: Vec<(String, (usize, usize))> = Vec::new();
	for (l, layer) in layers.iter().enumerate().filter(|(_, l)| l.on_face) {
		for (s, state) in layer.states.iter().enumerate().filter(|(s, _)| Some(*s) != layer.rest) {
			if let Some(name) = state.face.as_ref().filter(|name| out.iter().all(|(n, _)| n != *name)) {
				out.push((name.clone(), (l, s)));
			}
		}
	}
	// `Lunary_smile1` のように、全部に付くアバターの名前は読む邪魔になる。
	let shared = out.iter().map(|(n, _)| n.as_str()).reduce(|a, b| {
		let same = a
			.char_indices()
			.zip(b.chars())
			.find(|((_, a), b)| a != b)
			.map_or(a.len().min(b.len()), |((i, _), _)| i);
		&a[..same]
	});
	let cut = shared.and_then(|s| s.rfind('_')).map_or(0, |i| i + 1);
	if out.len() > 2 && out.iter().all(|(n, _)| n.len() > cut) {
		for (name, _) in &mut out {
			name.drain(..cut);
		}
	}
	out
}

impl Face {
	fn load(doc: &UnaDocument, now: Instant) -> Option<Self> {
		let source = &doc.unavatar.as_ref()?.source;
		let animator = &source["animator"];
		let controllers = animator["controllers"].as_array()?;
		let wanted =
			|c: &&Value| c["vrcLayerType"] == "FX" && (c["source"] == "vrcDescriptor" || c["source"] == "modularAvatarMergeAnimator");
		let mentions = |edges: &Value| {
			let mut all = edges
				.as_array()
				.into_iter()
				.flatten()
				.flat_map(|e| e["conditions"].as_array().into_iter().flatten());
			all.any(|c| c["parameter"] == "GestureLeft" || c["parameter"] == "GestureRight")
		};
		let scene = doc.scene.as_ref()?;
		let shapes = shapes(scene);
		let emitters = emitters(source, scene);
		let blink = &source["faceInputs"]["blink"];
		let mut blink = (
			blink["path"].as_str().unwrap_or_default(),
			blink["shape"].as_str().unwrap_or_default(),
		);
		if blink.1.is_empty() {
			let path = source["faceInputs"]["viseme10"]["path"].as_str().unwrap_or_default();
			let lid = shapes
				.get(path)
				.and_then(|s| s.keys().find(|n| n.eq_ignore_ascii_case("vrc.blink")));
			blink = lid.map_or(blink, |lid| (path, lid.as_str()));
		}
		let mut near_eyes = BTreeMap::new();
		let eyelids = Lids::find(scene, blink);
		// 届いたまばたきで動く形。名前だけでは、作者ごとの付け方を拾い切れない。
		let presets = doc.expression_catalog.iter().flat_map(|c| &c.presets).filter(|p| is_lid(&p.name));
		let mut tracked: BTreeSet<&str> = presets
			.flat_map(|p| &p.binds)
			.filter_map(|b| {
				scene
					.meshes
					.get(b.mesh_index)?
					.get(b.primitive_index)?
					.morph_target_names
					.get(b.morph_target_index)
			})
			.map(String::as_str)
			.collect();
		tracked.extend(Some(blink.1).filter(|n| !n.is_empty()));
		let faces: BTreeSet<&str> = source["faceInputs"]
			.as_object()
			.into_iter()
			.flat_map(|inputs| inputs.values().filter_map(|i| i["path"].as_str()))
			.filter(|p| !p.is_empty())
			.collect();
		let is_face = |path: &str| {
			if !faces.is_empty() {
				return faces.contains(path);
			}
			// 古い書き出しには、顔がどれかの印がない。
			shapes
				.get(path)
				.is_some_and(|s| s.keys().any(|n| is_lid(n) || n.to_lowercase().contains("v_aa")))
		};
		let mut face = Self {
			layers: Vec::new(),
			made: Vec::new(),
			defaults: Values::new(),
			natural: Values::new(),
			lids: BTreeSet::new(),
		};
		for controller in controllers.iter().filter(wanted) {
			let base = controller["motionBasePath"].as_str().unwrap_or("");
			for layer in controller["layers"].as_array().into_iter().flatten() {
				let list = layer["states"].as_array().map(Vec::as_slice).unwrap_or_default();
				if !mentions(&layer["anyStateTransitions"])
					&& !mentions(&layer["entryTransitions"])
					&& !list.iter().any(|s| mentions(&s["transitions"]))
				{
					continue;
				}
				let mut paths = BTreeSet::new();
				let mut states = Vec::new();
				for state in list {
					let mut read = State {
						name: state["name"].as_str().unwrap_or_default().to_string(),
						face: [&state["motion"]["name"], &state["name"]]
							.iter()
							.find_map(|n| n.as_str().filter(|n| !n.trim().is_empty()))
							.map(String::from),
						dial: state["timeParameter"].as_str().map(String::from),
						play: state["playCurves"]["seconds"]
							.as_f64()
							.filter(|s| *s > 0.)
							.map(|s| (s as f32, state["playCurves"]["loop"] == true)),
						edges: edges(&state["transitions"], list),
						holds_eyes: match state["trackingEyes"].as_str() {
							Some("Animation") => Some(true),
							Some("Tracking") => Some(false),
							_ => None,
						},
						..State::default()
					};
					let timed = state["timeCurves"].as_array();
					// 動く線は、同じ形の止まった値の後に読んで、置き換える。
					let played = state["playCurves"]["curves"].as_array().filter(|_| timed.is_none());
					let mut motions = Vec::new();
					match timed {
						Some(_) => motions.push((Vec::new(), &Value::Null)),
						None => clips(&state["motion"], &[], &mut motions),
					}
					for (shares, motion) in motions {
						let mut clip = Clip {
							shares,
							curves: Vec::new(),
						};
						let still = motion["curveBindings"].as_array();
						for b in timed.or(still).into_iter().flatten().chain(played.into_iter().flatten()) {
							if let (Some(path), "m_IsActive") = (b["path"].as_str(), b["propertyName"].as_str().unwrap_or_default())
								&& let Some(node) = emitters.get(&super::animator_resolve_binding_path(base, path))
								&& let Some(shown) = b["lastValue"].as_f64().or(b["constantValue"].as_f64())
							{
								read.sparks.push((*node, shown > 0.5));
							}
							let (Some(path), Some(shape)) = (
								b["path"].as_str(),
								b["propertyName"].as_str().and_then(|p| p.strip_prefix("blendShape.")),
							) else {
								continue;
							};
							let path = super::animator_resolve_binding_path(base, path);
							let Some(natural) = shapes.get(&path).and_then(|s| s.get(shape)) else {
								continue;
							};
							let samples: Vec<f32> = match b["samples"].as_array() {
								Some(list) => list.iter().filter_map(Value::as_f64).map(|v| v as f32).collect(),
								None => b["lastValue"]
									.as_f64()
									.or(b["constantValue"].as_f64())
									.map(|v| v as f32)
									.into_iter()
									.collect(),
							};
							if samples.is_empty() || samples.iter().any(|v| !v.is_finite()) {
								continue;
							}
							let key = format!("{path}\0{shape}");
							if !face.natural.contains_key(&key) {
								face.natural.insert(key.clone(), *natural);
							}
							if !paths.contains(&path) && is_face(&path) {
								paths.insert(path);
							}
							if played.is_some() {
								clip.curves.retain(|c| c.key != key);
							}
							clip.curves.push(Curve {
								key,
								samples: samples.into_iter().map(|v| (v / 100.).clamp(0., 1.)).collect(),
								natural: *natural,
							});
						}
						read.clips.push(clip);
					}
					states.push(read);
				}
				let mut layer = Layer {
					name: layer["name"].as_str().unwrap_or_default().to_string(),
					on_face: true,
					weight: layer["defaultWeight"].as_f64().unwrap_or(1.).clamp(0., 1.) as f32,
					any: edges(&layer["anyStateTransitions"], list),
					entry: edges(&layer["entryTransitions"], list),
					start: layer["defaultState"]
						.as_str()
						.and_then(|name| list.iter().position(|s| s["name"] == name)),
					states,
					rest: None,
					at: None,
					from: Values::new(),
					began: now,
					seconds: 0.,
				};
				let changes = |state: &State| {
					state.curves().any(|c| {
						let on_face = c.key.split_once('\0').is_some_and(|(path, _)| paths.contains(path));
						on_face && c.samples.iter().any(|v| (v - c.natural).abs() > 0.01)
					})
				};
				let own = layer.states.iter().flat_map(|s| &s.edges);
				let all: Vec<_> = layer
					.any
					.iter()
					.chain(&layer.entry)
					.chain(own)
					.filter(|e| signals(e))
					.filter_map(|e| e.to)
					.collect();
				let on_face = all.iter().any(|to| changes(&layer.states[*to]));
				let lights = all.iter().any(|to| layer.states[*to].sparks.iter().any(|s| s.1));
				layer.on_face = on_face;
				if lights && !on_face {
					face.layers.push(layer);
				} else if layer.weight > 0. && on_face {
					for path in &paths {
						for (name, natural) in shapes[path]
							.iter()
							.filter(|(name, _)| is_lid(name) || tracked.contains(name.as_str()))
						{
							let key = format!("{path}\0{name}");
							face.natural.insert(key.clone(), *natural);
							face.lids.insert(key);
						}
					}
					for state in &mut layer.states {
						let on_eyes = state.curves().any(|c| {
							let changes = c.samples.iter().any(|v| (v - c.natural).abs() > 0.01);
							let look = || eyelids.as_ref().is_none_or(|l| l.follow(&c.key));
							changes
								&& near_eyes.get(&c.key).copied().unwrap_or_else(|| {
									let near = look();
									near_eyes.insert(c.key.clone(), near);
									near
								})
						});
						state.on_eyes = on_eyes;
						state.face = state.face.take().filter(|_| changes(state));
					}
					face.layers.push(layer);
				}
			}
			for p in controller["parameters"].as_array().into_iter().flatten() {
				let Some(name) = p["name"].as_str() else { continue };
				let value = match p["type"].as_str() {
					Some("Bool") => f32::from(p["defaultBool"] == true),
					Some("Int") => p["defaultInt"].as_f64().unwrap_or(0.) as f32,
					_ => p["defaultFloat"].as_f64().unwrap_or(0.) as f32,
				};
				face.defaults.entry(name.to_string()).or_insert(value);
			}
		}
		// VRChat では、メニューの初めの値が FX の書いた値より先に入る。
		for (name, value) in animator["menuDefaults"].as_object().into_iter().flatten() {
			if let Some(value) = value.as_f64() {
				face.defaults.insert(name.clone(), value as f32);
			}
		}
		if face.layers.is_empty() {
			return None;
		}
		face.settle_down(&doc.runtime_model().runtime_parameter_values().clone());
		face.made = made(&face.layers);
		Some(face)
	}

	fn refresh(&mut self, scene: &UnaSceneSnapshot) {
		let shapes = shapes(scene);
		for (key, natural) in &mut self.natural {
			if let Some(now) = key.split_once('\0').and_then(|(path, shape)| shapes.get(path)?.get(shape)) {
				*natural = *now;
			}
		}
		for curve in self
			.layers
			.iter_mut()
			.flat_map(|l| &mut l.states)
			.flat_map(|s| &mut s.clips)
			.flat_map(|c| &mut c.curves)
		{
			curve.natural = self.natural[&curve.key];
		}
	}

	/// 手を下ろしている時の状態から始める。
	fn settle_down(&mut self, params: &Values) {
		let inputs = Inputs {
			hands: [NONE; 2],
			params,
			defaults: &self.defaults,
		};
		for layer in &mut self.layers {
			layer.rest = layer.walk(&inputs).0;
			layer.at = layer.rest;
		}
	}

	/// 小物の付け外しなどで読み直しても、出している表情を途切れさせない。
	fn take_over(&mut self, old: Self) {
		let mut old = old.layers.into_iter();
		for layer in &mut self.layers {
			let Some(last) = old.next().filter(|l| l.name == layer.name && l.states.len() == layer.states.len()) else {
				return;
			};
			let Some(at) = last.at.filter(|at| layer.states[*at].name == last.states[*at].name) else {
				continue;
			};
			(layer.at, layer.from, layer.began, layer.seconds) = (Some(at), last.from, last.began, last.seconds);
		}
	}

	fn pose(&self, now: Instant, inputs: &Inputs) -> (Values, bool) {
		let mut whole = Values::new();
		let mut eyes = false;
		for layer in &self.layers {
			let own = {
				let under = |key: &str| whole.get(key).or_else(|| self.natural.get(key)).copied().unwrap_or(0.);
				let mut own = layer.pose(now, inputs, under);
				for (key, value) in &mut own {
					let under = under(key);
					*value = under + (*value - under) * layer.weight;
				}
				own
			};
			whole.extend(own);
			let told = layer.states.iter().any(|s| s.holds_eyes.is_some());
			eyes |= layer.shows().is_some_and(|s| s.holds_eyes.unwrap_or(!told && s.on_eyes));
		}
		(whole, eyes)
	}
}

/// 読んだ文書と、その中の FX の場所。
type Source = (Weak<RwLock<UnaDocument>>, (usize, usize));

/// 画面に知らせる、いまの様子。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Status {
	/// このアバターが、手の合図で変わる表情を持っているか。
	pub available: bool,
	pub enabled: bool,
	/// 左右の合図。VRChat の番号と同じ。
	pub hands: [u8; 2],
}

#[derive(Default)]
pub(super) struct HandSigns {
	pub enabled: bool,
	/// 両手の合図をしている間。
	resting: bool,
	hands: [Hand; 2],
	face: Option<Face>,
	/// `face` を読んだ元。
	of: Option<Source>,
	/// 値が動いている間は、毎回描き直す。
	fading: bool,
	overlay: Values,
	/// 人が選んだ、作者の顔。
	chosen: Option<String>,
	/// 選んだ顔をやめた直後。いちど手を下ろした顔へ戻す。
	released: bool,
}

impl HandSigns {
	/// 小物や衣装を替えるたびに呼ばれる。FX が同じなら、素の顔の値だけを取り直す。
	pub fn load(&mut self, doc: &UnaDocument, owner: &Arc<RwLock<UnaDocument>>, now: Instant) {
		let fx = doc.unavatar.as_ref().and_then(|u| u.source["animator"]["controllers"].as_array());
		let of = (Arc::downgrade(owner), fx.map_or((0, 0), |c| (c.as_ptr() as usize, c.len())));
		let same = self.of.as_ref().is_some_and(|(owner, fx)| owner.ptr_eq(&of.0) && *fx == of.1);
		self.of = Some(of);
		if same {
			if let (Some(face), Some(scene)) = (&mut self.face, &doc.scene) {
				face.refresh(scene);
			}
			return;
		}
		let mut next = Face::load(doc, now);
		if let (Some(next), Some(old)) = (&mut next, self.face.take()) {
			next.take_over(old);
		}
		self.face = next;
	}

	pub fn set_enabled(&mut self, enabled: bool) {
		if self.enabled == enabled {
			return;
		}
		self.enabled = enabled;
		self.hands = Default::default();
		if self.chosen.is_some() {
			return;
		}
		self.fading = false;
		for layer in self.face.iter_mut().flat_map(|f| &mut f.layers) {
			(layer.at, layer.seconds) = (layer.rest, 0.);
			layer.from.clear();
		}
	}

	/// 作者が仕上げた顔の名前。
	pub fn faces(&self) -> impl Iterator<Item = &str> {
		self.face.iter().flat_map(|f| &f.made).map(|(name, _)| name.as_str())
	}

	/// 作者の顔を1つ選ぶ。持っていない名前なら、選んでいない事にして `false` を返す。
	pub fn choose(&mut self, name: Option<&str>) -> bool {
		let next = name.filter(|name| self.faces().any(|n| n == *name)).map(String::from);
		self.released |= self.chosen.is_some() && next.is_none();
		self.fading |= self.chosen != next;
		self.chosen = next;
		self.chosen.is_some()
	}

	pub fn status(&self) -> Status {
		Status {
			available: self.face.is_some(),
			enabled: self.enabled,
			hands: [self.hands[0].shown, self.hands[1].shown],
		}
	}

	/// 条件に出てくる値が変わったら、選び直しが要る。
	pub fn listens(&self) -> bool {
		self.enabled && self.face.is_some()
	}

	/// 休む間は、手を下ろした事にする。描き直しが要れば `true`。
	pub fn rest(&mut self, on: bool) -> bool {
		let starts = on && !self.resting;
		self.resting = on;
		if starts {
			self.hands = Default::default();
			self.fading = true;
		}
		starts
	}

	pub fn observe(&mut self, frame: &UNMotionFrame, now: Instant) {
		if !self.enabled || self.resting {
			return;
		}
		for (hand, motion) in self.hands.iter_mut().zip([&frame.left_hand, &frame.right_hand]) {
			if let Some(motion) = motion {
				hand.read(motion, now);
			}
		}
	}

	/// 描き直しが要るか。
	pub fn due(&mut self, now: Instant) -> bool {
		let mut changed = false;
		for hand in self.hands.iter_mut().filter(|_| self.enabled) {
			changed |= hand.settle(now);
		}
		(changed || self.fading) && self.face.is_some()
	}

	/// 合図の表情を重ねる。戻り値の2つ目は、合図の表情が出ているか。
	pub fn apply<'a>(
		&'a mut self,
		now: Instant,
		params: &Values,
		chosen: Option<&Values>,
		base: Option<&'a Values>,
		sparks: &mut BTreeMap<usize, bool>,
	) -> (Option<&'a Values>, bool) {
		self.fading = false;
		sparks.clear();
		let released = std::mem::take(&mut self.released);
		let Some(face) = self.face.as_mut() else { return (base, false) };
		let pick = self
			.chosen
			.as_ref()
			.and_then(|name| face.made.iter().find(|(n, _)| n == name))
			.map(|(_, at)| *at);
		if pick.is_none() && !self.enabled && face.layers.iter().all(|l| l.at == l.rest && !l.moving(now)) {
			return (base, false);
		}
		let inputs = Inputs {
			// 握りの強さで混ぜる顔は、握り切った形で見せる。
			hands: if pick.is_some() {
				[FIST; 2]
			} else {
				[self.hands[0].shown, self.hands[1].shown]
			},
			params,
			defaults: &face.defaults,
		};
		let to = |(i, layer): (usize, &Layer)| match pick {
			Some((l, state)) => (if l == i { Some(state) } else { layer.rest }, CHOOSE_SECONDS),
			None if released || !self.enabled => (layer.rest, CHOOSE_SECONDS),
			None => layer.walk(&inputs),
		};
		let moves: Vec<_> = face.layers.iter().enumerate().map(|l| (to(l), l.1.at)).collect();
		if moves.iter().any(|((to, _), at)| to != at) {
			// 途中で次の合図へ移っても、いまの顔から続ける。
			let natural = |key: &str| face.natural.get(key).copied().unwrap_or(0.);
			let poses: Vec<_> = face.layers.iter().map(|l| l.pose(now, &inputs, natural)).collect();
			for (((to, seconds), at), (layer, pose)) in moves.into_iter().zip(face.layers.iter_mut().zip(poses)) {
				if to != at {
					(layer.at, layer.from, layer.began, layer.seconds) = (to, pose, now, seconds);
				}
			}
		}
		self.fading = face.layers.iter().any(|l| l.moving(now));
		sparks.extend(face.layers.iter().filter_map(Layer::shows).flat_map(|s| s.sparks.iter().copied()));
		// 人が選んだ表情は、合図より優先する。
		if pick.is_none() && chosen.is_some_and(|c| c.values().any(|v| *v > 0.)) {
			return (base, false);
		}
		let (whole, eyes) = face.pose(now, &inputs);
		let shown = face.layers.iter().any(|l| l.on_face && l.shows().is_some());
		self.overlay.clear();
		for (key, value) in whole {
			if (value - face.natural.get(&key).copied().unwrap_or(0.)).abs() > 1e-4 || (eyes && face.lids.contains(&key)) {
				self.overlay.insert(key, value);
			}
		}
		if eyes {
			for key in &face.lids {
				self.overlay.entry(key.clone()).or_insert_with(|| face.natural[key]);
			}
		}
		if self.overlay.is_empty() {
			return (base, shown);
		}
		for (key, value) in base.into_iter().flatten() {
			self.overlay.insert(key.clone(), *value);
		}
		(Some(&self.overlay), shown)
	}
}

#[cfg(test)]
#[path = "hand_signs_tests.rs"]
mod tests;
