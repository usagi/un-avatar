//! 小物の付け外し。VRChat のメニューと同じ物を、いま着ている衣装の上で切り替える。
//!
//! FX の各段が、メニューの値に対してどの状態に落ち着くかを解き、衣装を着ただけの姿から変わる所だけを書く。
//! 何も選んでいなければ、衣装の姿には触れない。

use super::*;
use un_avatar_core::UnaPropBaseline;

#[path = "paint.rs"]
mod paint;

/// メニューが書き換える所1つ。先頭は部品の番号。
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
	/// 見えるかどうか。
	Seen(usize),
	Shape(usize, String),
	/// 部品の材質が持つ値1つ。色は `_Color.r` のように、成分ごとに分かれる。
	Paint(usize, String),
	/// 部品の何番目の面に、どの材質を使うか。値は材質の番号で、負なら材質なし。
	Slot(usize, usize),
}

impl Key {
	fn node(&self) -> usize {
		match self {
			Self::Seen(node) | Self::Shape(node, _) | Self::Paint(node, _) | Self::Slot(node, _) => *node,
		}
	}
}

type Writes = BTreeMap<Key, f32>;
type Values = BTreeMap<String, f32>;

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct UnavatarProp {
	pub id: String,
	/// アバターの作者が付けた名前。
	pub label: String,
	/// メニューの中での置き場。
	pub folder: String,
	/// いま身に着けているか。
	pub on: bool,
}

/// 長さや大きさを、0 から 1 の間で決める物。
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct UnavatarDial {
	pub id: String,
	pub label: String,
	pub folder: String,
	pub value: f32,
	/// 何も選んでいない時の値。
	pub natural: f32,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct UnavatarProps {
	pub items: Vec<UnavatarProp>,
	pub dials: Vec<UnavatarDial>,
	/// 3.0 より前の書き出しで、動き方が入っていないダイヤルの名前。書き出し直せば使える。
	pub outdated_dials: Vec<String>,
	/// まだ同じ見た目にできない物の名前。
	pub unsupported: Vec<String>,
}

struct Edge {
	to: usize,
	when: Vec<(String, String, f32)>,
}

/// ダイヤルの値と、書き込む値の対応。間は直線でつなぐ。
struct Curve {
	param: String,
	key: Key,
	points: Vec<(f32, f32)>,
}

impl Curve {
	fn at(&self, value: f32) -> f32 {
		let next = self.points.partition_point(|(x, _)| *x <= value);
		match (next.checked_sub(1).map(|i| self.points[i]), self.points.get(next)) {
			(Some((x0, y0)), Some(&(x1, y1))) => y0 + (y1 - y0) * (value - x0) / (x1 - x0),
			(Some((_, y)), None) | (None, Some(&(_, y))) => y,
			(None, None) => 0.0,
		}
	}
}

struct State {
	name: String,
	writes: Writes,
	curves: Vec<Curve>,
	edges: Vec<Edge>,
	/// 再現できない変化を含む。
	partial: bool,
}

impl State {
	fn write(&self, values: &Values, out: &mut Writes) {
		out.extend(self.writes.iter().map(|(key, value)| (key.clone(), *value)));
		for curve in &self.curves {
			out.insert(curve.key.clone(), curve.at(values.get(&curve.param).copied().unwrap_or(0.0)));
		}
	}
}

struct Layer {
	states: Vec<State>,
	any: Vec<Edge>,
	start: Option<usize>,
	params: BTreeSet<String>,
}

struct Toggle {
	param: String,
	value: f32,
	label: String,
	folder: Vec<String>,
}

struct Dial {
	param: String,
	label: String,
	folder: Vec<String>,
}

#[derive(Default)]
struct Menu {
	toggles: Vec<Toggle>,
	dials: Vec<Dial>,
}

/// Modular Avatar の、物そのものを出し入れする切り替え。
struct Swap {
	id: String,
	label: String,
	folder: String,
	targets: Vec<(usize, bool)>,
	/// 着けた時に替わる材質。
	paint: Vec<(Key, f32)>,
}

struct Kit {
	layers: Vec<Layer>,
	defaults: Values,
	toggles: Vec<Toggle>,
	dials: Vec<Dial>,
	swaps: Vec<Swap>,
	/// ダイヤルの動き方が入っていない、古い書き出し。
	outdated: bool,
	/// 演出付きで別に動かしている切り替え。
	played: BTreeSet<String>,
}

fn holds(edge: &Edge, values: &Values) -> bool {
	edge.when.iter().all(|(name, mode, threshold)| {
		let value = values.get(name).copied().unwrap_or(0.0);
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

impl Layer {
	fn run(&self, mut at: usize, values: &Values) -> Option<usize> {
		for _ in 0..=self.states.len() + 1 {
			let any = self.any.iter().find(|e| e.to != at && !e.when.is_empty() && holds(e, values));
			let Some(edge) = any.or_else(|| self.states[at].edges.iter().find(|e| holds(e, values))) else {
				return Some(at);
			};
			at = edge.to;
		}
		// 回り続ける段は、止まった姿を持たない。
		None
	}

	/// この値で落ち着く状態。始まりが分からない古いファイルでは、どこから始めても同じになる時だけ決める。
	fn settle(&self, values: &Values) -> Option<&State> {
		let at = match self.start {
			Some(start) => self.run(start, values)?,
			None => {
				let mut ends = (0..self.states.len()).map(|at| self.run(at, values));
				let first = ends.next()??;
				ends.all(|end| end == Some(first)).then_some(first)?
			}
		};
		self.states.get(at)
	}
}

fn edges(list: &Value, states: &[Value], params: &mut BTreeSet<String>) -> Option<Vec<Edge>> {
	let mut out = Vec::new();
	for edge in list.as_array().into_iter().flatten() {
		let name = edge["destinationState"].as_str().filter(|s| !s.is_empty())?;
		let mut found = states.iter().enumerate().filter(|(_, s)| s["name"] == name);
		let (Some((to, _)), None) = (found.next(), found.next()) else {
			return None;
		};
		let mut when = Vec::new();
		for c in edge["conditions"].as_array().into_iter().flatten() {
			let name = c["parameter"].as_str()?.to_string();
			params.insert(name.clone());
			when.push((name, c["mode"].as_str()?.to_string(), c["threshold"].as_f64().unwrap_or(0.0) as f32));
		}
		out.push(Edge { to, when });
	}
	Some(out)
}

fn renderer_type(binding: &Value) -> bool {
	matches!(
		binding["type"].as_str(),
		Some("UnityEngine.SkinnedMeshRenderer" | "UnityEngine.MeshRenderer")
	)
}

/// 1つの動きが書く先。`Err(true)` は、同じ見た目にできない。`Err(false)` は、もともと見えない。
fn target(b: &Value, base: &str, scene: &UnaSceneSnapshot, paths: &BTreeMap<String, Vec<usize>>) -> Result<Key, bool> {
	let (Some(path), Some(property)) = (b["path"].as_str(), b["propertyName"].as_str()) else {
		return Err(false);
	};
	let index = match paths.get(&unavatar_animator_resolve_binding_path(base, path)).map(Vec::as_slice) {
		Some(&[index]) => index,
		// 書き出されていない物は、もともと見えない。
		None => return Err(false),
		_ => return Err(true),
	};
	if property == "m_IsActive" || (property == "m_Enabled" && renderer_type(b) && scene.nodes[index].children.is_empty()) {
		return Ok(Key::Seen(index));
	}
	if let Some(shape) = property.strip_prefix("blendShape.") {
		return blend_shape_weight(scene, index, shape)
			.map(|_| Key::Shape(index, shape.to_string()))
			.ok_or(false);
	}
	if !renderer_type(b) {
		return Err(false);
	}
	if let Some(name) = property.strip_prefix("material.") {
		let mut materials = slots(scene, index).filter_map(|slot| scene.materials.get(slot?)).peekable();
		if materials.peek().is_none() {
			return Err(false);
		}
		return match materials.clone().any(|m| paint::read(m, name).is_some()) {
			true => Ok(Key::Paint(index, name.to_string())),
			// その材質に無い値は、Unity でも何も起こさない。
			false => Err(materials.any(|m| m.unavatar_material.is_none())),
		};
	}
	if let Some(slot) = property.strip_prefix("m_Materials.Array.data[").and_then(|s| s.strip_suffix(']')) {
		let slot = slot.parse().map_err(|_| true)?;
		return if slot < slots(scene, index).count() {
			Ok(Key::Slot(index, slot))
		} else {
			Err(false)
		};
	}
	Err(true)
}

fn slots(scene: &UnaSceneSnapshot, node: usize) -> impl Iterator<Item = Option<usize>> + Clone + '_ {
	let mesh = scene.nodes.get(node).and_then(|n| scene.meshes.get(n.mesh?));
	mesh.into_iter().flatten().map(|primitive| primitive.material_index)
}

/// 書き出された値を、こちらの持ち方にそろえる。
fn scaled(key: &Key, value: f32) -> f32 {
	match key {
		Key::Seen(_) => f32::from(value > 0.5),
		Key::Shape(..) => (value / 100.0).clamp(0.0, 1.0),
		Key::Paint(..) | Key::Slot(..) => value,
	}
}

fn writes(motion: &Value, base: &str, scene: &UnaSceneSnapshot, paths: &BTreeMap<String, Vec<usize>>, originals: usize) -> (Writes, bool) {
	let mut out = Writes::new();
	if motion.is_null() || motion["motionType"].is_null() {
		return (out, false);
	}
	let mut partial = motion["motionType"] != "AnimationClip";
	for b in motion["curveBindings"].as_array().into_iter().flatten() {
		let Some(value) = b["lastValue"].as_f64().or_else(|| b["constantValue"].as_f64()) else {
			continue;
		};
		match target(b, base, scene, paths) {
			Ok(key) => {
				let value = scaled(&key, value as f32);
				out.insert(key, value);
			}
			Err(lost) => partial |= lost,
		}
	}
	for b in motion["objectReferenceBindings"].as_array().into_iter().flatten() {
		match target(b, base, scene, paths) {
			Ok(key @ Key::Slot(..)) => {
				let name = b["lastValue"]["name"].as_str();
				let named = || {
					// 小物のために作った写しは、元と同じ名前を持つ。
					let mut same = scene.materials[..originals]
						.iter()
						.enumerate()
						.filter(|(_, m)| m.name.as_deref() == name);
					same.next().map(|(i, _)| i).filter(|_| name.is_some() && same.next().is_none())
				};
				let written = b["lastMaterial"].as_u64().map(|i| i as usize).filter(|i| *i < originals);
				match written.or_else(named) {
					Some(material) => {
						out.insert(key, material as f32);
					}
					None => partial = true,
				}
			}
			Ok(_) => partial = true,
			Err(lost) => partial |= lost,
		}
	}
	(out, partial)
}

/// ダイヤルの値で姿が決まる状態の、値の動き方。ダイヤルでなければ `None`。
fn curves(
	state: &Value,
	base: &str,
	scene: &UnaSceneSnapshot,
	paths: &BTreeMap<String, Vec<usize>>,
	originals: usize,
) -> Option<(Vec<Curve>, bool)> {
	let motion = &state["motion"];
	let mut partial = false;
	if let Some(param) = state["timeParameter"].as_str() {
		let mut out = Vec::new();
		for b in state["timeCurves"].as_array()? {
			let samples = b["samples"].as_array().filter(|s| s.len() > 1)?;
			match target(b, base, scene, paths) {
				Ok(key) => {
					let step = 1.0 / (samples.len() - 1) as f32;
					let at = |(i, y): (usize, &Value)| (i as f32 * step, scaled(&key, y.as_f64().unwrap_or(0.0) as f32));
					let points = samples.iter().enumerate().map(at).collect();
					out.push(Curve {
						param: param.to_string(),
						key,
						points,
					});
				}
				Err(lost) => partial |= lost,
			}
		}
		partial |= motion["objectReferenceBindingCount"].as_u64().unwrap_or(0) > 0;
		return Some((out, partial));
	}
	if motion["motionType"] != "BlendTree" || motion["blendType"] != "Simple1D" {
		return None;
	}
	let param = motion["blendParameter"].as_str().filter(|p| !p.is_empty())?;
	let mut steps: Vec<(f32, Writes)> = Vec::new();
	for child in motion["children"].as_array()? {
		let (found, lost) = writes(child, base, scene, paths, originals);
		partial |= lost;
		steps.push((child["threshold"].as_f64()? as f32, found));
	}
	steps.sort_by(|a, b| a.0.total_cmp(&b.0));
	partial |= steps.windows(2).any(|pair| pair[1].0 - pair[0].0 < 1e-6);
	let keys: BTreeSet<&Key> = steps.iter().flat_map(|(_, found)| found.keys()).collect();
	let mut out = Vec::new();
	for key in keys {
		let points: Vec<_> = steps.iter().filter_map(|(x, found)| Some((*x, *found.get(key)?))).collect();
		// 一部の段だけが書く値は、書かない段での扱いがアバターごとに違う。
		partial |= points.len() != steps.len();
		out.push(Curve {
			param: param.to_string(),
			key: key.clone(),
			points,
		});
	}
	Some((out, partial))
}

/// メニューの名前が、この段の移り方か値の動き方に出てくるか。
fn mentions(layer: &Value, wanted: &BTreeSet<&str>) -> bool {
	let known = |name: &Value| name.as_str().is_some_and(|name| wanted.contains(name));
	let moves = |edges: &Value| {
		let conditions = edges
			.as_array()
			.into_iter()
			.flatten()
			.flat_map(|e| e["conditions"].as_array().into_iter().flatten());
		conditions.into_iter().any(|c| known(&c["parameter"]))
	};
	let mut states = layer["states"].as_array().into_iter().flatten();
	moves(&layer["anyStateTransitions"])
		|| states.any(|s| moves(&s["transitions"]) || known(&s["timeParameter"]) || known(&s["motion"]["blendParameter"]))
}

fn layer(source: &Value, base: &str, scene: &UnaSceneSnapshot, paths: &BTreeMap<String, Vec<usize>>, originals: usize) -> Option<Layer> {
	let list = source["states"].as_array().filter(|s| !s.is_empty())?;
	let mut params = BTreeSet::new();
	let any = edges(&source["anyStateTransitions"], list, &mut params)?;
	let mut states = Vec::new();
	for state in list {
		let (writes, curves, partial) = match curves(state, base, scene, paths, originals) {
			Some((curves, partial)) => (Writes::new(), curves, partial),
			None => {
				let (writes, partial) = writes(&state["motion"], base, scene, paths, originals);
				(writes, Vec::new(), partial)
			}
		};
		params.extend(curves.iter().map(|c| c.param.clone()));
		states.push(State {
			name: state["name"].as_str().unwrap_or_default().to_string(),
			writes,
			curves,
			edges: edges(&state["transitions"], list, &mut params)?,
			partial,
		});
	}
	let start = source["defaultState"]
		.as_str()
		.and_then(|name| states.iter().position(|s| s.name == name));
	Some(Layer {
		states,
		any,
		start,
		params,
	})
}

/// メニューの文字を1行にする。
fn plain(label: &str) -> String {
	label.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 「外す」ための切り替えの名前から、物の名前を取り出す。
fn thing(label: &str) -> String {
	let words: Vec<&str> = label.split([' ', '_']).filter(|w| !w.is_empty()).collect();
	match words.split_last() {
		Some((last, rest)) if !rest.is_empty() && ["on", "off"].contains(&last.to_ascii_lowercase().as_str()) => rest.join(" "),
		_ => label.to_string(),
	}
}

/// 飾り物の名前。メニューに無い部品のうち、外しても体が出ない物だけを選べるようにする。
const ORNAMENTS: &[&str] = &[
	"accessories",
	"accessory",
	"acce",
	"bag",
	"beret",
	"bracelet",
	"brooch",
	"cap",
	"choker",
	"crown",
	"earring",
	"earrings",
	"eyepatch",
	"glasses",
	"goggles",
	"hairband",
	"hairpin",
	"halo",
	"hat",
	"headband",
	"headphone",
	"headphones",
	"headset",
	"knapsack",
	"mask",
	"necklace",
	"piercing",
	"ribbon",
	"sunglasses",
	"tiara",
	"wing",
	"wings",
];
const ORNAMENTS_JA: &[&str] = &[
	"アクセ",
	"イヤリング",
	"カチューシャ",
	"カバン",
	"サングラス",
	"ネックレス",
	"バッグ",
	"ピアス",
	"ヘアピン",
	"ヘッドホン",
	"マスク",
	"メガネ",
	"リボン",
	"帽子",
	"眼帯",
	"眼鏡",
	"羽",
	"耳飾り",
	"鞄",
	"首輪",
];

/// `HatAccessory_01` を語に分ける。
fn words(name: &str) -> Vec<String> {
	let mut out: Vec<String> = Vec::new();
	let mut last = ' ';
	for c in name.chars() {
		if !c.is_ascii_alphabetic() {
			last = ' ';
			continue;
		}
		if last == ' ' || (c.is_ascii_uppercase() && last.is_ascii_lowercase()) {
			out.push(String::new());
		}
		if let Some(word) = out.last_mut() {
			word.push(c.to_ascii_lowercase());
		}
		last = c;
	}
	out
}

fn is_ornament(name: &str) -> bool {
	words(name).iter().any(|w| ORNAMENTS.contains(&w.as_str())) || ORNAMENTS_JA.iter().any(|w| name.contains(w))
}

fn says_off(name: &str) -> bool {
	let last = name.split(|c: char| !c.is_ascii_alphanumeric()).rfind(|w| !w.is_empty());
	last.is_some_and(|w| w.eq_ignore_ascii_case("off"))
}

fn collect(control: &Value, folder: &mut Vec<String>, out: &mut Menu) {
	let label = plain(control["name"].as_str().unwrap_or_default());
	if let Some(children) = control["subMenu"]["controls"].as_array() {
		folder.push(label);
		// 書き出しは入れ子の上限を持つので、深さはファイルが決める。
		for child in children {
			collect(child, folder, out);
		}
		folder.pop();
		return;
	}
	// 同じ項目が、開いた先のメニューとしても並んで書き出される。奥まで分かる方を残す。
	if control["type"] == "RadialPuppet" {
		let first = &control["subParameters"][0];
		let Some(param) = first["name"].as_str().or(first.as_str()).filter(|p| !p.is_empty()) else {
			return;
		};
		match out.dials.iter_mut().find(|d| d.param == param) {
			Some(old) if old.folder.len() < folder.len() => old.folder = folder.clone(),
			Some(_) => {}
			None => out.dials.push(Dial {
				param: param.to_string(),
				label,
				folder: folder.clone(),
			}),
		}
		return;
	}
	let param = control["parameter"].as_str().unwrap_or_default();
	if control["type"] != "Toggle" || param.is_empty() {
		return;
	}
	let value = control["value"].as_f64().unwrap_or(1.0) as f32;
	match out.toggles.iter_mut().find(|t| t.param == param && (t.value - value).abs() < 0.01) {
		Some(old) if old.folder.len() < folder.len() => old.folder = folder.clone(),
		Some(_) => {}
		None => out.toggles.push(Toggle {
			param: param.to_string(),
			value,
			label,
			folder: folder.clone(),
		}),
	}
}

impl Kit {
	fn read(document: &UnaDocument) -> Option<Self> {
		let (unavatar, scene) = (document.unavatar.as_ref()?, document.scene.as_ref()?);
		// 骨へ付け替えた物も、作者が見ていた場所の名前で探せるようにする。
		let mut paths = scene_node_paths_all(scene);
		let ids = scene_node_ids(scene);
		let mut original = BTreeMap::<String, Vec<usize>>::new();
		for (id, path) in unavatar_node_registry_paths(Some(unavatar)) {
			if let Some(&i) = ids.get(&id) {
				original.entry(path).or_default().push(i);
			}
		}
		paths.extend(original);

		let originals = document
			.runtime_state
			.prop_materials_from
			.unwrap_or(scene.materials.len())
			.min(scene.materials.len());
		let mut menu = Menu::default();
		let mut menu_names = BTreeMap::new();
		for c in unavatar_modular_avatar_components(unavatar) {
			let kind = c["type"].as_str().unwrap_or_default();
			let fields = &c["fields"];
			let control = if fields["Control"].is_object() {
				&fields["Control"]
			} else {
				fields
			};
			if kind.ends_with("VRCExpressionsMenu.Control") {
				collect(control, &mut Vec::new(), &mut menu);
			} else if kind.ends_with("ModularAvatarMenuInstaller") && c["enabled"] != false {
				for control in fields["menuToAppend"]["controls"].as_array().into_iter().flatten() {
					collect(control, &mut Vec::new(), &mut menu);
				}
			} else if kind.ends_with("ModularAvatarMenuItem") {
				if let Some(path) = c["target"]["path"].as_str() {
					menu_names.insert(path, plain(control["name"].as_str().unwrap_or_default()));
				}
				collect(control, &mut Vec::new(), &mut menu);
			}
		}

		let mut defaults: Values = [("IsLocal", 1.0), ("Grounded", 1.0), ("Upright", 1.0), ("TrackingType", 3.0)]
			.map(|(name, value)| (name.to_string(), value))
			.into();
		// 控えのある初めの値は、FX の側に書いてある値より強い。
		let written = unavatar.source["animator"]["menuDefaults"].as_object();
		for (name, value) in written.into_iter().flatten() {
			defaults.insert(name.clone(), value.as_f64().unwrap_or(0.0) as f32);
		}
		let Menu { toggles, dials } = menu;
		let mut layers = Vec::new();
		let wanted: BTreeSet<&str> = toggles
			.iter()
			.map(|t| &t.param)
			.chain(dials.iter().map(|d| &d.param))
			.map(String::as_str)
			.collect();
		for c in unavatar.source["animator"]["controllers"].as_array().into_iter().flatten() {
			if c["vrcLayerType"] != "FX" {
				continue;
			}
			for p in c["parameters"].as_array().into_iter().flatten() {
				let Some(name) = p["name"].as_str() else { continue };
				let value = match p["type"].as_str() {
					Some("Bool") => f32::from(p["defaultBool"].as_bool().unwrap_or(false)),
					Some("Int") => p["defaultInt"].as_f64().unwrap_or(0.0) as f32,
					_ => p["defaultFloat"].as_f64().unwrap_or(0.0) as f32,
				};
				defaults.entry(name.to_string()).or_insert(value);
			}
			let base = c["motionBasePath"].as_str().unwrap_or_default();
			for (index, source) in c["layers"].as_array().into_iter().flatten().enumerate() {
				if index != 0 && source["defaultWeight"].as_f64() != Some(1.0) {
					continue;
				}
				// 表情の段は1つで何千もの値を持つ。メニューが触れない段は、中身を読まない。
				if !mentions(source, &wanted) {
					continue;
				}
				if let Some(layer) = layer(source, base, scene, &paths, originals)
					&& layer.params.iter().any(|p| wanted.contains(p.as_str()))
				{
					layers.push(layer);
				}
			}
		}

		let (mut played, mut swaps) = (BTreeSet::new(), Vec::new());
		for action in document.runtime_actions.iter().flat_map(|a| &a.actions) {
			if animator_toggle::owns(&action.id) {
				played.extend(action.parameter_assignments().into_keys());
				continue;
			}
			let toggles_objects = action.id.contains("object-toggle") || action.id.contains("object_toggle");
			let paints = action.id.starts_with("ma:material_") && !action.triggers.is_empty();
			let mut targets = Vec::new();
			let mut paint = Vec::new();
			for effect in &action.effects {
				let (target, visible) = match effect {
					UnaRuntimeActionEffect::NodeVisibility { target, visible } => (target, visible),
					UnaRuntimeActionEffect::MaterialSlot {
						target,
						material: Some(material),
					} if paints => {
						let by_id = target.node.source_node_id.as_ref().and_then(|id| ids.get(id)).copied();
						let slot = target.primitive_index.unwrap_or(0);
						if let (Some(node), Some(material)) = (by_id, unavatar_scene_material_index(scene, material))
							&& slot < slots(scene, node).count()
						{
							paint.push((Key::Slot(node, slot), material as f32));
						}
						continue;
					}
					_ => {
						targets.clear();
						break;
					}
				};
				let by_id = target.source_node_id.as_ref().and_then(|id| ids.get(id)).copied();
				let by_path = || match paths.get(target.path.as_ref()?)?.as_slice() {
					&[index] => Some(index),
					_ => None,
				};
				if let Some(index) = target.node_index.or(by_id).or_else(by_path) {
					targets.push((index, *visible));
				}
			}
			if !(toggles_objects && !targets.is_empty() || paints && !paint.is_empty()) {
				continue;
			}
			let label = plain(action.label.rsplit('/').next().unwrap_or_default());
			let menu = action.triggers.iter().find_map(|t| match t {
				UnaRuntimeActionTrigger::ExpressionMenu { path } => Some(path.trim_matches('/')),
				_ => None,
			});
			if menu.is_none() && !paint.is_empty() {
				continue;
			}
			let parent = menu.and_then(|path| path.rsplit_once('/')).map_or("", |(parent, _)| parent);
			let folder = menu_names
				.get(parent)
				.cloned()
				.unwrap_or_else(|| plain(parent.rsplit('/').next().unwrap_or_default()));
			// 1つの項目が、物と材質の両方を替えることがある。
			let whole: Option<&mut Swap> = swaps
				.iter_mut()
				.find(|s: &&mut Swap| menu.is_some() && s.label == label && s.folder == folder);
			if let Some(whole) = whole.filter(|s| s.paint.is_empty() != paint.is_empty()) {
				whole.targets.extend(targets);
				whole.paint.extend(paint);
				continue;
			}
			swaps.push(Swap {
				id: action.id.clone(),
				label,
				folder,
				targets,
				paint,
			});
		}
		// メニューに無くても、部品として分かれている飾り物は付け外しできる。
		let switched = |node: usize| {
			let by_menu = layers
				.iter()
				.flat_map(|l| &l.states)
				.any(|s| s.writes.contains_key(&Key::Seen(node)));
			by_menu || swaps.iter().any(|s| s.targets.iter().any(|t| t.0 == node))
		};
		let parents = scene_parent_indices(scene);
		let mut parts = Vec::new();
		for (path, found) in &paths {
			let &[node] = found.as_slice() else { continue };
			let name = path.rsplit('/').next().unwrap_or_default();
			let mut line = std::iter::successors(Some(node), |n| parents.get(*n).copied().flatten());
			if scene.nodes[node].mesh.is_none() || !is_ornament(name) || line.any(switched) {
				continue;
			}
			if parts.iter().any(|p: &Swap| p.targets[0].0 == node) {
				continue;
			}
			// 帽子の飾りは、帽子と一緒に外す。残すと宙に浮く。
			let owner = ["_Accessories", "_Accessory", " Accessories"]
				.iter()
				.find_map(|tail| path.strip_suffix(tail));
			let owner = owner.map(|path| format!("part:{path}"));
			if let Some(whole) = parts.iter_mut().find(|p| Some(&p.id) == owner.as_ref()) {
				whole.targets.push((node, true));
				continue;
			}
			parts.push(Swap {
				id: format!("part:{path}"),
				label: name.split('_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "),
				folder: String::new(),
				targets: vec![(node, true)],
				paint: Vec::new(),
			});
		}
		swaps.extend(parts);
		// 演出が動かす溶け方を、止まった値で上書きしない。
		for layer in layers.iter_mut().filter(|l| l.params.iter().any(|p| played.contains(p))) {
			for state in &mut layer.states {
				state.writes.retain(|key, _| !matches!(key, Key::Paint(..)));
			}
		}
		Some(Self {
			layers,
			defaults,
			toggles,
			dials,
			swaps,
			outdated: written.is_none(),
			played,
		})
	}

	fn outcome(&self, values: &Values) -> Writes {
		let mut out = Writes::new();
		for state in self.layers.iter().filter_map(|layer| layer.settle(values)) {
			state.write(values, &mut out);
		}
		out
	}

	/// 衣装を着ただけの姿に、いちばん合うメニューの値。書き出しには、メニューの初めの値が入っていない。
	fn worn(&self, base: &impl Fn(&Key) -> f32) -> Values {
		let mut values = self.defaults.clone();
		let params: BTreeSet<&str> = self.toggles.iter().map(|t| t.param.as_str()).collect();
		for param in params {
			let layers: Vec<_> = self.layers.iter().filter(|l| l.params.contains(param)).collect();
			let mut candidates = vec![self.defaults.get(param).copied().unwrap_or(0.0), 0.0];
			candidates.extend(self.toggles.iter().filter(|t| t.param == param).map(|t| t.value));
			let mut best = (usize::MAX, candidates[0]);
			for value in candidates {
				values.insert(param.to_string(), value);
				let mut found = Writes::new();
				for state in layers.iter().filter_map(|l| l.settle(&values)) {
					state.write(&values, &mut found);
				}
				let wrong = found.iter().filter(|(key, value)| (base(key) - **value).abs() > 0.01).count();
				if wrong < best.0 {
					best = (wrong, value);
				}
			}
			values.insert(param.to_string(), best.1);
		}
		for dial in &self.dials {
			let layers: Vec<_> = self.layers.iter().filter(|l| l.params.contains(&dial.param)).collect();
			let start = self.defaults.get(&dial.param).copied().unwrap_or(0.0).clamp(0.0, 1.0);
			let mut best = (f32::INFINITY, start);
			for value in std::iter::once(start).chain((0..=20).map(|i| i as f32 * 0.05)) {
				values.insert(dial.param.clone(), value);
				let mut found = Writes::new();
				for state in layers.iter().filter_map(|l| l.settle(&values)) {
					state.write(&values, &mut found);
				}
				let wrong: f32 = found.iter().map(|(key, value)| (base(key) - value).abs()).sum();
				if wrong < best.0 - 0.01 {
					best = (wrong, value);
				}
			}
			values.insert(dial.param.clone(), best.1);
		}
		values
	}

	fn off_value(&self, toggle: &Toggle) -> Option<f32> {
		if toggle.value.abs() > 0.01 {
			return Some(0.0);
		}
		let mut others = self.toggles.iter().filter(|t| t.param == toggle.param && t.value.abs() > 0.01);
		others.next().map(|t| t.value)
	}
}

fn read_scene(scene: &UnaSceneSnapshot, key: &Key, slot_of: impl Fn(usize, usize) -> Option<usize>) -> f32 {
	match key {
		Key::Seen(node) => f32::from(scene.nodes[*node].visible),
		Key::Shape(node, shape) => blend_shape_weight(scene, *node, shape).unwrap_or(0.0),
		Key::Slot(node, slot) => slot_of(*node, *slot).map_or(-1.0, |i| i as f32),
		Key::Paint(node, name) => {
			let mut materials = (0..slots(scene, *node).count()).filter_map(|slot| scene.materials.get(slot_of(*node, slot)?));
			materials.find_map(|m| paint::read(m, name)).unwrap_or(0.0)
		}
	}
}

/// いま面に付いている材質。
fn worn_slot(scene: &UnaSceneSnapshot) -> impl Fn(usize, usize) -> Option<usize> + '_ {
	|node, slot| slots(scene, node).nth(slot).flatten()
}

fn set_slot(scene: &mut UnaSceneSnapshot, node: usize, slot: usize, material: Option<usize>) {
	let mesh = scene.nodes.get(node).and_then(|n| n.mesh);
	if let Some(primitive) = mesh.and_then(|m| scene.meshes.get_mut(m)).and_then(|m| m.get_mut(slot)) {
		primitive.material_index = material;
	}
}

fn write_scene(scene: &mut UnaSceneSnapshot, key: &Key, value: f32) {
	match key {
		Key::Seen(node) => {
			if let Some(node) = scene.nodes.get_mut(*node) {
				node.visible = value > 0.5;
			}
		}
		Key::Shape(node, shape) => {
			apply_blend_shape_weight(scene, *node, shape, value * 100.0);
		}
		Key::Slot(node, slot) => set_slot(scene, *node, *slot, (value >= 0.0).then_some(value as usize)),
		// 材質は写しを作って替える。`apply_unavatar_props` を見ること。
		Key::Paint(..) => {}
	}
}

fn kept_key(entry: &UnaPropBaseline) -> Key {
	match (&entry.shape, entry.slot) {
		(Some(shape), _) => Key::Shape(entry.node_index, shape.clone()),
		(None, Some(slot)) => Key::Slot(entry.node_index, slot),
		(None, None) => Key::Seen(entry.node_index),
	}
}

/// 小物が書き換えた所を、衣装を着ただけの姿に戻す。
pub(super) fn restore(document: &mut UnaDocument) {
	let baseline = std::mem::take(&mut document.runtime_state.prop_baseline);
	let made = document.runtime_state.prop_materials_from.take();
	if let Some(scene) = &mut document.scene {
		for entry in baseline {
			write_scene(scene, &kept_key(&entry), entry.value);
		}
		if let Some(made) = made {
			scene.materials.truncate(made);
		}
	}
}

/// 衣装を着ただけの姿での値を返す関数。
fn base_reader(document: &UnaDocument) -> impl Fn(&Key) -> f32 + '_ {
	let kept: Writes = document
		.runtime_state
		.prop_baseline
		.iter()
		.map(|b| (kept_key(b), b.value))
		.collect();
	move |key| match (kept.get(key), &document.scene) {
		(Some(value), _) => *value,
		(None, Some(scene)) => read_scene(scene, key, |node, slot| match kept.get(&Key::Slot(node, slot)) {
			Some(value) => (*value >= 0.0).then_some(*value as usize),
			None => worn_slot(scene)(node, slot),
		}),
		(None, None) => 0.0,
	}
}

/// 面に付ける材質。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Paint {
	Other(Option<usize>),
	/// 新しく作った物。値は `Repaint::made` での番号。
	Made(usize),
}

/// 材質の変わり方。面の付け替えが先、値の変化がその上に乗る。変わらない面は入らない。
#[derive(Default)]
struct Repaint {
	slots: Vec<(usize, usize, Paint)>,
	made: Vec<UnaMaterialPbr>,
}

fn repaint(scene: &UnaSceneSnapshot, changes: &Writes, slot_of: impl Fn(usize, usize) -> Option<usize>) -> Repaint {
	let nodes: BTreeSet<usize> = changes
		.keys()
		.filter(|k| matches!(k, Key::Paint(..) | Key::Slot(..)))
		.map(Key::node)
		.collect();
	let mut out = Repaint::default();
	// 多くの部品が、同じ材質を同じように変える。作るのは1度でよい。
	let mut done: Vec<(usize, Vec<(&str, f32)>, Option<usize>)> = Vec::new();
	for node in nodes {
		let values: Vec<(&str, f32)> = changes
			.iter()
			.filter_map(|(key, value)| match key {
				Key::Paint(n, name) if *n == node => Some((name.as_str(), *value)),
				_ => None,
			})
			.collect();
		for slot in 0..slots(scene, node).count() {
			let old = slot_of(node, slot);
			let new = match changes.get(&Key::Slot(node, slot)) {
				Some(value) => (*value >= 0.0).then_some(*value as usize),
				None => old,
			};
			let painted = new.filter(|_| !values.is_empty()).and_then(|i| {
				let known = done
					.iter()
					.find(|(from, with, _)| *from == i && *with == values)
					.map(|(_, _, made)| *made);
				known.unwrap_or_else(|| {
					let made = scene.materials.get(i).and_then(|m| paint::write(m, &values)).map(|material| {
						out.made.push(material);
						out.made.len() - 1
					});
					done.push((i, values.clone(), made));
					made
				})
			});
			match painted {
				Some(made) => out.slots.push((node, slot, Paint::Made(made))),
				None if new != old => out.slots.push((node, slot, Paint::Other(new))),
				None => {}
			}
		}
	}
	out
}

fn choices(document: &UnaDocument) -> Values {
	let set = document.runtime_state.active_wardrobe_set.as_deref().unwrap_or_default();
	document.runtime_state.prop_choices.get(set).cloned().unwrap_or_default()
}

fn chosen(kit: &Kit, worn: &Values, choices: &Values) -> Values {
	let mut values = worn.clone();
	for (param, value) in choices {
		if kit.toggles.iter().any(|t| t.param == *param) || kit.dials.iter().any(|d| d.param == *param) {
			values.insert(param.clone(), *value);
		}
	}
	values
}

/// いまの衣装のために選ばれている小物を、姿に重ねる。
pub fn apply_unavatar_props(document: &mut UnaDocument) {
	restore(document);
	if choices(document).is_empty() {
		return;
	}
	if let Some(kit) = Kit::read(document) {
		let worn = kit.worn(&base_reader(document));
		lay(document, &kit, &worn);
	}
}

/// 衣装を着ただけの姿に、選ばれている物を重ねる。
fn lay(document: &mut UnaDocument, kit: &Kit, worn: &Values) {
	let choices = choices(document);
	let mut changes = Writes::new();
	{
		let base = base_reader(document);
		let (before, after) = (kit.outcome(worn), kit.outcome(&chosen(kit, worn, &choices)));
		for key in before.keys().chain(after.keys()) {
			let at = |out: &Writes| out.get(key).copied().unwrap_or_else(|| base(key));
			if (at(&before) - at(&after)).abs() > 0.001 {
				changes.insert(key.clone(), at(&after));
			}
		}
		for swap in &kit.swaps {
			let Some(value) = choices.get(&swap.id) else { continue };
			let shows = swap.targets.iter().any(|(_, visible)| *visible);
			for &(node, visible) in &swap.targets {
				let on = if shows { visible } else { true };
				changes.insert(Key::Seen(node), f32::from(on == (*value > 0.5)));
			}
			if *value > 0.5 {
				changes.extend(swap.paint.iter().cloned());
			}
		}
		changes.retain(|key, value| (base(key) - *value).abs() > 0.001);
	}
	for (param, value) in choices {
		if kit.played.contains(&param) {
			document.runtime_state.parameter_values.insert(param, value);
		}
	}
	let Some(scene) = &mut document.scene else { return };
	let kept = |scene: &UnaSceneSnapshot, key: &Key| UnaPropBaseline {
		node_index: key.node(),
		shape: match key {
			Key::Shape(_, shape) => Some(shape.clone()),
			_ => None,
		},
		slot: match key {
			Key::Slot(_, slot) => Some(*slot),
			_ => None,
		},
		value: read_scene(scene, key, worn_slot(scene)),
	};
	// 材質は多くの部品が共有する。替わる部品の分だけ写しを作り、戻す時に捨てる。
	let paint = repaint(scene, &changes, worn_slot(scene));
	let from = scene.materials.len();
	if !paint.made.is_empty() {
		document.runtime_state.prop_materials_from = Some(from);
		scene.materials.extend(paint.made);
	}
	for (node, slot, paint) in paint.slots {
		document.runtime_state.prop_baseline.push(kept(scene, &Key::Slot(node, slot)));
		let material = match paint {
			Paint::Other(material) => material,
			Paint::Made(made) => Some(from + made),
		};
		set_slot(scene, node, slot, material);
	}
	for (key, value) in changes {
		if matches!(key, Key::Seen(_) | Key::Shape(..)) {
			document.runtime_state.prop_baseline.push(kept(scene, &key));
			write_scene(scene, &key, value);
		}
	}
	animator_toggle::apply(document);
}

struct Listed {
	prop: UnavatarProp,
	/// 書き込む名前と、着ける値・外す値。
	param: String,
	on: Option<f32>,
	off: Option<f32>,
	/// 何も選んでいない時の値。
	natural: f32,
}

#[derive(Default)]
struct List {
	items: Vec<Listed>,
	dials: Vec<UnavatarDial>,
	outdated_dials: Vec<String>,
	unsupported: Vec<String>,
}

/// いま着ていない衣装だけが使う形。
fn foreign_meshes(document: &UnaDocument) -> BTreeSet<usize> {
	let active = document.runtime_model().active_asset_groups().to_vec();
	let groups = document.scene.iter().flat_map(|s| &s.asset_group_ownership);
	let (worn, other): (Vec<_>, Vec<_>) = groups.partition(|g| active.contains(&g.group_id));
	if worn.is_empty() {
		return BTreeSet::new();
	}
	let meshes = |list: Vec<&UnaSceneAssetGroupOwnership>| {
		list.into_iter()
			.flat_map(|g| &g.mesh_primitives)
			.map(|p| p.mesh_index)
			.collect::<BTreeSet<_>>()
	};
	let worn = meshes(worn);
	meshes(other).into_iter().filter(|m| !worn.contains(m)).collect()
}

fn list(document: &UnaDocument) -> List {
	let (Some(kit), Some(scene)) = (Kit::read(document), &document.scene) else {
		return Default::default();
	};
	let base = base_reader(document);
	let worn = kit.worn(&base);
	let now = chosen(&kit, &worn, &choices(document));
	let seen = scene.effective_visibility();
	let parents = scene_parent_indices(scene);
	let within = |node: usize| {
		parents
			.get(node)
			.copied()
			.flatten()
			.is_none_or(|p| seen.get(p).copied().unwrap_or(false))
	};
	let mut drawn = vec![false; scene.nodes.len()];
	// 粒を出す物は、面を持たなくても見える。
	let source = document.unavatar.as_ref().map(|u| &u.source["particles"]);
	let sparks: BTreeSet<&str> = source
		.and_then(Value::as_array)
		.into_iter()
		.flatten()
		.filter_map(|p| p["nodeId"].as_str())
		.collect();
	let shows = |i: &usize| {
		let node = &scene.nodes[*i];
		node.mesh.is_some() || node.source_node_id.as_deref().is_some_and(|id| sparks.contains(id))
	};
	for i in (0..scene.nodes.len()).filter(shows) {
		let mut at = Some(i);
		while let Some(i) = at.filter(|i| !drawn[*i]) {
			drawn[i] = true;
			at = parents.get(i).copied().flatten();
		}
	}
	// 着ていない服の部品は、骨へ付け替わって親が見えていても、ここには無い物として扱う。
	let foreign = foreign_meshes(document);
	let absent = |node: usize| scene.nodes[node].mesh.is_some_and(|m| foreign.contains(&m));
	let is_face = |node: usize| {
		let mesh = scene.nodes[node].mesh.and_then(|m| scene.meshes.get(m));
		mesh.is_some_and(|m| {
			let mut names = m.iter().flat_map(|p| &p.morph_target_names);
			names.any(|n| {
				let plain = n.to_ascii_lowercase();
				["v_aa", "blink", "jawopen", "mouth", "まばたき"]
					.iter()
					.any(|word| plain.contains(word))
			})
		})
	};
	let (mut out, mut unsupported) = (Vec::<Listed>::new(), Vec::new());
	for toggle in &kit.toggles {
		let folder = toggle.folder.last().cloned().unwrap_or_default();
		if kit.played.contains(&toggle.param) {
			if toggle.value.abs() < 0.01 || !played_here(document, &toggle.param, &within) {
				continue;
			}
			let value = document.runtime_state.parameter_values.get(&toggle.param).copied().unwrap_or(0.0);
			out.push(Listed {
				prop: UnavatarProp {
					id: format!("{}={}", toggle.param, toggle.value),
					label: thing(&toggle.label),
					folder,
					on: value > 0.5,
				},
				param: toggle.param.clone(),
				on: Some(toggle.value),
				off: Some(0.0),
				natural: kit.defaults.get(&toggle.param).copied().unwrap_or(0.0),
			});
			continue;
		}
		let Some(other) = kit.off_value(toggle) else { continue };
		let mut with = now.clone();
		with.insert(toggle.param.clone(), toggle.value);
		let mut without = now.clone();
		without.insert(toggle.param.clone(), other);
		let mine = || kit.layers.iter().filter(|l| l.params.contains(&toggle.param));
		let (a, b) = (kit.outcome(&with), kit.outcome(&without));
		let (mut shown, mut hidden, mut shaped, mut here) = (0, 0, 0, false);
		let mut painted = [Writes::new(), Writes::new()];
		for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
			let at = |out: &Writes| out.get(key).copied().unwrap_or_else(|| base(key));
			let (x, y) = (at(&a), at(&b));
			if (x - y).abs() <= 0.001 || !drawn[key.node()] || absent(key.node()) {
				continue;
			}
			match key {
				Key::Seen(_) if x > y => shown += 1,
				Key::Seen(_) => hidden += 1,
				Key::Shape(node, _) if is_face(*node) => continue,
				Key::Shape(..) => shaped += 1,
				Key::Paint(..) | Key::Slot(..) => {
					painted[0].insert(key.clone(), x);
					painted[1].insert(key.clone(), y);
					continue;
				}
			}
			here |= if matches!(key, Key::Seen(_)) {
				within(key.node())
			} else {
				seen[key.node()]
			};
		}
		// 値が変わっても、こちらの描き方では同じに見えることがある。その時は、できるふりをしない。
		let recolored: BTreeSet<usize> = painted_nodes(&painted[0])
			.filter(|node| looks_differ(scene, *node, &painted[0], &painted[1], &base))
			.collect();
		let lost = !painted[0].is_empty() && recolored.is_empty() && painted[0].keys().any(|k| seen[k.node()]);
		here |= recolored.iter().any(|node| seen[*node]);
		shaped += recolored.len();
		// 物ごと消えている衣装では、残った体型の変化だけを切り替えても意味がない。
		let has_body = mine()
			.flat_map(|l| &l.states)
			.flat_map(|s| s.writes.keys())
			.any(|k| matches!(k, Key::Seen(node) if drawn[*node]));
		if has_body && shown + hidden + recolored.len() == 0 {
			continue;
		}
		if lost && shown + hidden + shaped == 0 {
			let name = thing(&toggle.label);
			if !unsupported.contains(&name) {
				unsupported.push(name);
			}
			continue;
		}
		if !here || shown + hidden + shaped == 0 || (toggle.value.abs() < 0.01 && shown == 0) {
			continue;
		}
		if mine().any(|l| [&with, &without].iter().any(|v| l.settle(v).is_some_and(|s| s.partial))) {
			let name = thing(&toggle.label);
			if !unsupported.contains(&name) {
				unsupported.push(name);
			}
			continue;
		}
		let named_off = |values: &Values| mine().filter_map(|l| l.settle(values)).any(|s| says_off(&s.name));
		let removes = (named_off(&with) && !named_off(&without)) || (shown + hidden > 0 && shown == 0);
		// 外した時に現れる物だけが見えているなら、本体はこの衣装に無い。
		if removes && shown > 0 && hidden == 0 {
			continue;
		}
		let active = (now.get(&toggle.param).copied().unwrap_or(0.0) - toggle.value).abs() < 0.01;
		let zero = toggle.value.abs() < 0.01;
		let (on, off) = if removes { (other, toggle.value) } else { (toggle.value, other) };
		out.push(Listed {
			prop: UnavatarProp {
				id: format!("{}={}", toggle.param, toggle.value),
				label: if removes { thing(&toggle.label) } else { toggle.label.clone() },
				folder,
				on: active != removes,
			},
			param: toggle.param.clone(),
			on: Some(on),
			// 「0」を選ぶ項目は、ほかの物を選ぶことでしか外れない。
			off: (!zero).then_some(off),
			natural: worn.get(&toggle.param).copied().unwrap_or(0.0),
		});
	}
	for swap in &kit.swaps {
		let reach = swap.targets.iter().any(|&(node, _)| drawn[node] && !absent(node) && within(node));
		let paints = swap
			.paint
			.iter()
			.any(|(key, value)| seen[key.node()] && (base(key) - value).abs() > 0.5);
		if !reach && !paints {
			continue;
		}
		let on = match swap.targets.is_empty() {
			true => choices(document).get(&swap.id).is_some_and(|v| *v > 0.5),
			false => false,
		};
		let shows = swap.targets.iter().any(|(_, visible)| *visible);
		let mut shown: Vec<usize> = swap.targets.iter().filter(|(_, visible)| *visible || !shows).map(|t| t.0).collect();
		if swap.id.starts_with("part:") {
			shown.truncate(1);
		}
		out.push(Listed {
			prop: UnavatarProp {
				id: swap.id.clone(),
				label: thing(&swap.label),
				folder: swap.folder.clone(),
				on: if shown.is_empty() {
					on
				} else {
					shown.iter().all(|&node| scene.nodes[node].visible)
				},
			},
			param: swap.id.clone(),
			on: Some(1.0),
			off: Some(0.0),
			natural: f32::from(!shown.is_empty() && shown.iter().all(|&node| base(&Key::Seen(node)) > 0.5)),
		});
	}
	let (mut dials, mut outdated_dials) = (Vec::new(), Vec::new());
	for dial in &kit.dials {
		let label = plain(&dial.label);
		let mine: Vec<_> = kit.layers.iter().filter(|l| l.params.contains(&dial.param)).collect();
		let turns = mine
			.iter()
			.flat_map(|l| &l.states)
			.flat_map(|s| &s.curves)
			.any(|c| c.param == dial.param);
		if !turns {
			if kit.outdated {
				outdated_dials.push(label);
			}
			continue;
		}
		let looks = [0.0, 0.25, 0.5, 0.75, 1.0].map(|value| {
			let mut values = now.clone();
			values.insert(dial.param.clone(), value);
			let partial = mine.iter().any(|l| l.settle(&values).is_some_and(|s| s.partial));
			(kit.outcome(&values), partial)
		});
		let moved = |key: &Key| {
			looks
				.iter()
				.any(|(w, _)| (w.get(key).copied().unwrap_or_else(|| base(key)) - base(key)).abs() > 0.001)
		};
		let keys: BTreeSet<&Key> = mine
			.iter()
			.flat_map(|l| &l.states)
			.flat_map(|s| &s.curves)
			.map(|c| &c.key)
			.collect();
		if !keys.iter().any(|key| seen[key.node()] && drawn[key.node()] && moved(key)) {
			continue;
		}
		let paints = keys.iter().any(|key| matches!(key, Key::Paint(..) | Key::Slot(..)));
		let shapes = keys.iter().any(|key| matches!(key, Key::Seen(_) | Key::Shape(..)));
		let shows = || {
			let mut nodes = painted_nodes(&looks[0].0).filter(|node| keys.iter().any(|k| k.node() == *node));
			nodes.any(|node| {
				[2, 4]
					.into_iter()
					.any(|i| looks_differ(scene, node, &looks[0].0, &looks[i].0, &base))
			})
		};
		if looks.iter().any(|(_, partial)| *partial) || (paints && !shapes && !shows()) {
			unsupported.push(label);
			continue;
		}
		let at = |values: &Values| values.get(&dial.param).copied().unwrap_or(0.0).clamp(0.0, 1.0);
		dials.push(UnavatarDial {
			id: dial.param.clone(),
			label,
			folder: dial.folder.last().cloned().unwrap_or_default(),
			value: at(&now),
			natural: at(&worn),
		});
	}
	List {
		items: out,
		dials,
		outdated_dials,
		unsupported,
	}
}

fn painted_nodes(changes: &Writes) -> impl Iterator<Item = usize> + '_ {
	let nodes: BTreeSet<usize> = changes
		.keys()
		.filter(|k| matches!(k, Key::Paint(..) | Key::Slot(..)))
		.map(Key::node)
		.collect();
	nodes.into_iter()
}

/// 2通りの書き換えで、部品の材質が違って見えるか。
fn looks_differ(scene: &UnaSceneSnapshot, node: usize, a: &Writes, b: &Writes, base: &impl Fn(&Key) -> f32) -> bool {
	let slot_of = |node, slot| {
		let value = base(&Key::Slot(node, slot));
		(value >= 0.0).then_some(value as usize)
	};
	let [a, b] = [a, b].map(|changes| {
		let mine = changes
			.iter()
			.filter(|(key, _)| key.node() == node)
			.map(|(key, value)| (key.clone(), *value))
			.collect();
		repaint(scene, &mine, slot_of)
	});
	fn worn<'a>(scene: &'a UnaSceneSnapshot, paint: &'a Repaint, slot: usize, old: Option<usize>) -> Option<&'a UnaMaterialPbr> {
		match paint
			.slots
			.iter()
			.find(|(_, s, _)| *s == slot)
			.map_or(Paint::Other(old), |(_, _, paint)| *paint)
		{
			Paint::Made(made) => paint.made.get(made),
			Paint::Other(index) => scene.materials.get(index?),
		}
	}
	(0..slots(scene, node).count()).any(|slot| {
		let old = slot_of(node, slot);
		worn(scene, &a, slot, old) != worn(scene, &b, slot, old)
	})
}

fn played_here(document: &UnaDocument, param: &str, within: &impl Fn(usize) -> bool) -> bool {
	let actions = document.runtime_actions.iter().flat_map(|a| &a.actions);
	let mine = actions.filter(|a| animator_toggle::owns(&a.id) && a.parameter_assignments().contains_key(param));
	mine.flat_map(|a| &a.effects).any(|effect| match effect {
		UnaRuntimeActionEffect::NodeVisibility { target, .. } => target.node_index.is_some_and(within),
		_ => false,
	})
}

/// いまの衣装で付け外しできる物と、長さを変えられる物。
pub fn unavatar_props(document: &UnaDocument) -> UnavatarProps {
	let list = list(document);
	UnavatarProps {
		items: list.items.into_iter().map(|l| l.prop).collect(),
		dials: list.dials,
		outdated_dials: list.outdated_dials,
		unsupported: list.unsupported,
	}
}

/// いまの衣装のための選び方を1つ変える。元の姿と同じなら、選んでいないのと同じにする。
fn choose(document: &mut UnaDocument, param: &str, value: f32, natural: f32) {
	let set = document.runtime_state.active_wardrobe_set.clone().unwrap_or_default();
	let choices = document.runtime_state.prop_choices.entry(set.clone()).or_default();
	if (value - natural).abs() < 0.001 {
		choices.remove(param);
	} else {
		choices.insert(param.to_string(), value);
	}
	if choices.is_empty() {
		document.runtime_state.prop_choices.remove(&set);
	}
}

/// 長さや大きさを変える。値は 0 から 1。
pub fn set_unavatar_dial(document: &mut UnaDocument, id: &str, value: f32) -> Result<(), String> {
	DialHand::take(document).ok_or("this avatar has no menu")?.turn(document, id, value)
}

/// ダイヤルをつまんでいる手。メニューを読み解いた結果を持ち続け、動かすたびに読み直さない。
pub struct DialHand {
	kit: Kit,
	worn: Values,
	set: Option<String>,
}

impl DialHand {
	pub fn take(document: &UnaDocument) -> Option<Self> {
		let kit = Kit::read(document)?;
		let worn = kit.worn(&base_reader(document));
		let set = document.runtime_state.active_wardrobe_set.clone();
		Some(Self { kit, worn, set })
	}

	/// 着替えた後は、持ち直す。
	pub fn fits(&self, document: &UnaDocument) -> bool {
		self.set == document.runtime_state.active_wardrobe_set
	}

	pub fn turn(&self, document: &mut UnaDocument, id: &str, value: f32) -> Result<(), String> {
		if !value.is_finite() {
			return Err(format!("dial {id}: value is not a number"));
		}
		if self.kit.dials.iter().all(|d| d.param != id) {
			return Err(format!("dial not found: {id}"));
		}
		let natural = self.worn.get(id).copied().unwrap_or(0.0);
		choose(document, id, value.clamp(0.0, 1.0), natural);
		restore(document);
		lay(document, &self.kit, &self.worn);
		Ok(())
	}
}

/// 小物を1つ付け外しする。演出付きの物は、動かすべきメニューの名前と値を返す。
pub fn set_unavatar_prop(document: &mut UnaDocument, id: &str, on: bool) -> Result<Option<(String, f32)>, String> {
	let item = list(document)
		.items
		.into_iter()
		.find(|l| l.prop.id == id)
		.ok_or_else(|| format!("prop not found: {id}"))?;
	let Some(value) = (if on { item.on } else { item.off }) else {
		return Ok(None);
	};
	choose(document, &item.param, value, item.natural);
	let played = document
		.runtime_actions
		.iter()
		.flat_map(|a| &a.actions)
		.any(|a| animator_toggle::owns(&a.id) && a.parameter_assignments().contains_key(&item.param));
	if played {
		return Ok(Some((item.param, value)));
	}
	apply_unavatar_props(document);
	Ok(None)
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	use un_avatar_core::UnaSceneNode;

	const PARTS: [&str; 7] = ["Body", "Hat", "Cat", "Ribbon", "Coat", "Glasses", "Glasses_Accessories"];

	/// 頭の飾りは択一、リボンは「外す」ための切り替え、コートは両方の状態を書く。
	fn avatar() -> UnaDocument {
		let clip = |name: &str, active: &[(&str, u8)]| {
			let curves: Vec<_> = active
				.iter()
				.map(|(path, v)| json!({"path": path, "propertyName": "m_IsActive", "type": "UnityEngine.GameObject", "lastValue": v}))
				.collect();
			json!({"name": name, "motionType": "AnimationClip", "curveBindings": curves})
		};
		let go = |to: &str, param: &str, mode: &str, at: u8| json!({"destinationState": to, "conditions": [{"parameter": param, "mode": mode, "threshold": at}]});
		let head = |i: u8| clip("Head", &[("Hat", u8::from(i == 1)), ("Cat", u8::from(i == 2))]);
		let source = json!({
			"modularAvatar": {"components": [{
				"type": "VRC.SDK3.Avatars.ScriptableObjects.VRCExpressionsMenu.Control",
				"fields": {"name": "Acce", "type": "SubMenu", "subMenu": {"controls": [
					{"name": "Head\nOFF", "type": "Toggle", "parameter": "Head", "value": 0},
					{"name": "Hat", "type": "Toggle", "parameter": "Head", "value": 1},
					{"name": "Cat", "type": "Toggle", "parameter": "Head", "value": 2},
					{"name": "Ribbon OFF", "type": "Toggle", "parameter": "Ribbon", "value": 1},
					{"name": "Coat", "type": "Toggle", "parameter": "Coat", "value": 1}
				]}}
			}]},
			"animator": {"controllers": [{
				"vrcLayerType": "FX",
				"motionBasePath": "",
				"parameters": [{"name": "Head", "type": "Int"}, {"name": "Ribbon", "type": "Bool"}, {"name": "Coat", "type": "Bool"}],
				"layers": [
					{"name": "Head", "defaultWeight": 1,
						"states": [
							{"name": "None", "motion": head(0)}, {"name": "Hat", "motion": head(1)}, {"name": "Cat", "motion": head(2)}
						],
						"anyStateTransitions": [go("None", "Head", "Equals", 0), go("Hat", "Head", "Equals", 1), go("Cat", "Head", "Equals", 2)]},
					{"name": "Ribbon", "defaultWeight": 1, "states": [
						{"name": "Ribbon_ON", "motion": clip("Default", &[]), "transitions": [go("Ribbon_OFF", "Ribbon", "If", 0)]},
						{"name": "Ribbon_OFF", "motion": clip("Ribbon_OFF", &[("Ribbon", 0)]), "transitions": [go("Ribbon_ON", "Ribbon", "IfNot", 0)]}
					]},
					{"name": "Coat", "defaultWeight": 1,
						"states": [{"name": "Coat_On", "motion": clip("on", &[("Coat", 1)])}, {"name": "Coat_Off", "motion": clip("off", &[("Coat", 0)])}],
						"anyStateTransitions": [go("Coat_On", "Coat", "If", 0), go("Coat_Off", "Coat", "IfNot", 0)]}
				]
			}]}
		});
		let node = |name: &str, children: &[usize]| -> UnaSceneNode {
			let mesh = children.is_empty().then_some(0);
			let visible = !["Hat", "Cat"].contains(&name);
			let transform = Mat4::IDENTITY.to_cols_array();
			serde_json::from_value(json!({"name": name, "children": children, "mesh": mesh, "visible": visible, "transform": transform}))
				.unwrap()
		};
		let below: Vec<usize> = (1..=PARTS.len()).collect();
		let mut nodes = vec![node("", &below)];
		nodes.extend(PARTS.iter().map(|name| node(name, &[])));
		UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes,
				roots: vec![0],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: String::new(),
				source,
			}),
			..Default::default()
		}
	}

	fn seen(document: &UnaDocument) -> Vec<&'static str> {
		let nodes = &document.scene.as_ref().unwrap().nodes;
		PARTS
			.iter()
			.enumerate()
			.filter(|(i, _)| nodes[i + 1].visible)
			.map(|(_, name)| *name)
			.collect()
	}

	fn worn(document: &UnaDocument) -> Vec<(String, bool)> {
		unavatar_props(document).items.into_iter().map(|p| (p.label, p.on)).collect()
	}

	fn pairs(list: &[(&str, bool)]) -> Vec<(String, bool)> {
		list.iter().map(|(name, on)| (name.to_string(), *on)).collect()
	}

	#[test]
	fn menu_switches_become_things_that_are_worn_or_not() {
		let document = avatar();
		// 「外す」の項目も、物の名前と「着けている」で見せる。コートの初めの値は、姿から分かる。
		let expected = [("Hat", false), ("Cat", false), ("Ribbon", true), ("Coat", true), ("Glasses", true)];
		assert_eq!(worn(&document), pairs(&expected));
	}

	#[test]
	fn a_part_that_only_gives_off_particles_can_be_switched() {
		let mut document = avatar();
		let hat = &mut document.scene.as_mut().unwrap().nodes[1 + PARTS.iter().position(|p| *p == "Hat").unwrap()];
		(hat.mesh, hat.source_node_id) = (None, Some("hat".into()));
		let listed = |d: &UnaDocument| worn(d).iter().any(|(name, _)| name == "Hat");
		assert!(!listed(&document), "an empty part shows nothing");
		document.unavatar.as_mut().unwrap().source["particles"] = json!([{"nodeId": "hat"}]);
		assert!(listed(&document));
	}

	#[test]
	fn things_of_an_outfit_that_is_not_worn_are_left_out() {
		let mut document = avatar();
		let scene = document.scene.as_mut().unwrap();
		// 部品ごとに別の形を持たせ、帽子とリボンは着ていない衣装の物にする。
		for i in 1..=PARTS.len() {
			scene.nodes[i].mesh = Some(i - 1);
		}
		let group = |id: &str, meshes: &[usize]| UnaSceneAssetGroupOwnership {
			group_id: id.into(),
			mesh_primitives: meshes
				.iter()
				.map(|&mesh_index| un_avatar_core::UnaMeshPrimitiveKey {
					mesh_index,
					primitive_index: 0,
				})
				.collect(),
			..Default::default()
		};
		scene.asset_group_ownership = vec![group("worn", &[0, 2, 4, 5, 6]), group("other", &[0, 1, 3])];
		assert_eq!(foreign_meshes(&document), BTreeSet::new());
		document.runtime_state.active_asset_groups = vec!["worn".into()];
		assert_eq!(foreign_meshes(&document), BTreeSet::from([1, 3]));
		let names: Vec<_> = worn(&document).into_iter().map(|(name, _)| name).collect();
		assert_eq!(names, ["Cat", "Coat", "Glasses"]);
	}

	#[test]
	fn one_head_piece_replaces_another_and_everything_can_be_undone() {
		let mut document = avatar();
		let start = seen(&document);
		set_unavatar_prop(&mut document, "Head=1", true).unwrap();
		assert_eq!(seen(&document), ["Body", "Hat", "Ribbon", "Coat", "Glasses", "Glasses_Accessories"]);
		set_unavatar_prop(&mut document, "Head=2", true).unwrap();
		assert_eq!(seen(&document), ["Body", "Cat", "Ribbon", "Coat", "Glasses", "Glasses_Accessories"]);
		set_unavatar_prop(&mut document, "Ribbon=1", false).unwrap();
		set_unavatar_prop(&mut document, "part:Glasses", false).unwrap();
		assert_eq!(seen(&document), ["Body", "Cat", "Coat"]);
		set_unavatar_prop(&mut document, "Head=2", false).unwrap();
		set_unavatar_prop(&mut document, "Ribbon=1", true).unwrap();
		set_unavatar_prop(&mut document, "part:Glasses", true).unwrap();
		assert_eq!(seen(&document), start);
		assert!(document.runtime_state.prop_choices.is_empty(), "元の姿なら、何も覚えない");
		assert!(document.runtime_state.prop_baseline.is_empty());
	}

	#[test]
	fn choices_belong_to_the_outfit_they_were_made_for() {
		let mut document = avatar();
		document.runtime_state.active_wardrobe_set = Some("dress".into());
		set_unavatar_prop(&mut document, "Head=1", true).unwrap();
		restore(&mut document);
		document.runtime_state.active_wardrobe_set = Some("suit".into());
		apply_unavatar_props(&mut document);
		assert!(!seen(&document).contains(&"Hat"));
		document.runtime_state.active_wardrobe_set = Some("dress".into());
		apply_unavatar_props(&mut document);
		assert!(seen(&document).contains(&"Hat"));
	}

	#[test]
	fn what_the_outfit_hides_is_not_offered() {
		let mut document = avatar();
		document.scene.as_mut().unwrap().nodes[4].visible = false;
		assert!(worn(&document).iter().all(|(name, _)| name != "Ribbon"));
		assert!(set_unavatar_prop(&mut document, "Ribbon=1", true).is_err());
	}

	#[test]
	fn only_ornaments_are_taken_from_part_names() {
		for name in ["Hat", "Hat_Accessories", "SquirrelHat", "メガネ", "Earrings"] {
			assert!(is_ornament(name), "{name}");
		}
		for name in ["Shirt", "Chat", "Skirt", "Body_b", "Hair005", "Capsule"] {
			assert!(!is_ornament(name), "{name}");
		}
	}

	fn control(kind: &str, name: &str, param: &str) -> Value {
		match kind {
			"RadialPuppet" => json!({"name": name, "type": kind, "subParameters": [{"name": param}]}),
			_ => json!({"name": name, "type": kind, "parameter": param, "value": 1}),
		}
	}

	/// 2つの部品が1つの材質を分け合う。片方だけの色・材質を替え、髪の長さをダイヤルで決める。
	fn painted() -> UnaDocument {
		let curve = |path: &str, name: &str, value: f32| json!({"path": path, "propertyName": name, "type": "UnityEngine.SkinnedMeshRenderer", "lastValue": value});
		let state = |name: &str, curves: Value, objects: Value, to: &str, mode: &str, param: &str| {
			let go = json!([{"destinationState": to, "conditions": [{"parameter": param, "mode": mode, "threshold": 0}]}]);
			let motion = json!({"motionType": "AnimationClip", "curveBindings": curves, "objectReferenceBindings": objects,
				"objectReferenceBindingCount": objects.as_array().unwrap().len()});
			json!({"name": name, "motion": motion, "transitions": go})
		};
		let lit = |on: f32| {
			json!([
				curve("Lamp", "material._EmissionColor.r", on),
				curve("Lamp", "material._Nothing", on),
				curve("Lamp", "material._Color.g", 1.0 - on)
			])
		};
		let coat = |name: &str| json!([{"path": "Lamp", "propertyName": "m_Materials.Array.data[0]", "type": "UnityEngine.SkinnedMeshRenderer", "lastValue": {"name": name}}]);
		let still = json!([]);
		let source = json!({
			"modularAvatar": {"components": [{
				"type": "VRC.SDK3.Avatars.ScriptableObjects.VRCExpressionsMenu.Control",
				"fields": {"name": "All", "type": "SubMenu", "subMenu": {"controls": [
					control("Toggle", "Light", "Light"), control("Toggle", "Gold", "Gold"),
					control("RadialPuppet", "Hair", "Hair"), control("RadialPuppet", "Size", "Size"),
				]}}
			}]},
			"animator": {"menuDefaults": {"Hair": 0.5, "Size": 0.0}, "controllers": [{
				"vrcLayerType": "FX", "motionBasePath": "",
				"parameters": [{"name": "Light", "type": "Bool"}, {"name": "Gold", "type": "Bool"}, {"name": "Hair", "type": "Float"}, {"name": "Size", "type": "Float"}],
				"layers": [
					{"name": "Light", "defaultWeight": 1, "defaultState": "off", "states": [
						state("off", lit(0.0), still.clone(), "on", "If", "Light"), state("on", lit(1.0), still.clone(), "off", "IfNot", "Light")]},
					{"name": "Gold", "defaultWeight": 1, "defaultState": "off", "states": [
						state("off", still.clone(), coat("White"), "on", "If", "Gold"), state("on", still.clone(), coat("Gold"), "off", "IfNot", "Gold")]},
					{"name": "Hair", "defaultWeight": 1, "defaultState": "hair", "states": [{
						"name": "hair", "transitions": [], "motion": {"motionType": "AnimationClip"}, "timeParameter": "Hair",
						"timeCurves": [
							{"path": "Hair", "propertyName": "blendShape.long", "type": "UnityEngine.SkinnedMeshRenderer", "samples": [0, 0, 100]},
							{"path": "Hair", "propertyName": "blendShape.short", "type": "UnityEngine.SkinnedMeshRenderer", "samples": [100, 0, 0]}]}]},
					{"name": "Size", "defaultWeight": 1, "defaultState": "size", "states": [{
						"name": "size", "transitions": [], "motion": {"motionType": "BlendTree", "blendType": "Simple1D", "blendParameter": "Size", "children": [
							{"threshold": 1.0, "motionType": "AnimationClip", "curveBindings": [curve("Hair", "blendShape.wide", 80.0)]},
							{"threshold": 0.0, "motionType": "AnimationClip", "curveBindings": [curve("Hair", "blendShape.wide", 0.0)]}]}}]}
				]
			}]}
		});
		let node = |name: &str, mesh: Option<usize>, children: &[usize]| -> UnaSceneNode {
			serde_json::from_value(
				json!({"name": name, "children": children, "mesh": mesh, "visible": true, "transform": Mat4::IDENTITY.to_cols_array()}),
			)
			.unwrap()
		};
		let material = |name: &str| UnaMaterialPbr {
			name: Some(name.into()),
			liltoon_like: Some(Default::default()),
			unavatar_material: Some(
				json!({"family": "liltoon", "sourceShader": "lilToon", "floatParams": {"_UseEmission": 1.0}, "colorParams": {"_EmissionColor": [0.0, 0.5, 0.5, 1.0], "_Color": [1.0, 1.0, 1.0, 1.0], "_BaseColor": [1.0, 1.0, 1.0, 1.0]}}),
			),
			..Default::default()
		};
		let mesh = |shapes: &[&str]| -> Vec<UnaMeshBuffers> {
			let targets: Vec<_> = shapes.iter().map(|_| json!({"position_deltas": []})).collect();
			serde_json::from_value(
				json!([{"positions": [], "indices": [], "material_index": 0, "morph_target_names": shapes,
				"morph_targets": targets, "default_morph_weights": vec![0.0; shapes.len()]}]),
			)
			.unwrap()
		};
		UnaDocument {
			scene: Some(UnaSceneSnapshot {
				nodes: vec![node("", None, &[1, 2]), node("Lamp", Some(0), &[]), node("Hair", Some(1), &[])],
				roots: vec![0],
				meshes: vec![mesh(&[]), mesh(&["long", "short", "wide"])],
				materials: vec![material("White"), material("Gold")],
				..Default::default()
			}),
			unavatar: Some(UnaUnavatarExtension {
				spec_version: String::new(),
				source,
			}),
			..Default::default()
		}
	}

	#[test]
	fn a_color_changes_on_one_part_and_leaves_the_shared_material_alone() {
		let mut document = painted();
		let start = document.scene.clone();
		assert_eq!(worn(&document), pairs(&[("Light", false), ("Gold", false)]));
		set_unavatar_prop(&mut document, "Light=1", true).unwrap();
		let scene = document.scene.as_ref().unwrap();
		let lamp = &scene.materials[scene.meshes[0][0].material_index.unwrap()];
		assert_eq!(lamp.emissive_factor, [1.0, 0.5, 0.5]);
		assert_eq!(lamp.base_color_factor, [1.0, 0.0, 1.0, 1.0]);
		assert_eq!(lamp.liltoon_like.as_ref().unwrap().emission.color_factor[0], 1.0);
		assert_eq!(
			(scene.meshes[1][0].material_index, &scene.materials[0]),
			(Some(0), &start.as_ref().unwrap().materials[0])
		);
		assert_eq!(worn(&document), pairs(&[("Light", true), ("Gold", false)]));
		// 材質ごと替えた上にも、光る色が乗る。
		set_unavatar_prop(&mut document, "Gold=1", true).unwrap();
		let scene = document.scene.as_ref().unwrap();
		let lamp = &scene.materials[scene.meshes[0][0].material_index.unwrap()];
		assert_eq!((lamp.name.as_deref(), lamp.emissive_factor[0]), (Some("Gold"), 1.0));
		set_unavatar_prop(&mut document, "Light=1", false).unwrap();
		assert_eq!(document.scene.as_ref().unwrap().meshes[0][0].material_index, Some(1));
		set_unavatar_prop(&mut document, "Gold=1", false).unwrap();
		assert_eq!(document.scene, start);
	}

	#[test]
	fn a_dial_follows_the_curve_and_returns_to_where_it_started() {
		let mut document = painted();
		let shapes = |d: &UnaDocument| d.scene.as_ref().unwrap().meshes[1][0].default_morph_weights.clone();
		let dials = unavatar_props(&document).dials;
		assert_eq!(
			dials.iter().map(|d| (d.label.as_str(), d.value)).collect::<Vec<_>>(),
			[("Hair", 0.5), ("Size", 0.0)]
		);
		set_unavatar_dial(&mut document, "Hair", 0.75).unwrap();
		set_unavatar_dial(&mut document, "Size", 0.5).unwrap();
		assert_eq!(shapes(&document), [0.5, 0.0, 0.4]);
		set_unavatar_dial(&mut document, "Hair", 0.25).unwrap();
		assert_eq!(shapes(&document), [0.0, 0.5, 0.4]);
		assert_eq!(unavatar_props(&document).dials[0].value, 0.25);
		set_unavatar_dial(&mut document, "Hair", 0.5).unwrap();
		set_unavatar_dial(&mut document, "Size", 0.0).unwrap();
		assert_eq!(shapes(&document), [0.0; 3]);
		assert!(document.runtime_state.prop_choices.is_empty());
		assert!(set_unavatar_dial(&mut document, "Hair", f32::NAN).is_err());
	}

	#[test]
	fn an_older_export_says_which_dials_need_a_new_export() {
		let mut document = painted();
		let animator = &mut document.unavatar.as_mut().unwrap().source["animator"];
		animator.as_object_mut().unwrap().remove("menuDefaults");
		animator["controllers"][0]["layers"][2]["states"][0]
			.as_object_mut()
			.unwrap()
			.remove("timeParameter");
		let props = unavatar_props(&document);
		assert_eq!((props.dials.len(), props.outdated_dials), (1, vec!["Hair".to_string()]));
	}

	#[test]
	fn a_value_that_cannot_be_drawn_is_not_offered() {
		let mut document = painted();
		let materials = &mut document.scene.as_mut().unwrap().materials;
		materials[0].unavatar_material.as_mut().unwrap()["floatParams"]["_UseEmission"] = json!(0.0);
		materials[0].liltoon_like = None;
		materials[0].unavatar_material.as_mut().unwrap()["colorParams"]
			.as_object_mut()
			.unwrap()
			.remove("_Color");
		let props = unavatar_props(&document);
		assert_eq!(props.unsupported, ["Light"]);
		assert!(props.items.iter().all(|p| p.label != "Light"));
	}
}
