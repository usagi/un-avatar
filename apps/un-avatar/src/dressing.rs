//! もらった `.unitypackage` から、着せる物を選ぶ間の状態。

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::dresser::Job;
use un_avatar_io_unity::contents::{Contents, Item};
use un_avatar_io_unity::dress::{MODELED, Set};
use un_avatar_io_unity::pace::Pace;
use un_avatar_io_unity::plan::{Kind, Part, Piece, Place, Plan, Shrink};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Busy {
	Reading,
	Planning,
	/// 置き場所を選んでいる。
	Asking,
	Making,
}

/// 衣装1着の着せ方。最初は、おすすめの通り。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pick {
	/// この衣装の時に脱がせる物の場所。
	pub hide: BTreeSet<String>,
	/// 元に戻す体の形。メッシュの場所と名前。
	pub reset: BTreeSet<(String, String)>,
	/// どの衣装の時も身に着ける。帽子や髪など。
	pub always: bool,
}

/// いくつかの衣装から部品を選んだ姿。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Mix {
	pub name: String,
	/// 使う衣装の GUID。
	pub worn: BTreeSet<String>,
	/// 着ない部品。衣装の GUID と、その中の場所。
	pub off: BTreeSet<(String, String)>,
	/// おすすめから変えた所だけ。脱がせる物の場所と、脱がせるか。
	pub hide: BTreeMap<String, bool>,
	/// 同じく、体の形。メッシュの場所、名前、元に戻すか。
	pub reset: Vec<(String, String, bool)>,
}

/// 作ったファイルの、着せ方の控え。後から衣装を足したり外したりする時に使う。
/// フォルダーの名前が入るので、`.unavatar` には入れず、この PC にだけ置く。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recipe {
	pub fbx_materials: bool,
	pub files: Vec<PathBuf>,
	pub avatar: String,
	pub worn: Vec<String>,
	pub picks: HashMap<String, Pick>,
	pub mixes: Vec<Mix>,
}

/// 作ったファイルごとの控え。
pub type Recipes = BTreeMap<PathBuf, Recipe>;

pub fn load_recipes(path: &Path) -> Result<Recipes, String> {
	match std::fs::read(path) {
		Ok(bytes) => serde_json::from_slice(&bytes).or_else(|e| {
			// 次に着せた時に上書きするので、読めない物は先に取っておく。
			crate::history::set_aside(path).map_err(|e| format!("{}: {e}", path.display()))?;
			let kept = crate::history::list(path)
				.iter()
				.find_map(|k| serde_json::from_str(&k.text().ok()?).ok());
			kept.ok_or_else(|| format!("{}: {e}", path.display()))
		}),
		Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Recipes::new()),
		Err(e) => Err(format!("{}: {e}", path.display())),
	}
}

/// 右側に見せている物。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
	/// アバターと衣装を選ぶ。
	#[default]
	Choose,
	/// 1着の着せ方。`worn` の中の順番。
	Outfit(usize),
	/// 混ぜ着。`mixes` の中の順番。
	Mix(usize),
}

/// 部品を選ぶ欄の並び。上から下へ。
pub const PLACES: [Place; 5] = [Place::Head, Place::Top, Place::Bottom, Place::Hands, Place::Feet];

/// 頼んだ仕事の進み具合。次を頼んだり、画面を離れたりすると、前の仕事は止まる。
#[derive(Default)]
struct Work(Arc<Pace>);

impl Drop for Work {
	fn drop(&mut self) {
		self.0.stop();
	}
}

#[derive(Default)]
pub struct Dressing {
	pub removed_mix: Option<(usize, Mix)>,
	pub fbx_materials: bool,
	pub files: Vec<PathBuf>,
	/// 最後に読み終えたファイル。読むのをやめた時は、ここへ戻る。
	read: Option<Vec<PathBuf>>,
	work: Work,
	pub busy: Option<Busy>,
	pub contents: Contents,
	/// `contents.avatars` の中の順番。
	pub avatar: usize,
	/// 着せる衣装の GUID。選んだ順。
	pub worn: Vec<String>,
	pub plan: Option<Plan>,
	pub picks: HashMap<String, Pick>,
	pub mixes: Vec<Mix>,
	pub view: View,
	/// 前に作ったファイルを直している。
	pub target: Option<PathBuf>,
	/// 直し始めた時に、もうあった混ぜ着の名前。
	known: BTreeSet<String>,
	/// 控えにあったアバター。読み終えたら、これを選ぶ。
	wanted: Option<String>,
	/// ほかのアバター向けらしい物も並べる。
	pub others: bool,
	/// うまくいかなかった。理由は記録にある。
	pub failed: bool,
	turn: u64,
}

impl Dressing {
	/// 画面の見本。
	pub fn sample() -> Self {
		let item = |name: &str, folder: &str, file: &str| Item {
			guid: format!("{folder}/{name}"),
			name: name.into(),
			folder: folder.into(),
			file: file.into(),
		};
		let avatars = ["Rin", "Rin_Quest"]
			.map(|n| item(n, "Shop/Rin/Prefab", "Rin_v1.2.unitypackage"))
			.into();
		let colors = ["Black", "White", "Navy", "Red", "Mint"];
		let mut outfits: Vec<_> = colors
			.iter()
			.map(|c| item(c, "Atelier/Ribbon Dress/Rin", "RibbonDress_Rin.zip"))
			.collect();
		outfits.extend(["Beret", "Boston Bag"].map(|n| item(n, "Atelier/Small Things/Rin", "RibbonDress_Rin.zip")));
		outfits.extend(colors.iter().map(|c| item(c, "Atelier/Ribbon Dress/Mochi", "RibbonDress_Rin.zip")));
		let part = |name: &str, kind| Part {
			path: name.into(),
			name: name.into(),
			kind,
		};
		let parts = vec![
			part("Blouse", Kind::Clothes),
			part("Skirt", Kind::Clothes),
			part("Socks", Kind::Clothes),
			part("Hair Pin", Kind::Clothes),
			part("Underwear", Kind::Underwear),
			part("Hair", Kind::Hair),
			part("Body", Kind::Body),
		];
		let shrinks = vec![Shrink {
			path: "Body".into(),
			name: "Socks_Shrink".into(),
			value: 100.,
		}];
		let mut out = Self {
			files: ["Rin_v1.2.unitypackage", "RibbonDress_Rin.zip"].map(PathBuf::from).into(),
			contents: Contents { avatars, outfits },
			..Self::default()
		};
		out.worn = [0, 1, 5].map(|i: usize| out.contents.outfits[i].guid.clone()).into();
		let dress = Set {
			hide: ["Blouse", "Skirt", "Socks"].map(String::from).into(),
			shapes: vec![("Body".into(), "Socks_Shrink".into(), 0.)],
			..Set::default()
		};
		let piece = |name: &str, place| Piece {
			path: name.into(),
			name: name.into(),
			places: vec![place],
		};
		let pieces = |hat: &str| {
			vec![
				piece(hat, Place::Head),
				piece("Bodice", Place::Top),
				piece("Sleeves", Place::Top),
				piece("Frill Skirt", Place::Bottom),
				piece("Lace Gloves", Place::Hands),
				piece("Boots", Place::Feet),
			]
		};
		let (black, white) = (out.worn[0].clone(), out.worn[1].clone());
		let off = [
			(&black, "Boots"),
			(&black, "Ribbon"),
			(&white, "Bodice"),
			(&white, "Sleeves"),
			(&white, "Frill Skirt"),
			(&white, "Lace Gloves"),
		];
		let off = off.map(|(guid, path)| (guid.clone(), path.to_string())).into();
		out.mixes = vec![Mix {
			name: "黒に白い靴".into(),
			worn: [black, white].into(),
			off,
			..Mix::default()
		}];
		let pieces = vec![pieces("Ribbon"), pieces("Ribbon"), vec![piece("Beret", Place::Head)]];
		let sets = vec![Set::default(), dress.clone(), dress.clone(), Set::default(), dress];
		out.planned(Plan {
			parts,
			shrinks,
			pieces,
			sets,
			strangers: Vec::new(),
			missing: 0,
		});
		out
	}

	/// 前に作ったファイルを、控えの通りに開く。
	pub fn reopen(recipe: &Recipe, target: &Path) -> Self {
		let Recipe {
			fbx_materials,
			files,
			avatar,
			worn,
			picks,
			mixes,
		} = recipe.clone();
		let known = mixes.iter().map(|m| m.name.clone()).collect();
		Self {
			fbx_materials,
			files,
			worn,
			picks,
			mixes,
			known,
			wanted: Some(avatar),
			target: Some(target.to_path_buf()),
			..Self::default()
		}
	}

	pub fn recipe(&self) -> Recipe {
		Recipe {
			files: self.files.clone(),
			avatar: self.avatar().map(|a| a.guid.clone()).unwrap_or_default(),
			worn: self.worn.clone(),
			picks: self.picks.clone(),
			mixes: self.mixes.clone(),
			fbx_materials: self.fbx_materials,
		}
	}

	/// 動かしたか消したかで、もう無いファイル。
	pub fn lost(&self) -> impl Iterator<Item = &PathBuf> {
		self.files.iter().filter(|f| self.target.is_some() && !f.exists())
	}

	pub fn avatar(&self) -> Option<&Item> {
		self.contents.avatars.get(self.avatar)
	}

	pub fn outfit(&self, guid: &str) -> Option<&Item> {
		self.contents.outfits.iter().find(|o| o.guid == guid)
	}

	fn ask(&mut self, busy: Busy, job: Job) -> (u64, Job) {
		self.turn += 1;
		self.work = Work::default();
		(self.busy, self.failed) = (Some(busy), false);
		(self.turn, job)
	}

	/// いま待っている頼みの返事か。
	pub fn expects(&self, turn: u64) -> bool {
		self.busy.is_some() && self.turn == turn
	}

	pub fn pace(&self) -> Arc<Pace> {
		self.work.0.clone()
	}

	/// 見せる進み具合。0 から 1。
	pub fn progress(&self) -> Option<f32> {
		match self.busy? {
			Busy::Reading | Busy::Making => Some(self.work.0.at()),
			Busy::Planning => Some((self.work.0.at() / MODELED).min(1.)),
			Busy::Asking => None,
		}
	}

	/// 止まるのを待っている。
	pub fn stopping(&self) -> bool {
		self.busy.is_some() && self.work.0.stopped()
	}

	/// 頼んだ仕事を止める。止まったという返事は、後から届く。画面ごと閉じる時は `false`。
	pub fn stop(&mut self) -> bool {
		let stays = match self.busy {
			Some(Busy::Reading) => self.read.is_some(),
			Some(Busy::Making) => true,
			_ => false,
		};
		if stays {
			self.work.0.stop();
		}
		stays
	}

	/// 仕事が途中で止まった。読んでいたなら、読む前のファイルに戻す。
	pub fn stopped(&mut self) -> Option<(u64, Job)> {
		if self.busy.take() != Some(Busy::Reading) {
			return None;
		}
		self.files = self.read.clone()?;
		if self.plan.is_none() { self.think() } else { None }
	}

	pub fn read(&mut self) -> (u64, Job) {
		self.removed_mix = None;
		let lost: Vec<_> = self.lost().cloned().collect();
		let files = self.files.iter().filter(|f| !lost.contains(f)).cloned().collect();
		self.ask(Busy::Reading, Job::Open(files))
	}

	/// 読み終えた。選んであった物は、まだあれば残す。
	pub fn opened(&mut self, contents: Contents) -> Option<(u64, Job)> {
		let before = self.wanted.take().or_else(|| self.avatar().map(|a| a.guid.clone()));
		self.contents = contents;
		self.read = Some(self.files.clone());
		let found = self.contents.avatars.iter().position(|a| Some(&a.guid) == before.as_ref());
		if found.is_none() && before.is_some() && !self.contents.avatars.is_empty() {
			self.picks.clear();
		}
		self.avatar = found.unwrap_or(0);
		// アバターのファイルがまだない間は、選んだ物を忘れない。
		if self.contents.avatars.is_empty() {
			self.wanted = before;
		} else {
			let contents = &self.contents;
			self.worn.retain(|w| contents.outfits.iter().any(|o| o.guid == *w));
			self.tidy();
		}
		(self.busy, self.view) = (None, View::Choose);
		self.think()
	}

	/// 脱がせる物を考えてもらう。
	pub fn think(&mut self) -> Option<(u64, Job)> {
		self.plan = None;
		self.rethink()
	}

	/// 混ぜ着を変えた。終わるまでは、前に考えた物を見せておく。
	fn rethink(&mut self) -> Option<(u64, Job)> {
		let avatar = self.avatar()?.guid.clone();
		let (outfits, mixes) = (self.worn.clone(), self.mixes.iter().map(|m| self.mixed(m)).collect());
		Some(self.ask(Busy::Planning, Job::Plan { avatar, outfits, mixes }))
	}

	/// 外した衣装を、混ぜ着からも外す。
	fn tidy(&mut self) {
		self.removed_mix = None;
		let worn = &self.worn;
		for mix in &mut self.mixes {
			mix.worn.retain(|g| worn.contains(g));
			mix.off.retain(|(g, _)| worn.contains(g));
		}
		self.mixes.retain(|m| !m.worn.is_empty());
	}

	fn at(&self, guid: &str) -> Option<usize> {
		self.worn.iter().position(|w| w == guid)
	}

	fn mixed(&self, mix: &Mix) -> Set {
		let off = mix
			.off
			.iter()
			.filter_map(|(guid, path)| Some((self.at(guid)?, path.clone())))
			.collect();
		Set {
			name: mix.name.clone(),
			outfits: (0..self.worn.len()).filter(|i| mix.worn.contains(&self.worn[*i])).collect(),
			off,
			..Set::default()
		}
	}

	pub fn planned(&mut self, plan: Plan) {
		for (guid, set) in self.worn.iter().zip(&plan.sets[1..]) {
			self.picks.entry(guid.clone()).or_insert_with(|| Pick {
				hide: set.hide.iter().cloned().collect(),
				reset: set
					.shapes
					.iter()
					.filter(|s| s.2 == 0.)
					.map(|(path, name, _)| (path.clone(), name.clone()))
					.collect(),
				// 何も脱がせない物は、服ではなく小物。
				always: set.hide.is_empty(),
			});
		}
		(self.plan, self.busy) = (Some(plan), None);
	}

	pub fn choose_avatar(&mut self, index: usize) -> Option<(u64, Job)> {
		if index == self.avatar || index >= self.contents.avatars.len() {
			return None;
		}
		self.removed_mix = None;
		self.avatar = index;
		// 脱がせる物は、アバターごとに違う。
		self.picks.clear();
		self.think()
	}

	pub fn wear(&mut self, index: usize) -> Option<(u64, Job)> {
		let guid = self.contents.outfits.get(index)?.guid.clone();
		match self.worn.iter().position(|w| *w == guid) {
			Some(at) => {
				self.worn.remove(at);
				self.picks.remove(&guid);
				self.tidy();
			}
			None => self.worn.push(guid),
		}
		self.view = View::Choose;
		self.think()
	}

	/// 見ている衣装の着せ方。
	pub fn pick(&self) -> Option<&Pick> {
		let View::Outfit(i) = self.view else { return None };
		self.picks.get(self.worn.get(i)?)
	}

	pub fn pick_mut(&mut self) -> Option<&mut Pick> {
		let View::Outfit(i) = self.view else { return None };
		self.picks.get_mut(self.worn.get(i)?)
	}

	/// 見ている混ぜ着。
	pub fn mix(&self) -> Option<&Mix> {
		let View::Mix(i) = self.view else { return None };
		self.mixes.get(i)
	}

	pub fn mix_mut(&mut self) -> Option<&mut Mix> {
		let View::Mix(i) = self.view else { return None };
		self.mixes.get_mut(i)
	}

	/// 混ぜ着を作る。初めは、1着目と小物を着ている。
	pub fn new_mix(&mut self, name: impl Fn(usize) -> String) -> Option<(u64, Job)> {
		let always = |g: &&String| self.picks.get(*g).is_some_and(|p| p.always);
		let first = self.worn.iter().find(|g| !always(g));
		let worn: BTreeSet<_> = self.worn.iter().filter(always).chain(first).cloned().collect();
		if worn.is_empty() {
			return None;
		}
		let name = (1..).map(name).find(|n| self.mixes.iter().all(|m| m.name != *n))?;
		self.removed_mix = None;
		self.mixes.push(Mix {
			name,
			worn,
			..Mix::default()
		});
		self.view = View::Mix(self.mixes.len() - 1);
		self.rethink()
	}

	pub fn restore_mix(&mut self) -> Option<(u64, Job)> {
		let (i, mix) = self.removed_mix.take()?;
		let i = i.min(self.mixes.len());
		self.mixes.insert(i, mix);
		self.view = View::Mix(i);
		self.rethink()
	}
	pub fn drop_mix(&mut self) -> Option<(u64, Job)> {
		let View::Mix(i) = self.view else { return None };
		self.view = View::Choose;
		if i >= self.mixes.len() {
			return None;
		}
		self.removed_mix = Some((i, self.mixes.remove(i)));
		if let Some(plan) = &mut self.plan
			&& 1 + self.worn.len() + i < plan.sets.len()
		{
			plan.sets.remove(1 + self.worn.len() + i);
		}
		self.rethink()
	}

	/// 衣装が持つ部品。上から下の順。見せるための物ではない部品は除く。
	pub fn pieces(&self, outfit: usize) -> Vec<&Piece> {
		let all = self.plan.as_ref().and_then(|p| p.pieces.get(outfit));
		let mut all: Vec<_> = all.into_iter().flatten().filter(|p| !p.name.starts_with("IgnoreMe")).collect();
		all.sort_by_key(|p| {
			p.places
				.first()
				.map_or(PLACES.len(), |place| PLACES.iter().position(|q| q == place).unwrap_or(0))
		});
		all
	}

	/// `place` にある部品の場所。
	fn pieces_at(&self, outfit: usize, place: Place) -> Vec<String> {
		self.pieces(outfit)
			.into_iter()
			.filter(|p| p.places.first() == Some(&place))
			.map(|p| p.path.clone())
			.collect()
	}

	/// 混ぜ着で使う衣装のうち、`place` に部品がある物と、それを着ているか。
	pub fn at_place(&self, mix: &Mix, place: Place) -> Vec<(usize, bool)> {
		let of = |i: usize| {
			let list = self.pieces_at(i, place);
			let on = list.iter().any(|p| !mix.off.contains(&(self.worn[i].clone(), p.clone())));
			(!list.is_empty()).then_some((i, on))
		};
		(0..self.worn.len())
			.filter(|i| mix.worn.contains(&self.worn[*i]))
			.filter_map(of)
			.collect()
	}

	/// 混ぜ着に衣装を足す、または外す。足す時は、もう何か着ている所には重ねない。
	pub fn mix_wear(&mut self, outfit: usize) -> Option<(u64, Job)> {
		let (guid, mix) = (self.worn.get(outfit)?.clone(), self.mix()?);
		if mix.worn.contains(&guid) {
			// 何も着ない姿は、元の服と同じになる。
			if mix.worn.len() == 1 {
				return None;
			}
			let mix = self.mix_mut()?;
			mix.worn.remove(&guid);
			mix.off.retain(|(g, _)| *g != guid);
			return self.rethink();
		}
		let taken = PLACES.into_iter().filter(|p| self.at_place(mix, *p).iter().any(|(_, on)| *on));
		let off: Vec<_> = taken.flat_map(|p| self.pieces_at(outfit, p)).collect();
		let mix = self.mix_mut()?;
		mix.off.extend(off.into_iter().map(|p| (guid.clone(), p)));
		mix.worn.insert(guid);
		self.rethink()
	}

	/// `place` を、この衣装の物にする。もう着ていれば、そこを空ける。
	pub fn mix_place(&mut self, place: Place, outfit: usize) -> Option<(u64, Job)> {
		let now = self.at_place(self.mix()?, place);
		let on = now.iter().any(|(i, on)| *i == outfit && !*on);
		let change: Vec<_> = now
			.iter()
			.map(|(i, _)| (self.worn[*i].clone(), self.pieces_at(*i, place), on && *i == outfit))
			.collect();
		let mix = self.mix_mut()?;
		for (guid, path, on) in change
			.into_iter()
			.flat_map(|(g, list, on)| list.into_iter().map(move |p| (g.clone(), p, on)))
		{
			if on {
				mix.off.remove(&(guid, path))
			} else {
				mix.off.insert((guid, path))
			};
		}
		self.rethink()
	}

	pub fn mix_piece(&mut self, outfit: usize, piece: usize) -> Option<(u64, Job)> {
		let key = (self.worn.get(outfit)?.clone(), self.pieces(outfit).get(piece)?.path.clone());
		let mix = self.mix_mut()?;
		if !mix.off.remove(&key) {
			mix.off.insert(key);
		}
		self.rethink()
	}

	/// 混ぜ着の着せ方。おすすめに、変えた所を重ねる。
	pub fn mix_pick(&self, index: usize) -> Option<Pick> {
		let (mix, set) = (self.mixes.get(index)?, self.plan.as_ref()?.sets.get(1 + self.worn.len() + index)?);
		let mut hide: BTreeSet<_> = set.hide.iter().cloned().collect();
		for (path, on) in &mix.hide {
			if *on {
				hide.insert(path.clone())
			} else {
				hide.remove(path)
			};
		}
		let mut reset: BTreeSet<_> = set
			.shapes
			.iter()
			.filter(|s| s.2 == 0.)
			.map(|(path, name, _)| (path.clone(), name.clone()))
			.collect();
		for (path, name, on) in &mix.reset {
			let key = (path.clone(), name.clone());
			if *on {
				reset.insert(key)
			} else {
				reset.remove(&key)
			};
		}
		Some(Pick {
			hide,
			reset,
			always: false,
		})
	}

	/// 脱がせる物を変える。
	pub fn turn_hide(&mut self, path: String) {
		if let View::Mix(i) = self.view {
			let Some(on) = self.mix_pick(i).map(|p| !p.hide.contains(&path)) else {
				return;
			};
			self.mixes[i].hide.insert(path, on);
		} else if let Some(pick) = self.pick_mut()
			&& !pick.hide.remove(&path)
		{
			pick.hide.insert(path);
		}
	}

	/// 体の形を、元に戻すか変える。
	pub fn turn_reset(&mut self, shape: (String, String)) {
		if let View::Mix(i) = self.view {
			let Some(on) = self.mix_pick(i).map(|p| !p.reset.contains(&shape)) else {
				return;
			};
			let list = &mut self.mixes[i].reset;
			list.retain(|(path, name, _)| (path, name) != (&shape.0, &shape.1));
			list.push((shape.0, shape.1, on));
		} else if let Some(pick) = self.pick_mut()
			&& !pick.reset.remove(&shape)
		{
			pick.reset.insert(shape);
		}
	}

	/// 脱がせるかを選べる物。服、下着、髪、体の順。
	pub fn parts(&self) -> Vec<&Part> {
		let order = |k: Kind| {
			[Kind::Clothes, Kind::Underwear, Kind::Hair, Kind::Body]
				.iter()
				.position(|o| *o == k)
		};
		let mut parts: Vec<_> = self.plan.iter().flat_map(|p| &p.parts).collect();
		parts.sort_by_key(|p| order(p.kind));
		parts
	}

	/// 元の服に合わせて変えてある、体の形。
	pub fn shrinks(&self) -> Vec<&Shrink> {
		self.plan.iter().flat_map(|p| &p.shrinks).filter(|s| s.value != 0.).collect()
	}

	/// 衣装のまとまり。見出しと、`contents.outfits` の中の順番。もう一方は、ほかのアバター向けらしい物。
	pub fn groups(&self) -> [Vec<(String, Vec<usize>)>; 2] {
		let mut out: [Vec<(String, Vec<usize>)>; 2] = Default::default();
		let Some(avatar) = self.avatar() else { return out };
		for (i, item) in self.contents.outfits.iter().enumerate() {
			// アバター自身に付いてくる物は、名前が合うのが当たり前なので、後ろに回す。
			let own = item.file == avatar.file;
			let side = &mut out[usize::from(own || !self.contents.fits(item, avatar))];
			let head = item.group();
			match side.iter_mut().find(|(h, _)| *h == head) {
				Some((_, list)) => list.push(i),
				None => side.push((head, vec![i])),
			}
		}
		if out[0].is_empty() {
			out.swap(0, 1);
		}
		out
	}

	/// 作る衣装の一覧。元の服、それから選んだ1着ずつ。小物は、どれにも付ける。
	fn sets(&self) -> Vec<Set> {
		let always = |i: &usize| self.picks.get(&self.worn[*i]).is_some_and(|p| p.always);
		let (kept, own): (Vec<_>, Vec<_>) = (0..self.worn.len()).partition(always);
		// A suggested pose accompanies the planned resets, never a manually changed fit.
		let fitted = |index: usize, reset: BTreeSet<(String, String)>| {
			let plan = self.plan.as_ref().and_then(|p| p.sets.get(index));
			let mut shapes = Vec::new();
			if let Some(set) = plan {
				for (path, key, value) in &set.shapes {
					if *value > 0.
						&& set
							.shapes
							.iter()
							.filter(|s| &s.0 == path && s.2 == 0.)
							.all(|s| reset.contains(&(path.clone(), s.1.clone())))
					{
						shapes.push((path.clone(), key.clone(), *value));
					}
				}
			}
			shapes.extend(reset.into_iter().map(|(path, name)| (path, name, 0.)));
			shapes
		};
		let set = |name: String, extra: Option<usize>| {
			let mut outfits: Vec<_> = kept.iter().copied().chain(extra).collect();
			outfits.sort_unstable();
			let picks = || outfits.iter().filter_map(|o| self.picks.get(&self.worn[*o]));
			let hide: BTreeSet<_> = picks().flat_map(|p| &p.hide).cloned().collect();
			let reset: BTreeSet<_> = picks().flat_map(|p| &p.reset).cloned().collect();
			Set {
				name,
				hide: hide.into_iter().collect(),
				shapes: fitted(extra.map_or(0, |i| i + 1), reset),
				outfits,
				..Set::default()
			}
		};
		let title = |i: usize| self.outfit(&self.worn[i]).map(Item::title).unwrap_or_default();
		let mut out = vec![set("base".into(), None)];
		// 名前は、着替える時の目印にもなる。
		let apart = |out: &[Set], title: String| {
			let names = std::iter::once(title.clone()).chain((2..).map(|n| format!("{title} ({n})")));
			names.into_iter().find(|n| out.iter().all(|s| s.name != *n)).unwrap_or_default()
		};
		for i in own {
			let name = apart(&out, title(i));
			out.push(set(name, Some(i)));
		}
		for (i, mix) in self.mixes.iter().enumerate() {
			let pick = self.mix_pick(i).unwrap_or_default();
			let still = self
				.plan
				.as_ref()
				.and_then(|p| p.sets.get(1 + self.worn.len() + i))
				.map(|s| s.still.clone());
			let shapes = fitted(1 + self.worn.len() + i, pick.reset);
			let name = apart(&out, mix.name.clone());
			out.push(Set {
				name,
				hide: pick.hide.into_iter().collect(),
				shapes,
				still: still.unwrap_or_default(),
				..self.mixed(mix)
			});
		}
		out
	}

	/// 作ったら着て現れる衣装。新しい混ぜ着、`now`、1着目の順に選ぶ。
	pub fn first_look(&self, now: &str) -> Option<String> {
		let sets = self.sets();
		let new = self.mixes.iter().rposition(|m| !self.known.contains(&m.name));
		let new = new.map(|i| sets.len() - self.mixes.len() + i);
		let same = || sets.iter().skip(1).position(|s| s.id() == now).map(|i| i + 1);
		sets.get(new.or_else(same).unwrap_or(1)).map(Set::id)
	}

	/// アバターの GUID と、ファイルに使う名前。作れる時だけ。
	fn ready(&self) -> Option<(String, String)> {
		if self.busy.is_some() || self.plan.is_none() {
			return None;
		}
		let item = self.avatar()?;
		let clean = |c: char| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c };
		Some((item.guid.clone(), item.name.chars().map(clean).collect()))
	}

	/// 着せた姿を Unity へ渡す。元の姿は、もう Unity にある。
	pub fn hand(&mut self) -> Option<(u64, Job)> {
		let (avatar, name) = self.ready()?;
		let sets = self.sets().split_off(1);
		if sets.is_empty() {
			return None;
		}
		let outfits = self.worn.clone();
		Some(self.ask(
			Busy::Asking,
			Job::Hand {
				avatar,
				outfits,
				sets,
				name,
			},
		))
	}

	pub fn make(&mut self) -> Option<(u64, Job)> {
		let (avatar, name) = self.ready()?;
		let (outfits, sets) = (self.worn.clone(), self.sets());
		let to = self.target.clone();
		Some(self.ask(
			if to.is_some() { Busy::Making } else { Busy::Asking },
			Job::Make {
				fbx_materials: self.fbx_materials,
				avatar,
				outfits,
				sets,
				name,
				to,
			},
		))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn item(name: &str, folder: &str, file: &str) -> Item {
		Item {
			guid: name.into(),
			name: name.into(),
			folder: folder.into(),
			file: file.into(),
		}
	}

	fn plan(hides: &[&[&str]]) -> Plan {
		let set = |hide: &[&str]| Set {
			hide: hide.iter().map(|h| h.to_string()).collect(),
			..Set::default()
		};
		let sets = std::iter::once(Set::default()).chain(hides.iter().map(|h| set(h))).collect();
		Plan {
			parts: Vec::new(),
			shrinks: Vec::new(),
			pieces: Vec::new(),
			sets,
			strangers: Vec::new(),
			missing: 0,
		}
	}

	#[test]
	fn stopping_goes_back_to_what_was_read_before() {
		let mut d = Dressing {
			files: vec!["a.zip".into()],
			..Default::default()
		};
		d.read();
		assert!(!d.stop(), "nothing to go back to");
		let contents = || Contents {
			avatars: vec![item("Mizuki", "I/mizuki", "m")],
			outfits: Vec::new(),
		};
		d.opened(contents()).unwrap();
		d.planned(plan(&[]));
		let old = d.pace();
		d.files.push("b.zip".into());
		let (turn, _) = d.read();
		assert!(old.stopped() && !d.pace().stopped() && d.progress() == Some(0.));
		assert!(d.stop() && d.stopping() && d.expects(turn));
		assert!(d.stopped().is_none(), "the plan is still good");
		assert_eq!((d.files.len(), d.busy, d.plan.is_some()), (1, None, true));
		// 考えている途中で足したなら、もう一度考える。
		d.think();
		d.files.push("b.zip".into());
		d.read();
		d.stop();
		assert!(matches!(d.stopped(), Some((_, Job::Plan { .. }))) && d.files.len() == 1);
		d.planned(plan(&[]));
		d.target = Some("a.unavatar".into());
		d.make().unwrap();
		assert!(d.stop() && d.stopped().is_none() && d.busy.is_none() && d.make().is_some());
		let last = d.pace();
		drop(d);
		assert!(last.stopped());
	}

	#[test]
	fn small_things_go_with_every_outfit() {
		let mut d = Dressing::default();
		let outfits = vec![
			item("Dress", "S/A/Mizuki", "a"),
			item("Hat", "S/B/Mizuki", "b"),
			item("Suit", "S/C/Rurune", "c"),
		];
		let (turn, _) = d
			.opened(Contents {
				avatars: vec![item("Mizuki", "I/mizuki", "m")],
				outfits,
			})
			.unwrap();
		assert!(d.expects(turn) && d.make().is_none());
		assert_eq!(d.groups().map(|g| g.len()), [2, 1]);
		for i in 0..3 {
			d.wear(i);
		}
		// 後から頼んだ分の返事だけを使う。
		assert!(!d.expects(turn));
		d.planned(plan(&[&["Maid"], &[], &["Maid", "Socks"]]));
		let sets = d.sets();
		let seen: Vec<_> = sets.iter().map(|s| (s.outfits.as_slice(), s.hide.len())).collect();
		assert_eq!(seen, [(&[1][..], 0), (&[0, 1][..], 1), (&[1, 2][..], 2)]);
		assert_eq!(sets[1].name, "A Dress");
		assert_eq!(d.first_look("").as_deref(), Some("dress:A Dress"));
		assert_eq!(d.first_look("dress:C Suit").as_deref(), Some("dress:C Suit"));
	}

	fn worn(d: &Dressing, place: Place) -> Vec<(usize, bool)> {
		d.at_place(d.mix().unwrap(), place)
	}

	#[test]
	fn pose_suggestions_survive_single_and_mixed_dressing() {
		let mut d = Dressing::sample();
		let mut plan = d.plan.take().unwrap();
		d.picks.clear();
		let pose = ("Body".to_owned(), "Pose".to_owned(), 100.);
		for i in [1, 4] {
			plan.sets[i].shapes.push(pose.clone());
		}
		d.planned(plan);
		assert!(d.sets()[1].shapes.contains(&pose));
		assert!(d.sets().last().unwrap().shapes.contains(&pose));
		d.picks.get_mut(&d.worn[0]).unwrap().reset.clear();
		assert!(!d.sets()[1].shapes.contains(&pose));
	}

	#[test]
	fn shoes_can_come_from_another_outfit() {
		let mut d = Dressing::sample();
		let black = d.outfit(&d.worn[0]).unwrap().title();
		d.mixes.clear();
		let plan = d.plan.clone().unwrap();
		d.new_mix(|n| format!("Mix {n}")).unwrap();
		// 1着目と、いつも身に着ける小物。
		assert_eq!(d.mix().unwrap().worn.len(), 2);
		d.mix_wear(1).unwrap();
		assert!(d.busy.is_some() && d.make().is_none());
		// 足した衣装は、空いている所にだけ着る。
		assert_eq!(worn(&d, Place::Feet), [(0, true), (1, false)]);
		d.mix_place(Place::Feet, 1).unwrap();
		assert_eq!(worn(&d, Place::Feet), [(0, false), (1, true)]);
		assert_eq!(worn(&d, Place::Top), [(0, true), (1, false)]);
		d.planned(plan);
		// おすすめから変えた所は、選び直しても残る。
		d.turn_hide("Hair Pin".into());
		d.turn_hide("Socks".into());
		let set = d.sets().pop().unwrap();
		assert_eq!((set.name.as_str(), &set.outfits[..]), ("Mix 1", &[0, 1, 2][..]));
		assert_eq!(set.hide, ["Blouse", "Hair Pin", "Skirt"]);
		assert!(set.off.contains(&(0, "Boots".into())) && !set.off.contains(&(1, "Boots".into())));
		assert_eq!(d.first_look("").as_deref(), Some("dress:Mix 1"));
		// 衣装と同じ名前でも、別の姿として残る。
		d.mix_mut().unwrap().name = black.clone();
		assert_eq!(d.sets().pop().unwrap().name, format!("{black} (2)"));
	}

	#[test]
	fn a_finished_file_can_be_opened_again() {
		let mut d = Dressing::sample();
		d.turn_hide("none".into());
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("dressing.json");
		assert!(load_recipes(&path).unwrap().is_empty());
		assert!(!serde_json::from_str::<Recipe>(r#"{}"#).unwrap().fbx_materials);
		d.fbx_materials = true;
		let all = Recipes::from([(PathBuf::from("a.unavatar"), d.recipe())]);
		std::fs::write(&path, serde_json::to_string(&all).unwrap()).unwrap();
		assert_eq!(load_recipes(&path).unwrap(), all);
		let mut again = Dressing::reopen(&all[Path::new("a.unavatar")], Path::new("a.unavatar"));
		assert_eq!(again.lost().count(), 2);
		// アバターのファイルが見つからなくても、選んだ物は残る。
		again.opened(Contents::default());
		assert_eq!(again.worn, d.worn);
		again.opened(d.contents.clone()).unwrap();
		assert_eq!(again.recipe(), d.recipe());
		again.planned(d.plan.clone().unwrap());
		assert_eq!(
			again.first_look("dress:Ribbon Dress White").as_deref(),
			Some("dress:Ribbon Dress White")
		);
		assert!(
			matches!(
				again.make(),
				Some((
					_,
					Job::Make {
						fbx_materials: true,
						to: Some(_),
						..
					}
				))
			) && again.busy == Some(Busy::Making)
		);
		assert!(again.hand().is_none());
		again.busy = None;
		let Some((_, Job::Hand { sets, .. })) = again.hand() else {
			panic!("a look to hand over")
		};
		assert!(sets.len() == 3 && sets.iter().all(|s| s.name != "base"));
		// 衣装を外すと、その部品も混ぜ着から消える。
		again.busy = None;
		again.wear(1);
		assert_eq!(again.mixes[0].worn.len(), 1);
	}
}
