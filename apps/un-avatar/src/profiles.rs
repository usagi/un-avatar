//! アバターごとの設定ファイル（`%APPDATA%\UN Avatar\profiles\*.toml`）。
//!
//! 知らない項目・並び・注釈はそのまま残し、変えた所だけを書き換える。
//! 編集中の内容は1人ごとに持つので、別のアバターを見に行っても失われない。

use crate::history::{self, Kept};
use crate::stage::PropChoices;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, TableLike, Value};

/// 部位ごとの揺れの調整。
const SWAY: &[&str] = &["physics", "dynamics", "solver", "overrides"];

/// 揺れの調整を書く表の全部。部位ごと、名前ごと、PhysBone ごと。
const SWAY_TABLES: [&str; 3] = ["overrides", "match_overrides", "group_overrides"];

/// 衣装の ID ごとの、小物の付け外し。
const PROPS: &[&str; 2] = &["wardrobe", "props"];

/// レンダラーが読むモデルの場所。別名が2つあると、レンダラーは起動を断る。
const MODEL_KEYS: [&str; 3] = ["avatar_path", "gltf_path", "model_path"];
/// 以前の窓が書いていた、レンダラーの読まない名前。
const STRAY_MODEL_KEYS: [&str; 2] = ["model", "vrm"];

/// U.N. Motion が別の PC へ送る時の、決まった番号。
const MOTION_PORT: u16 = 47_447;

/// `192.168.1.20` や `my-pc:47447` を、住所と番号に分ける。
pub fn parse_host(text: &str) -> Option<(String, u16)> {
	let (host, port) = match text.trim().split_once(':') {
		Some((host, port)) => (host.trim(), port.trim().parse().ok().filter(|p| *p > 0)?),
		None => (text.trim(), MOTION_PORT),
	};
	// 数字と点だけなら、住所として正しい形の時だけ受け取る。
	let numeric = host.chars().all(|c| c.is_ascii_digit() || c == '.');
	let named = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') && !host.starts_with(['-', '.']);
	let valid = if numeric {
		host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| !ip.is_unspecified())
	} else {
		named
	};
	(valid && !host.is_empty()).then(|| (host.to_string(), port))
}

#[derive(Clone, Debug)]
pub struct AvatarProfile {
	pub id: String,
	pub path: PathBuf,
	doc: DocumentMut,
	/// ファイルに書かれている中身。まだ書いていなければ空。
	saved: String,
	/// 読んだ直後の `doc` の形。改行の種類や BOM は `doc` に残らないので、変更はこちらと比べる。
	clean: String,
	/// 控えを残せなかった理由。保存そのものは止めない。
	pub not_kept: Option<String>,
}

/// 前の状態。
#[derive(Clone, Debug)]
pub struct Past {
	pub kept: Kept,
	text: String,
	clean: String,
}

/// 読めないファイルか、なくなったファイル。
#[derive(Clone, Debug)]
pub struct Lost {
	pub path: PathBuf,
	pub id: String,
	pub name: String,
	pub reason: String,
	/// 読める控えのうち、いちばん新しい物。
	pub past: Option<Past>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SaveError {
	/// 開いた後に、ほかで変えられていた。
	Changed,
	Io(String),
}

impl AvatarProfile {
	pub fn parse(path: PathBuf, text: &str) -> Result<Self, String> {
		let doc: DocumentMut = text
			.trim_start_matches('\u{feff}')
			.parse()
			.map_err(|e: toml_edit::TomlError| e.to_string())?;
		let mut profile = Self {
			id: String::new(),
			path,
			clean: doc.to_string(),
			doc,
			saved: text.to_string(),
			not_kept: None,
		};
		let id = profile.text(&["profile", "id"]).trim().to_string();
		profile.id = if id.is_empty() { slugify(&profile.stem()) } else { id };
		Ok(profile)
	}

	/// 新しいアバター。モデルの名前から作り、まだファイルには書かない。
	pub fn create(dir: &Path, model: &Path, existing: &[Self]) -> Self {
		let name = model.file_stem().and_then(|s| s.to_str()).unwrap_or("Avatar").to_string();
		let id = free_id(&slugify(&name), existing);
		let mut profile = Self {
			path: new_path(dir, &id),
			id: id.clone(),
			doc: TEMPLATE.parse().expect("template is valid"),
			saved: String::new(),
			clean: String::new(),
			not_kept: None,
		};
		profile.set(&["profile", "id"], id.as_str());
		profile.set_name(&name);
		profile.set(&["output", "spout2", "name"], format!("UN Avatar {name}"));
		profile.set_model(&model.to_string_lossy());
		profile
	}

	pub fn duplicate(&self, dir: &Path, name: &str, existing: &[Self]) -> Self {
		let id = free_id(&format!("{}-copy", self.id), existing);
		let mut copy = self.clone();
		copy.path = new_path(dir, &id);
		(copy.saved, copy.clean) = (String::new(), String::new());
		copy.set(&["profile", "id"], id.as_str());
		copy.set_name(name);
		// 同じ名前で送ると、OBS の側で見分けられない。
		copy.set(&["output", "spout2", "name"], format!("UN Avatar {name}"));
		copy.id = id;
		copy
	}

	fn stem(&self) -> String {
		self.path
			.file_stem()
			.and_then(|s| s.to_str())
			.map(strip_timestamp_prefix)
			.unwrap_or("avatar")
			.to_string()
	}

	pub fn get(&self, path: &[&str]) -> Option<&Item> {
		let mut item = self.doc.as_item();
		for key in path {
			item = item.as_table_like()?.get(key)?;
		}
		(!item.is_none()).then_some(item)
	}

	pub fn text(&self, path: &[&str]) -> &str {
		self.get(path).and_then(Item::as_str).unwrap_or_default()
	}

	pub fn flag(&self, path: &[&str]) -> Option<bool> {
		self.get(path).and_then(Item::as_bool)
	}

	pub fn number(&self, path: &[&str]) -> Option<f64> {
		self.get(path)
			.and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
	}

	pub fn color(&self, path: &[&str]) -> Option<[f64; 3]> {
		let list = self.get(path)?.as_array()?;
		let part = |i: usize| list.get(i).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)));
		Some([part(0)?, part(1)?, part(2)?])
	}

	/// 値を1つ書く。途中の表がなければ作る。すでにある値の、うしろの注釈は残す。
	pub fn set(&mut self, path: &[&str], value: impl Into<Value>) {
		let Some((last, tables)) = path.split_last() else { return };
		let mut item = self.doc.as_item_mut();
		for key in tables {
			let table = item.as_table_like_mut().expect("parent is a table");
			if !table.get(key).is_some_and(Item::is_table_like) {
				let mut made = Table::new();
				made.set_implicit(true);
				table.insert(key, Item::Table(made));
			}
			item = table.get_mut(key).expect("just inserted");
		}
		let table = item.as_table_like_mut().expect("parent is a table");
		let mut value = value.into();
		if let Some(old) = table.get(last).and_then(Item::as_value) {
			*value.decor_mut() = old.decor().clone();
		}
		table.insert(last, Item::Value(value));
	}

	pub fn remove(&mut self, path: &[&str]) {
		let Some((last, tables)) = path.split_last() else { return };
		let mut item = self.doc.as_item_mut();
		for key in tables {
			let Some(next) = item.as_table_like_mut().and_then(|t| t.get_mut(key)) else {
				return;
			};
			item = next;
		}
		if let Some(table) = item.as_table_like_mut() {
			table.remove(last);
		}
	}

	/// 同じ形の表の並び。2通りの書き方がある。
	pub fn tables(&self, path: &[&str]) -> Vec<&dyn TableLike> {
		match self.get(path) {
			Some(Item::ArrayOfTables(list)) => list.iter().map(|t| t as &dyn TableLike).collect(),
			Some(Item::Value(Value::Array(list))) => list
				.iter()
				.filter_map(Value::as_inline_table)
				.map(|t| t as &dyn TableLike)
				.collect(),
			_ => Vec::new(),
		}
	}

	pub fn edit_tables(&mut self, path: &[&str], change: impl FnOnce(&mut ArrayOfTables)) {
		let mut list = match self.get(path) {
			Some(Item::ArrayOfTables(list)) => list.clone(),
			_ => self
				.tables(path)
				.iter()
				.map(|t| t.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Table>())
				.collect(),
		};
		change(&mut list);
		if list.is_empty() {
			self.remove(path);
			return;
		}
		// 途中の表を作ってから、中身を差し替える。
		if !matches!(self.get(path), Some(Item::ArrayOfTables(_))) {
			self.set(path, toml_edit::Array::new());
		}
		let (last, tables) = path.split_last().expect("a path");
		let mut item = self.doc.as_item_mut();
		for key in tables {
			item = item.as_table_like_mut().and_then(|t| t.get_mut(key)).expect("just made");
		}
		item.as_table_like_mut().expect("a table").insert(last, Item::ArrayOfTables(list));
	}

	fn sway_item(&self, part: &str, key: &str) -> Option<&Item> {
		let mine = |t: &&&dyn TableLike| t.get("category").and_then(Item::as_str) == Some(part);
		// 同じ部位が二度書かれていれば、レンダラーは後の方を使う。
		self.tables(SWAY).iter().rfind(mine)?.get(key)
	}

	pub fn has_sway(&self, part: &str, key: &str) -> bool {
		self.sway_item(part, key).is_some()
	}

	pub fn sway(&self, part: &str, key: &str) -> Option<f64> {
		self.sway_item(part, key)
			.and_then(|v| v.as_float().or_else(|| v.as_integer().map(|n| n as f64)))
	}

	pub fn set_sway(&mut self, part: &str, key: &str, number: Option<f64>) {
		if number.is_none() && !self.has_sway(part, key) {
			return;
		}
		self.edit_tables(SWAY, |list| {
			let mine = |t: &Table| t.get("category").and_then(Item::as_str) == Some(part);
			let at = (0..list.len()).rfind(|i| list.get(*i).is_some_and(mine)).unwrap_or_else(|| {
				let mut made = Table::new();
				made.insert("category", toml_edit::value(part));
				list.push(made);
				list.len() - 1
			});
			let table = list.get_mut(at).expect("just found");
			match number {
				Some(number) => {
					table.insert(key, toml_edit::value(number));
				}
				None => {
					table.remove(key);
				}
			}
			if table.len() < 2 {
				list.remove(at);
			}
		});
	}

	/// どれかの揺れの調整に、挙げた項目が残っているか。
	pub fn has_sway_keys(&self, keys: &[&str]) -> bool {
		SWAY_TABLES.iter().any(|name| {
			self.tables(&["physics", "dynamics", "solver", name])
				.iter()
				.any(|t| keys.iter().any(|key| t.contains_key(key)))
		})
	}

	/// 揺れの調整から、挙げた項目を除く。
	pub fn drop_sway_keys(&mut self, keys: &[&str]) {
		for name in SWAY_TABLES.iter().filter(|_| self.has_sway_keys(keys)).collect::<Vec<_>>() {
			let path = ["physics", "dynamics", "solver", name];
			if self.tables(&path).is_empty() {
				continue;
			}
			self.edit_tables(&path, |list| {
				for table in list.iter_mut() {
					table.retain(|key, _| !keys.contains(&key));
				}
				// 部位の名前だけが残った行は、何も変えない。
				list.retain(|t| t.len() > 1 || !t.contains_key("category"));
			});
		}
	}

	/// その部位を、作者の設定に戻す。
	pub fn clear_sway(&mut self, part: &str) {
		if self.has_sway(part, "category") {
			self.edit_tables(SWAY, |list| list.retain(|t| t.get("category").and_then(Item::as_str) != Some(part)));
		}
	}

	pub fn name(&self) -> String {
		[self.text(&["profile", "display_name"]), self.text(&["title"])]
			.into_iter()
			.map(str::trim)
			.find(|s| !s.is_empty())
			.map_or_else(|| self.stem(), str::to_string)
	}

	pub fn set_name(&mut self, name: &str) {
		self.set(&["title"], name);
		self.set(&["profile", "display_name"], name);
	}

	pub fn favorite(&self) -> bool {
		self.flag(&["profile", "favorite"]).unwrap_or(false)
	}

	pub fn model(&self) -> &str {
		// 二重に書かれている時は、後から足された物が、最後に選んだモデル。
		let named = MODEL_KEYS.iter().rev().chain(&STRAY_MODEL_KEYS);
		named
			.map(|key| self.text(&[key]))
			.find(|v| !v.trim().is_empty())
			.unwrap_or_default()
	}

	pub fn set_model(&mut self, model: &str) {
		let present: Vec<&str> = MODEL_KEYS.into_iter().filter(|key| self.doc.contains_key(key)).collect();
		let keep = present.first().copied().unwrap_or("avatar_path");
		for key in MODEL_KEYS.into_iter().chain(STRAY_MODEL_KEYS).filter(|key| *key != keep) {
			self.doc.remove(key);
		}
		self.set(&[keep], model);
	}

	/// 相対の場所は、設定ファイルのあるフォルダーから見る。
	pub fn model_exists(&self) -> bool {
		let model = Path::new(self.model());
		!self.model().is_empty() && (model.is_file() || self.path.parent().is_some_and(|dir| dir.join(model).is_file()))
	}

	/// 衣装をファイルごと替えられるか。`.unavatar` は、衣装を自分の中に持つ。
	pub fn takes_outfits(&self) -> bool {
		Path::new(self.model())
			.extension()
			.is_some_and(|e| ["vrm", "glb"].iter().any(|known| e.eq_ignore_ascii_case(known)))
	}

	/// 衣装のファイルの並び。先頭は、最初に選んだモデル。足した衣装がなければ空。
	pub fn outfits(&self) -> Vec<Outfit> {
		if !self.takes_outfits() || self.tables(OUTFITS).is_empty() {
			return Vec::new();
		}
		let text = |t: &dyn TableLike, key: &str| t.get(key).and_then(Item::as_str).unwrap_or_default().to_string();
		let named = |name: String, path: &str| if name.is_empty() { file_stem(path) } else { name };
		let first = Outfit {
			id: OUTFIT_BASE.into(),
			name: named(self.text(BASE_NAME).to_string(), self.model()),
			path: self.model().into(),
		};
		let more = self.tables(OUTFITS).into_iter().map(|t| {
			let path = text(t, "path");
			Outfit {
				id: text(t, "id"),
				name: named(text(t, "name"), &path),
				path,
			}
		});
		std::iter::once(first).chain(more).collect()
	}

	/// 衣装のファイルを足す。もうある物は数えない。
	pub fn add_outfits(&mut self, files: &[PathBuf]) {
		for file in files.iter().filter_map(|f| f.to_str()) {
			let known = self.outfits();
			if file == self.model() || known.iter().any(|o| o.path == file) {
				continue;
			}
			// 外してまた足した時に、覚えた姿やキーが戻るよう、ID はファイルの名前から作る。
			let stem = format!("vrm:{}", file_stem(file));
			let free = |id: &String| known.iter().all(|o| o.id != *id);
			let id = std::iter::once(stem.clone())
				.chain((2..).map(|n| format!("{stem}-{n}")))
				.find(free)
				.expect("endless");
			let mut made = Table::new();
			made.insert("id", toml_edit::value(id));
			made.insert("name", toml_edit::value(file_stem(file)));
			made.insert("path", toml_edit::value(file));
			self.edit_tables(OUTFITS, |list| list.push(made));
		}
	}

	pub fn name_outfit(&mut self, index: usize, name: &str) {
		match index.checked_sub(1) {
			None => self.set(BASE_NAME, name),
			Some(at) => self.edit_tables(OUTFITS, |list| {
				if let Some(outfit) = list.get_mut(at) {
					outfit.insert("name", toml_edit::value(name));
				}
			}),
		}
	}

	/// 足した衣装を外す。ファイルは残る。次に着る姿やキーに選ばれていれば、それも戻す。
	pub fn drop_outfit(&mut self, index: usize) {
		let Some(gone) = index.checked_sub(1).and_then(|_| self.outfits().get(index).cloned()) else {
			return;
		};
		self.edit_tables(OUTFITS, |list| {
			list.remove(index - 1);
		});
		if self.text(&["wardrobe_set"]) == gone.id {
			self.remove(&["wardrobe_set"]);
		}
		crate::keys::forget_outfit(self, &gone.id);
	}

	/// 足したポーズやダンス。
	pub fn motions(&self) -> Vec<MotionFile> {
		let text = |t: &dyn TableLike, key: &str| t.get(key).and_then(Item::as_str).unwrap_or_default().to_string();
		let read = |t: &dyn TableLike| MotionFile {
			id: text(t, "id"),
			path: text(t, "path"),
			repeat: t.get("loop").and_then(Item::as_bool).unwrap_or(false),
		};
		self.tables(MOTIONS).into_iter().map(read).collect()
	}

	/// ポーズやダンスのファイルを足す。もうある物は数えない。
	pub fn add_motions(&mut self, files: &[PathBuf]) {
		for file in files.iter().filter_map(|f| f.to_str()) {
			let known = self.motions();
			if known.iter().any(|m| m.path == file) {
				continue;
			}
			let stem = format!("vrma:{}", file_stem(file));
			let free = |id: &String| known.iter().all(|m| m.id != *id);
			let id = std::iter::once(stem.clone())
				.chain((2..).map(|n| format!("{stem}-{n}")))
				.find(free)
				.expect("endless");
			let mut made = Table::new();
			made.insert("id", toml_edit::value(id));
			made.insert("path", toml_edit::value(file));
			made.insert("loop", toml_edit::value(false));
			self.edit_tables(MOTIONS, |list| list.push(made));
		}
	}

	pub fn repeat_motion(&mut self, index: usize) {
		let Some(now) = self.motions().get(index).map(|m| m.repeat) else {
			return;
		};
		self.edit_tables(MOTIONS, |list| {
			if let Some(motion) = list.get_mut(index) {
				motion.insert("loop", toml_edit::value(!now));
			}
		});
	}

	/// 足した動きを外す。ファイルは残る。
	pub fn drop_motion(&mut self, index: usize) {
		let Some(gone) = self.motions().get(index).cloned() else { return };
		self.edit_tables(MOTIONS, |list| {
			list.remove(index);
		});
		crate::keys::forget_motion(self, &gone.id);
	}

	pub fn vmc(&self) -> bool {
		let old = ["vmc_address", "vmc_port"].iter().any(|key| self.doc.contains_key(key));
		self.flag(&["motion", "vmc_udp", "enabled"]).unwrap_or(old)
	}

	pub fn vmc_address(&self) -> String {
		for path in [&["motion", "vmc_udp", "address"][..], &["vmc_address"]] {
			if !self.text(path).is_empty() {
				return self.text(path).to_string();
			}
		}
		let port = self
			.number(&["motion", "vmc_udp", "port"])
			.or_else(|| self.number(&["vmc_port"]))
			.unwrap_or(39539.);
		format!("0.0.0.0:{port:.0}")
	}

	pub fn unmotion(&self) -> bool {
		self.flag(&["motion", "unmotion_zenoh", "enabled"]).unwrap_or(false)
	}

	fn subscription(&self) -> Option<&dyn toml_edit::TableLike> {
		match self.get(&["motion", "unmotion_zenoh", "subscriptions"])? {
			Item::ArrayOfTables(list) => list.get(0).map(|t| t as &dyn toml_edit::TableLike),
			Item::Value(Value::Array(list)) => list.get(0)?.as_inline_table().map(|t| t as &dyn toml_edit::TableLike),
			_ => None,
		}
	}

	/// U.N. Motion から受け取る動きの名前。
	pub fn unmotion_key(&self) -> String {
		let listed = self.subscription().and_then(|t| t.get("id")).and_then(Item::as_str);
		let single = self.text(&["motion", "unmotion_zenoh", "key"]);
		listed
			.or((!single.is_empty()).then_some(single))
			.unwrap_or("un-motion/frame")
			.to_string()
	}

	fn subscription_mut(&mut self) -> Option<&mut dyn TableLike> {
		match self.doc.get_mut("motion")?.get_mut("unmotion_zenoh")?.get_mut("subscriptions")? {
			Item::ArrayOfTables(list) => list.get_mut(0).map(|t| t as _),
			Item::Value(Value::Array(list)) => list.get_mut(0).and_then(Value::as_inline_table_mut).map(|t| t as _),
			_ => None,
		}
	}

	pub fn set_unmotion_key(&mut self, key: &str) {
		match self.subscription_mut() {
			Some(table) => {
				table.insert("id", toml_edit::value(key));
			}
			None => self.set(&["motion", "unmotion_zenoh", "key"], key),
		}
	}

	/// 別の PC の U.N. Motion から受け取る時の、住所と番号。空なら、この PC の中から受け取る。
	pub fn motion_host(&self) -> String {
		let address = self.configured_motion_host();
		if un_avatar_zenoh::peers::local_endpoint(&address) {
			String::new()
		} else {
			address
		}
	}

	fn configured_motion_host(&self) -> String {
		let Some(t) = self.subscription() else {
			return self.text(&["motion", "unmotion_zenoh", "connect"]).to_string();
		};
		let host = t.get("host").and_then(Item::as_str).unwrap_or_default().trim();
		if host.is_empty() || !t.get("lan_enabled").and_then(Item::as_bool).unwrap_or(false) {
			return String::new();
		}
		format!("{host}:{}", t.get("port").and_then(Item::as_integer).unwrap_or(MOTION_PORT.into()))
	}

	pub fn set_motion_host(&mut self, to: Option<(&str, u16)>) {
		match (self.subscription_mut(), to) {
			(Some(table), None) => {
				table.insert("lan_enabled", toml_edit::value(false));
			}
			(Some(table), Some((host, port))) => {
				table.insert("lan_enabled", toml_edit::value(true));
				table.insert("host", toml_edit::value(host));
				table.insert("port", toml_edit::value(i64::from(port)));
			}
			(None, None) => self.remove(&["motion", "unmotion_zenoh", "connect"]),
			(None, Some((host, port))) => self.set(&["motion", "unmotion_zenoh", "connect"], format!("{host}:{port}")),
		}
	}

	/// 表を JSON にして返す。動いているレンダラーへそのまま渡すために使う。
	pub fn json(&self, path: &[&str]) -> serde_json::Value {
		let Ok(value) = self.doc.to_string().parse::<toml::Table>().map(toml::Value::Table) else {
			return serde_json::Value::Null;
		};
		let found = path.iter().try_fold(&value, |v, key| v.get(key));
		found.and_then(|v| serde_json::to_value(v).ok()).unwrap_or(serde_json::Value::Null)
	}

	/// 保存されている値のままでは、レンダラーが起動できないか、モデルを見つけられない。
	fn repair(&mut self) {
		for path in [&["aa"][..], &["render_quality", "aa"]] {
			if matches!(self.text(path), "msaa2x" | "msaa4x" | "msaa8x") {
				self.set(path, "msaa");
			}
		}
		let names = MODEL_KEYS.into_iter().filter(|key| self.doc.contains_key(key)).count();
		let stray = STRAY_MODEL_KEYS.iter().any(|key| self.doc.contains_key(key));
		if names > 1 || (stray && !self.model().is_empty()) {
			let model = self.model().to_string();
			self.set_model(&model);
		}
		// 上の `aa` は旧い書き方で、両方あると食い違う。
		if self.get(&["render_quality", "aa"]).is_some() {
			self.doc.remove("aa");
		}
	}

	pub fn dirty(&self) -> bool {
		self.saved.is_empty() || self.doc.to_string() != self.clean
	}

	/// 書き込む。`overwrite` でなければ、ほかで変えられたファイルには触れない。
	pub fn save(&mut self, overwrite: bool) -> Result<(), SaveError> {
		self.repair();
		if !self.dirty() {
			return Ok(());
		}
		let on_disk = match fs::read_to_string(&self.path) {
			Ok(text) => text,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
			Err(e) => return Err(SaveError::Io(e.to_string())),
		};
		if on_disk != self.saved && !overwrite {
			return Err(SaveError::Changed);
		}
		let clean = self.doc.to_string();
		// 元の改行の種類を保つ。
		let text = if self.saved.contains("\r\n") {
			clean.replace("\r\n", "\n").replace('\n', "\r\n")
		} else {
			clean.clone()
		};
		self.not_kept = history::keep(&self.path).err().map(|e| e.to_string());
		atomic_write(&self.path, &text).map_err(SaveError::Io)?;
		(self.saved, self.clean) = (text, clean);
		Ok(())
	}

	/// ファイルの中身に戻す。
	pub fn reload(&mut self) -> Result<(), String> {
		let text = fs::read_to_string(&self.path).map_err(|e| e.to_string())?;
		*self = Self::parse(self.path.clone(), &text)?;
		Ok(())
	}

	/// 前の状態を新しい順に。いまファイルにある中身と同じ物は除く。
	pub fn past(&self) -> Vec<Past> {
		past(&self.path).filter(|p| p.clean != self.clean).collect()
	}

	/// 前の状態を開く。まだ書き込まないので、保存も、取りやめもできる。
	pub fn open_past(&mut self, past: &Past) -> Result<(), String> {
		self.doc = Self::parse(self.path.clone(), &past.text)?.doc;
		Ok(())
	}

	pub fn shows(&self, past: &Past) -> bool {
		self.doc.to_string() == past.clean
	}

	/// 編集中の内容はそのまま、`change` の分だけを先に書き込む。
	pub fn save_only(&mut self, change: impl Fn(&mut Self)) -> Result<(), SaveError> {
		if !self.saved.is_empty() {
			let mut alone = Self::parse(self.path.clone(), &self.saved).map_err(SaveError::Io)?;
			change(&mut alone);
			alone.save(false)?;
			(self.saved, self.clean) = (alone.saved, alone.clean);
		}
		change(self);
		Ok(())
	}

	/// 次に呼んだ時の姿。衣装の ID と、衣装ごとの小物。
	pub fn costume(&self) -> (&str, PropChoices) {
		(
			self.text(&["wardrobe_set"]),
			serde_json::from_value(self.json(PROPS)).unwrap_or_default(),
		)
	}

	pub fn set_costume(&mut self, outfit: &str, props: &PropChoices) {
		if outfit.is_empty() {
			self.remove(&["wardrobe_set"])
		} else {
			self.set(&["wardrobe_set"], outfit)
		}
		self.remove(PROPS);
		for (outfit, choices) in props {
			for (name, value) in choices {
				let [a, b] = PROPS;
				self.set(&[a, b, outfit, name], f64::from(*value));
			}
		}
	}

	pub fn saved_bytes(&self) -> &[u8] {
		self.saved.as_bytes()
	}

	/// 次に呼ぶまで効かない項目の、いまの値。舞台に出た時の物と比べる。
	pub fn needs_recall_key(&self) -> String {
		let parts = [
			&["render_quality"][..],
			&["physics", "contacts"],
			&["window", "width"],
			&["window", "height"],
			&["window", "transparent"],
			&["transparent"],
			&["wardrobe_set"],
		];
		let values = parts
			.iter()
			.map(|path| self.get(path).map(|v| v.to_string().trim().to_string()).unwrap_or_default());
		let outfits = self.outfits().into_iter().flat_map(|o| [o.id, o.path]);
		std::iter::once(self.model().to_string())
			.chain(values)
			.chain(outfits)
			.collect::<Vec<_>>()
			.join("\u{1}")
	}
}

/// 1着が1つのファイルになっている衣装。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outfit {
	pub id: String,
	pub name: String,
	pub path: String,
}

/// ポーズやダンスのファイル。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MotionFile {
	pub id: String,
	pub path: String,
	pub repeat: bool,
}

impl MotionFile {
	pub fn name(&self) -> String {
		file_stem(&self.path)
	}
}

const MOTIONS: &[&str] = &["motion", "clips"];
const OUTFITS: &[&str] = &["wardrobe", "models"];
const BASE_NAME: &[&str] = &["wardrobe", "base_name"];
/// 最初に選んだモデルの衣装 ID。レンダラーと決めてある。
const OUTFIT_BASE: &str = "base";

fn file_stem(path: &str) -> String {
	Path::new(path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

const TEMPLATE: &str = r#"title = "Avatar"
background_color = [0.0, 0.0, 0.0]

[profile]
id = "avatar"
display_name = "Avatar"

[window]
width = 1280
height = 720
transparent = false
decorations = true

[render_quality]
aa = "msaa"
render_backend = "dx12"

[motion.unmotion_zenoh]
enabled = true

[output.spout2]
enabled = true
name = "UN Avatar"
"#;

pub fn free_id(base: &str, existing: &[AvatarProfile]) -> String {
	let base = if base.is_empty() { "avatar" } else { base };
	let taken = |id: &str| existing.iter().any(|p| p.id == id);
	if !taken(base) {
		return base.to_string();
	}
	(2..)
		.map(|n| format!("{base}-{n}"))
		.find(|id| !taken(id))
		.expect("some number is free")
}

fn new_path(dir: &Path, id: &str) -> PathBuf {
	let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
	dir.join(format!("{now}-{id}.toml"))
}

pub fn atomic_write(path: &Path, contents: &str) -> Result<(), String> {
	history::write_whole(path, contents.as_bytes()).map_err(|e| format!("write {}: {e}", path.display()))
}

/// 読める控えを新しい順に。
fn past(path: &Path) -> impl Iterator<Item = Past> {
	history::list(path).into_iter().filter_map(|kept| {
		let text = kept.text().ok()?;
		let clean = AvatarProfile::parse(kept.file.clone(), &text).ok()?.clean;
		Some(Past { kept, text, clean })
	})
}

impl Lost {
	fn new(path: PathBuf, reason: String) -> Self {
		let past = past(&path).next();
		let read = past.as_ref().and_then(|p| AvatarProfile::parse(path.clone(), &p.text).ok());
		let stem = strip_timestamp_prefix(path.file_stem().and_then(|s| s.to_str()).unwrap_or_default()).to_string();
		let (id, name) = read.map_or((String::new(), stem), |p| (p.id.clone(), p.name()));
		Self {
			path,
			id,
			name,
			reason,
			past,
		}
	}

	/// 控えから書き直す。読めないファイルは、先に別の名前で取っておく。
	pub fn bring_back(&self) -> Result<AvatarProfile, String> {
		let past = self.past.as_ref().ok_or("no earlier copy")?;
		if self.path.exists() {
			history::set_aside(&self.path).map_err(|e| e.to_string())?;
		}
		atomic_write(&self.path, &past.text)?;
		AvatarProfile::parse(self.path.clone(), &past.text)
	}
}

/// 控えだけが残っていて、ファイルがなくなっているアバター。
pub fn missing(dir: &Path) -> Vec<Lost> {
	let kept = fs::read_dir(dir.join("history"))
		.into_iter()
		.flatten()
		.flatten()
		.map(|e| dir.join(e.file_name()));
	kept.filter(|path| !path.exists())
		.map(|path| Lost::new(path, "the file is gone".into()))
		.filter(|lost| lost.past.is_some())
		.collect()
}

pub use un_avatar_core::config_dir;

pub fn profiles_dir() -> PathBuf {
	config_dir().join("profiles")
}

/// 読めたアバターと、読めなかったファイルの理由。
pub fn load_all_profiles(dir: &Path) -> (Vec<AvatarProfile>, Vec<Lost>) {
	let (mut found, mut broken) = (Vec::<AvatarProfile>::new(), Vec::new());
	for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
		let path = entry.path();
		if !path
			.extension()
			.and_then(|e| e.to_str())
			.is_some_and(|e| e.eq_ignore_ascii_case("toml"))
		{
			continue;
		}
		// 手で取った控え（`foo.before-….toml`）は一覧に出さない。
		if path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().contains(".before-") {
			continue;
		}
		let read = fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|text| {
			// 書いている途中で電源が落ちると、空のファイルが残ることがある。
			if text.trim().is_empty() {
				Err("the file is empty".into())
			} else {
				AvatarProfile::parse(path.clone(), &text)
			}
		});
		match read {
			Ok(mut profile) => {
				// ほかの窓や手で直した中身も、読めた時に控えておく。
				profile.not_kept = history::keep(&path).err().map(|e| e.to_string());
				found.push(profile);
			}
			Err(e) => broken.push(Lost::new(path, e)),
		}
	}
	found.sort_by(|a, b| a.path.cmp(&b.path));
	// 手で写したファイルは、番号も同じになる。そのままでは、片方への操作がもう片方に届く。
	for i in 0..found.len() {
		if found[i].id.is_empty() || found[..i].iter().any(|p| p.id == found[i].id) {
			found[i].id = free_id(&found[i].id, &found);
		}
	}
	found.sort_by_key(|p| (!p.favorite(), p.name().to_lowercase()));
	(found, broken)
}

fn strip_timestamp_prefix(stem: &str) -> &str {
	let digits = stem.bytes().take_while(u8::is_ascii_digit).count();
	let rest = &stem[digits..];
	match digits {
		10 | 13 => rest.strip_prefix('-').unwrap_or(stem),
		8 => rest
			.split_once("Z-")
			.filter(|(time, _)| time.len() == 7 && time.starts_with('T'))
			.map_or(stem, |(_, name)| name),
		_ => stem,
	}
}

fn slugify(raw: &str) -> String {
	let s: String = raw
		.trim()
		.to_ascii_lowercase()
		.chars()
		.map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
		.collect();
	s.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
mod tests {
	use super::*;

	const OLD: &str = "# 配信用\ntitle = \"リン\"\navatar_path = 'D:\\a\\rin.vrm' # ここ\naa = \"msaa4x\"\n\n[render_quality]\naa = \"msaa8x\"\n\n[diagnostics]\nfuture_flag = \"keep-me\"\n\n[motion.unmotion_zenoh]\nenabled = true\nsubscriptions = [{ id = \"un-motion/a\", lan_enabled = true, port = 1 }]\n";

	fn old() -> AvatarProfile {
		AvatarProfile::parse(PathBuf::from("20260101T000000Z-rin.toml"), OLD).unwrap()
	}

	#[test]
	fn an_edit_changes_only_what_was_touched() {
		let mut p = old();
		assert_eq!((p.id.as_str(), p.model(), p.dirty()), ("rin", r"D:\a\rin.vrm", false));
		p.set_unmotion_key("un-motion/b");
		p.set(&["environment", "color", "exposure"], 0.5);
		let text = p.doc.to_string();
		for kept in [
			"# 配信用",
			"# ここ",
			"future_flag = \"keep-me\"",
			"lan_enabled = true",
			"id = \"un-motion/b\"",
		] {
			assert!(text.contains(kept), "{kept}\n{text}");
		}
		assert!(p.dirty());
		p.set_unmotion_key("un-motion/a");
		p.remove(&["environment", "color", "exposure"]);
		p.remove(&["environment"]);
		assert!(!p.dirty(), "{}", p.doc);
	}

	#[test]
	fn another_pc_is_kept_where_the_renderer_reads_it() {
		let mut p = old();
		// 以前の設定は、住所がないまま LAN だけを入れていることがある。
		assert_eq!(p.motion_host(), "");
		p.set_motion_host(Some(("192.168.1.20", 47447)));
		assert_eq!(
			(p.motion_host().as_str(), p.unmotion_key().as_str()),
			("192.168.1.20:47447", "un-motion/a")
		);
		p.set_motion_host(None);
		assert_eq!(p.motion_host(), "");
		let mut p = AvatarProfile::parse(PathBuf::from("a.toml"), "title = \"a\"\n").unwrap();
		p.set_motion_host(Some(("127.0.0.1", 47447)));
		assert!(p.motion_host().is_empty());
		assert_eq!(p.configured_motion_host(), "127.0.0.1:47447");
		p.set_motion_host(Some(("studio-pc", 5000)));
		assert_eq!(
			(p.motion_host().as_str(), p.text(&["motion", "unmotion_zenoh", "connect"])),
			("studio-pc:5000", "studio-pc:5000")
		);
		p.set_motion_host(None);
		assert!(p.get(&["motion", "unmotion_zenoh", "connect"]).is_none());
	}

	#[test]
	fn only_addresses_that_can_be_reached_are_accepted() {
		let ok = |text: &str| parse_host(text).map(|(host, port)| format!("{host}:{port}"));
		assert_eq!(ok(" 192.168.1.20 ").as_deref(), Some("192.168.1.20:47447"));
		assert_eq!(ok("studio-pc.local:5000").as_deref(), Some("studio-pc.local:5000"));
		for bad in [
			"",
			"192.168.1",
			"192.168.1.300",
			"0.0.0.0",
			"a:0",
			"a:b",
			"a:1:2",
			"tcp/1.2.3.4",
			"ここ",
			"-a",
		] {
			assert_eq!(ok(bad), None, "{bad}");
		}
	}

	#[test]
	fn windows_line_ends_are_not_a_change_and_are_kept() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("a.toml");
		let text = "\u{feff}title = \"a\"\r\n# 注釈\r\n[window]\r\nwidth = 1\r\n";
		fs::write(&path, text).unwrap();
		let mut p = AvatarProfile::parse(path.clone(), text).unwrap();
		assert!(!p.dirty());
		p.set_name("b");
		p.save(false).unwrap();
		assert!(!p.dirty());
		let saved = fs::read_to_string(&path).unwrap();
		assert_eq!(saved.matches('\n').count(), saved.matches("\r\n").count());
		assert!(saved.contains("# 注釈"));
	}

	/// 以前の窓は、レンダラーの受け付けない名前と、2つ目のモデルの場所を書いていた。
	#[test]
	fn files_the_renderer_refuses_are_repaired() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("a.toml");
		let text = format!("model_path = \"new.vrm\"\n{OLD}");
		fs::write(&path, &text).unwrap();
		let mut p = AvatarProfile::parse(path.clone(), &text).unwrap();
		assert_eq!(p.model(), "new.vrm");
		p.save(false).unwrap();
		let saved: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
		assert_eq!(saved["avatar_path"].as_str(), Some("new.vrm"));
		assert!(!saved.contains_key("model_path") && !saved.contains_key("aa"));
		assert_eq!(saved["render_quality"]["aa"].as_str(), Some("msaa"));
	}

	#[test]
	fn a_change_made_elsewhere_is_not_overwritten() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("a.toml");
		fs::write(&path, "title = \"a\"\n").unwrap();
		let mut p = AvatarProfile::parse(path.clone(), "title = \"a\"\n").unwrap();
		p.set_name("b");
		fs::write(&path, "title = \"other\"\n").unwrap();
		assert_eq!(p.save(false), Err(SaveError::Changed));
		assert_eq!(fs::read_to_string(&path).unwrap(), "title = \"other\"\n");
		p.save(true).unwrap();
		assert!(!p.dirty() && fs::read_to_string(&path).unwrap().contains("\"b\""));
	}

	#[test]
	fn new_and_copied_avatars_get_their_own_names() {
		let dir = Path::new("p");
		let first = AvatarProfile::create(dir, Path::new("x/ミズキ v2.vrm"), &[]);
		assert_eq!((first.name().as_str(), first.id.as_str()), ("ミズキ v2", "v2"));
		assert!(first.dirty() && first.unmotion());
		let copy = first.duplicate(dir, "別の衣装", std::slice::from_ref(&first));
		assert_ne!(copy.id, first.id);
		assert_ne!(copy.text(&["output", "spout2", "name"]), first.text(&["output", "spout2", "name"]));
		assert_eq!(copy.model(), first.model());
	}

	#[test]
	fn broken_files_are_reported_not_hidden() {
		let dir = tempfile::tempdir().unwrap();
		fs::write(dir.path().join("ok.toml"), "title = \"a\"").unwrap();
		fs::write(dir.path().join("bad.toml"), "title = ").unwrap();
		fs::write(dir.path().join("ok.before-x.toml"), "title = \"old\"").unwrap();
		let (found, broken) = load_all_profiles(dir.path());
		assert_eq!((found.len(), broken.len()), (1, 1));
	}

	#[test]
	fn old_time_prefixes_are_not_part_of_the_name() {
		for (stem, name) in [
			("20260101T000000Z-rin", "rin"),
			("1798185585-rin", "rin"),
			("1798185585310-rin-2", "rin-2"),
			("rin", "rin"),
			("2026", "2026"),
		] {
			assert_eq!(strip_timestamp_prefix(stem), name);
		}
	}

	#[test]
	fn outfits_of_a_vrm_are_added_named_and_dropped() {
		let mut p = AvatarProfile::parse(PathBuf::from("a.toml"), "avatar_path = 'C:/a/Rin.vrm'\n").unwrap();
		assert!(p.outfits().is_empty());
		let before = p.needs_recall_key();
		p.add_outfits(&["C:/a/Rin.vrm", "C:/a/Yukata.vrm", "C:/b/Yukata.vrm", "C:/a/Yukata.vrm"].map(PathBuf::from));
		let seen = |p: &AvatarProfile| p.outfits().into_iter().map(|o| (o.id, o.name)).collect::<Vec<_>>();
		let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
		assert_eq!(
			seen(&p),
			[pair("base", "Rin"), pair("vrm:Yukata", "Yukata"), pair("vrm:Yukata-2", "Yukata")]
		);
		let added = p.needs_recall_key();
		assert_ne!(before, added);
		p.name_outfit(0, "普段着");
		p.name_outfit(2, "水着");
		assert_eq!((seen(&p)[0].1.as_str(), seen(&p)[2].1.as_str()), ("普段着", "水着"));
		// 名前は窓だけの物なので、呼び直しは要らない。
		assert_eq!(p.needs_recall_key(), added);
		p.set(&["wardrobe_set"], "vrm:Yukata");
		let by = crate::keys::Trigger::Key("F7".into());
		crate::keys::assign(&mut p, &crate::keys::Target::Outfit("vrm:Yukata".into()), &by);
		p.drop_outfit(1);
		assert_eq!(seen(&p).len(), 2);
		assert!(p.costume().0.is_empty() && crate::keys::all(&p).is_empty());
		p.drop_outfit(1);
		assert!(p.outfits().is_empty());
		p.add_outfits(&[PathBuf::from("C:/a/Yukata.vrm")]);
		p.set_model("C:/a/Rin.unavatar");
		assert!(p.outfits().is_empty());
	}

	#[test]
	fn motions_are_added_repeated_and_dropped_with_their_keys() {
		let mut p = AvatarProfile::parse(
			PathBuf::from("a.toml"),
			"avatar_path = 'C:/a/Rin.vrm'\n[motion.unmotion_zenoh]\nenabled = true\n",
		)
		.unwrap();
		let recall = p.needs_recall_key();
		p.add_motions(&["C:/a/dance.vrma", "C:/b/dance.vrma", "C:/a/dance.vrma"].map(PathBuf::from));
		assert_eq!(
			p.motions().iter().map(|m| (m.id.as_str(), m.repeat)).collect::<Vec<_>>(),
			[("vrma:dance", false), ("vrma:dance-2", false)]
		);
		p.repeat_motion(1);
		assert!(p.motions()[1].repeat && p.motions()[1].name() == "dance" && p.unmotion());
		let sent = p.json(&["motion", "clips"]);
		assert_eq!(
			(sent[1]["id"].as_str(), sent[1]["loop"].as_bool()),
			(Some("vrma:dance-2"), Some(true))
		);
		crate::keys::assign(
			&mut p,
			&crate::keys::Target::Motion("vrma:dance".into()),
			&crate::keys::Trigger::Key("F7".into()),
		);
		p.drop_motion(0);
		assert!(p.motions().len() == 1 && crate::keys::all(&p).is_empty());
		p.drop_motion(0);
		// すぐ効くので、呼び直しは要らない。
		assert!(p.motions().is_empty() && p.needs_recall_key() == recall);
	}

	#[test]
	fn keeping_a_costume_leaves_other_unsaved_edits_unsaved() {
		let dir = std::env::temp_dir().join(format!("una-costume-{}", std::process::id()));
		fs::create_dir_all(&dir).unwrap();
		let path = dir.join("a.toml");
		let text = "title = \"A\" # name\navatar_path = \"a.unavatar\"\n\n[wardrobe.transition]\nbillboard_anchor = \"head\"\n";
		fs::write(&path, text).unwrap();
		let mut p = AvatarProfile::parse(path.clone(), text).unwrap();
		p.set_name("B");
		let props = PropChoices::from([(
			"Field Drape".to_string(),
			[("HeadAcce".to_string(), 2.), ("part:B/Hat".to_string(), 0.)].into(),
		)]);
		p.save_only(|p| p.set_costume("Field Drape", &props)).unwrap();
		let written = AvatarProfile::parse(path.clone(), &fs::read_to_string(&path).unwrap()).unwrap();
		assert_eq!((written.name().as_str(), written.costume()), ("A", ("Field Drape", props.clone())));
		assert_eq!(written.text(&["wardrobe", "transition", "billboard_anchor"]), "head");
		assert!(p.dirty() && p.name() == "B" && p.costume() == ("Field Drape", props));
		p.save(false).unwrap();
		p.save_only(|p| p.set_costume("", &PropChoices::new())).unwrap();
		assert!(!p.dirty() && p.costume() == ("", PropChoices::new()));
		assert!(!fs::read_to_string(&path).unwrap().contains("props"));
		fs::remove_dir_all(&dir).unwrap();
	}
}
