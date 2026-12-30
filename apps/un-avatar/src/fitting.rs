//! A local fitting room. Keep trial values, edits and saved per-outfit overrides separate.
mod load;
mod proof;
mod raster;
use crate::picture::Picture;
use crate::state::Action;
use glam::{Vec2, Vec3};
use std::{
	path::{Path, PathBuf},
	sync::mpsc,
	time::{Duration, Instant},
};
use store::Values;
use un_avatar_core::fitting as store;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
	Body,
	Cloth,
	Other,
}
pub struct Shape {
	pub node: usize,
	pub name: String,
	pub label: String,
	pub kind: Kind,
	pub auto: u8,
	delta: Vec<(usize, Vec3)>,
	pub direction: i8,
}
#[derive(Default)]
struct Scene {
	xyz: Vec<Vec3>,
	uv: Vec<Vec2>,
	tris: Vec<([usize; 3], usize)>,
	materials: Vec<Mat>,
	images: Vec<image::RgbaImage>,
	keys: Vec<Shape>,
	height: f32,
	center: f32,
}
struct Mat {
	tex: Option<usize>,
	color: [f32; 4],
	cutoff: f32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Op {
	Back,
	Save,
	Live,
	Proof,
	Orbit(i16),
	Overview,
	Magnify(u8),
	Locate,
	Discard,
	Undo,
	Redo,
	Previous,
	More,
	Reset,
	Front,
	Turn,
	Zoom,
	Pick,
	Test(usize),
	Set(usize, u8),
	Slide(usize),
	Compare,
	Search,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
	Idle,
	Pending(u64),
	Waiting,
	Applied,
	Failed,
}
/// A local crop of the received frame. No renderer camera state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Lens {
	pub level: u8,
	// Horizontal distance from centre in avatar heights, vertical fraction from top.
	pub focus: Vec2,
}

impl Lens {
	fn selected(ed: &Editor) -> Self {
		match ed.point {
			Some(p) => Self {
				level: 2,
				focus: Vec2::new(
					(p.x / ed.scene.height).clamp(-0.14, 0.14),
					(0.5 + (ed.scene.center - p.y) / ed.scene.height).clamp(0., 1.),
				),
			},
			None => Self {
				level: 1,
				focus: Vec2::new(0., 0.5),
			},
		}
	}
	pub fn locate(&mut self, x: f32, y: f32, aspect: f32) {
		self.focus = Vec2::new((x.clamp(0., 1.) - 0.5) * aspect, y.clamp(0., 1.));
		self.level = self.level.max(2);
	}
	pub fn pan(&mut self, dx: f32, dy: f32, aspect: f32) {
		self.level = self.level.max(2);
		let step = 0.1 / f32::from(self.level);
		let margin = 0.5 / f32::from(self.level);
		let edge = (aspect * 0.5 - margin * 760. / 660.).max(0.);
		self.focus.x = (self.focus.x.clamp(-edge, edge) + dx * step).clamp(-edge, edge);
		self.focus.y = (self.focus.y.clamp(margin, 1. - margin) + dy * step).clamp(margin, 1. - margin);
	}
	pub fn crop(self, aspect: f32, view: f32) -> (Vec2, Vec2) {
		let height = (aspect / view).max(1.) / f32::from(self.level.max(1));
		let size = Vec2::new(height * view / aspect, height).min(Vec2::ONE);
		let center = Vec2::new(0.5 + self.focus.x / aspect, self.focus.y);
		((center - size * 0.5).clamp(Vec2::ZERO, Vec2::ONE - size), size)
	}
}

pub struct Room {
	pub actor: u32,
	pub status: Status,
	pub live: bool,
	pub lens: Lens,
	pub proof: proof::Proof,
	path: PathBuf,
	pub title: String,
	pub editor: Option<Editor>,
	pub error: Option<String>,
	pub confirm: bool,
	until: Option<Instant>,
	pending: Option<mpsc::Receiver<Result<Editor, String>>>,
}
impl Room {
	pub fn open(actor: u32, path: PathBuf, id: String, title: String) -> Self {
		let (tx, rx) = mpsc::channel();
		let model = path.clone();
		std::thread::spawn(move || {
			let r = store::root()
				.ok_or_else(|| "Missing settings directory".to_owned())
				.and_then(|root| load::load(&path, id, root));
			let _ = tx.send(r);
		});
		Self {
			actor,
			status: Status::Idle,
			live: false,
			lens: Lens::default(),
			proof: Default::default(),
			path: model,
			title,
			editor: None,
			error: None,
			pending: Some(rx),
			confirm: false,
			until: None,
		}
	}
	pub fn applied(&mut self, ticket: u64, ok: bool, interacting: bool) {
		if self.status != Status::Pending(ticket) {
			return;
		}
		if ok && let Some(ed) = &self.editor {
			self.lens = Lens::selected(ed);
		}
		self.live = ok && !interacting && !self.confirm && self.editor.as_ref().is_some_and(|ed| !ed.dirty() && !ed.typing);
		self.status = if self.live {
			Status::Waiting
		} else if ok {
			Status::Applied
		} else {
			Status::Failed
		};
		self.until = self.live.then(|| Instant::now() + Duration::from_secs(8));
	}
	pub fn received(&mut self) {
		if self.status == Status::Waiting {
			self.status = Status::Applied;
			self.until = None;
		}
	}
	pub fn tick(&mut self, now: Instant) -> bool {
		let previous = self.proof.alternate;
		if self.proof.tick(now) {
			if self.proof.failed
				&& let Some(lens) = previous
			{
				self.lens = lens;
			}
			if self.proof.visible
				&& self.proof.alternate.is_none()
				&& let Some(ed) = &self.editor
			{
				self.proof.alternate = Some(self.lens);
				self.lens = Lens::selected(ed);
				if let Some(point) = ed.point {
					self.lens.focus.x = point.x / ed.scene.height;
				}
				self.lens.level = self.proof.alternate.unwrap().level;
			}
			if self.proof.visible {
				self.lens.focus = self.proof.focus;
			}
			return true;
		}
		if self.until.is_some_and(|deadline| now >= deadline) {
			self.until = None;
			self.status = Status::Failed;
			self.live = false;
			return true;
		}
		if let Some(rx) = &self.pending {
			match rx.try_recv() {
				Ok(Ok(ed)) => self.editor = Some(ed),
				Ok(Err(e)) => self.error = Some(e),
				Err(mpsc::TryRecvError::Empty) => return false,
				Err(_) => self.error = Some("Preview worker stopped".into()),
			}
			self.pending = None;
			return true;
		}
		let Some(e) = &mut self.editor else { return false };
		if let Some(t) = e.deadline
			&& now >= t
		{
			e.deadline = None;
			e.trial = e.light.take();
			e.render();
			return true;
		}
		false
	}
	pub fn waiting(&self) -> bool {
		self.proof.busy() || self.until.is_some() || self.pending.is_some() || self.editor.as_ref().is_some_and(|e| e.deadline.is_some())
	}
	pub fn request(&mut self) -> Option<crate::backend::RendererCommand> {
		use std::sync::atomic::{AtomicU64, Ordering};
		static NEXT: AtomicU64 = AtomicU64::new(1);
		let ed = self.editor.as_ref()?;
		let ticket = NEXT.fetch_add(1, Ordering::Relaxed);
		let model = ed.dir.file_name()?.to_str()?.to_owned();
		self.status = Status::Pending(ticket);
		self.until = Some(Instant::now() + Duration::from_secs(14));
		Some(crate::backend::RendererCommand::RefreshFit {
			model,
			set_id: ed.id.clone(),
			ticket,
		})
	}
	pub fn run(&mut self, op: Op) -> bool {
		if op == Op::Live {
			if self.live {
				if self.proof.visible
					&& let Some(lens) = self.proof.alternate
				{
					self.lens = lens;
				}
				self.proof.leave();
				self.received();
				self.live = false;
			} else if self.status == Status::Applied {
				self.live = true;
				self.status = Status::Waiting;
				self.until = Some(Instant::now() + Duration::from_secs(8));
			}
			return false;
		}
		if self.live && !matches!(op, Op::Back | Op::Discard) {
			match op {
				Op::Proof if self.status == Status::Applied => {
					if let Some(ed) = self.editor.as_ref() {
						let mut target = Lens::selected(ed);
						if let Some(point) = ed.point {
							target.focus.x = point.x / ed.scene.height;
						}
						target.level = self.lens.level;
						if !self.proof.visible && self.proof.alternate.is_none() {
							self.proof.anchor = ed.point;
							self.proof.track = true;
						}
						let previous = self.proof.alternate;
						self.proof.toggle(&self.path, &ed.id, &ed.dir, target);
						if self.proof.alternate.is_none()
							&& let Some(lens) = previous
						{
							self.lens = lens;
						}
						if let Some(other) = self.proof.alternate.as_mut() {
							std::mem::swap(&mut self.lens, other);
						}
					}
				}
				Op::Orbit(delta) if self.proof.visible => {
					let old = self.proof.angle;
					self.proof.angle = if delta == 0 { 0 } else { (old + delta).rem_euclid(360) };
					self.proof.track = true;
				}
				Op::Magnify(level @ (1 | 2 | 4 | 6)) => self.lens.level = level,
				Op::Locate => {
					if let Some(ed) = &self.editor {
						self.proof.angle = 0;
						self.proof.track = true;
						self.lens = Lens::selected(ed);
						if self.proof.visible
							&& let Some(point) = ed.point
						{
							self.lens.focus.x = point.x / ed.scene.height;
						}
					}
				}
				_ => {}
			}
			if op != Op::Proof {
				self.proof.update(self.lens);
			}
			return false;
		}
		if op == Op::Discard {
			return true;
		}
		let Some(e) = self.editor.as_mut() else { return op == Op::Back };
		e.hover(None);
		if op == Op::Back {
			if !e.dirty() {
				return true;
			}
			self.confirm = !self.confirm;
			return false;
		}
		self.confirm = false;
		if op == Op::Save {
			match e.save() {
				Ok(()) => {
					self.until = None;
					self.status = Status::Idle;
					self.error = None
				}
				Err(err) => self.error = Some(err),
			}
		} else {
			e.run(op)
		}
		false
	}
}
pub struct Editor {
	scene: Scene,
	dir: PathBuf,
	id: String,
	record: Values,
	pub list: Vec<usize>,
	pub page: usize,
	pub values: Vec<u8>,
	saved: Vec<u8>,
	undo: Vec<Vec<u8>>,
	redo: Vec<Vec<u8>>,
	pub picture: Picture,
	depth: Vec<f32>,
	pub trial: Option<(usize, u8)>,
	pub light: Option<(usize, u8)>,
	deadline: Option<Instant>,
	angle: f32,
	zoom: f32,
	center: Vec3,
	pub point: Option<Vec3>,
	pub search: unuit_ui::Field,
	pub typing: bool,
	near: Vec<usize>,
	pub comparing: bool,
}
impl Editor {
	fn new(scene: Scene, dir: PathBuf, id: String, record: Values) -> Self {
		let values: Vec<u8> = scene
			.keys
			.iter()
			.map(|k| record.get(&k.node).and_then(|m| m.get(&k.label)).copied().unwrap_or(k.auto))
			.collect();
		let center = Vec3::Y * scene.center;
		let list: Vec<_> = (0..values.len())
			.filter(|&i| values[i] != scene.keys[i].auto || scene.keys[i].auto != 0)
			.collect();
		let mut result = Self {
			scene,
			dir,
			id,
			record,
			near: list.clone(),
			list,
			page: 0,
			saved: values.clone(),
			values,
			undo: vec![],
			redo: vec![],
			picture: Picture {
				canvas: (760, 660),
				size: (760, 660),
				origin: (0, 0),
				rgba: vec![0; 760 * 660 * 4],
			},
			depth: vec![0.; 760 * 660],
			trial: None,
			light: None,
			deadline: None,
			angle: 0.,
			zoom: 1.,
			center,
			point: None,
			search: unuit_ui::Field::new(unuit_ui::Editor::new(String::new()).expect("empty query"), 128),
			typing: false,
			comparing: false,
		};
		result.render();
		result
	}
	pub fn key(&self, i: usize) -> &Shape {
		&self.scene.keys[i]
	}
	pub fn dirty(&self) -> bool {
		self.values != self.saved
	}
	pub fn history(&self) -> (bool, bool) {
		(!self.undo.is_empty(), !self.redo.is_empty())
	}
	fn save(&mut self) -> Result<(), String> {
		std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
		let path = store::file(&self.dir, &self.id);
		if store::read(&self.dir, &self.id).map_err(|e| e.to_string())? != self.record {
			return Err("Changed elsewhere. Reopen before saving.".into());
		}
		let mut values = self.record.clone();
		for (k, &v) in self.scene.keys.iter().zip(&self.values) {
			let map = values.entry(k.node).or_default();
			if v == k.auto {
				map.remove(&k.label);
			} else {
				map.insert(k.label.clone(), v);
			}
		}
		values.retain(|_, m| !m.is_empty());
		let record = store::Record {
			version: 1,
			outfit: self.id.clone(),
			values,
		};
		let json = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())?;
		crate::profiles::atomic_write(&path, &json)?;
		self.record = record.values;
		self.saved.clone_from(&self.values);
		Ok(())
	}
	pub fn hover(&mut self, action: Option<Action>) {
		let desired = match action {
			Some(Action::Fit(Op::Test(i))) => Some((i, if self.values[i] < 50 { 100 } else { 0 })),
			Some(Action::Fit(Op::Set(i, v))) => Some((i, v)),
			_ => None,
		};
		if desired.is_some() {
			self.comparing = false;
		}
		if desired == self.light.or(self.trial) {
			return;
		}
		self.trial = None;
		self.light = desired;
		self.deadline = desired.filter(|&(i, v)| self.values[i] != v).map(|_| {
			Instant::now()
				+ Duration::from_millis(if matches!(action, Some(Action::Fit(Op::Test(_)))) {
					400
				} else {
					180
				})
		});
		self.render()
	}
	pub fn filter(&mut self) {
		let q = self.search.value().to_lowercase();
		self.list = if q.is_empty() {
			self.near.clone()
		} else {
			self.scene
				.keys
				.iter()
				.enumerate()
				.filter(|(_, k)| format!("{} {}", k.name, k.label).to_lowercase().contains(&q))
				.map(|(i, _)| i)
				.collect()
		};
		self.page = 0;
	}
	fn push(&mut self) {
		self.undo.push(self.values.clone());
		if self.undo.len() > 80 {
			self.undo.remove(0);
		}
		self.redo.clear()
	}
	pub fn slide(&mut self, i: usize, v: u8, first: bool) {
		self.comparing = false;
		if first {
			self.push()
		}
		self.values[i] = v;
		self.render()
	}
	fn run(&mut self, op: Op) {
		self.typing = op == Op::Search;
		if matches!(op, Op::Undo | Op::Redo | Op::Reset | Op::Set(..)) {
			self.comparing = false;
		}
		match op {
			Op::Undo => {
				if let Some(v) = self.undo.pop() {
					self.redo.push(std::mem::replace(&mut self.values, v))
				}
			}
			Op::Redo => {
				if let Some(v) = self.redo.pop() {
					self.undo.push(std::mem::replace(&mut self.values, v))
				}
			}
			Op::Set(i, v) => {
				if self.values[i] != v {
					self.push();
					self.values[i] = v
				}
			}
			Op::Reset => {
				self.push();
				for (v, k) in self.values.iter_mut().zip(&self.scene.keys) {
					*v = k.auto
				}
			}
			Op::Previous => {
				self.page = self.page.saturating_sub(3);
				return;
			}
			Op::More => {
				self.page = if self.page + 3 < self.list.len() { self.page + 3 } else { 0 };
				return;
			}
			Op::Zoom => {
				self.zoom = if self.zoom < 1.5 {
					2.25
				} else if self.zoom < 3. {
					4.
				} else {
					1.
				};
				self.center = if self.zoom > 1. {
					self.point.unwrap_or(self.center)
				} else {
					Vec3::Y * self.scene.center
				}
			}
			Op::Front => self.angle = 0.,
			Op::Turn => self.angle += std::f32::consts::FRAC_PI_4,
			Op::Compare => self.comparing = !self.comparing,
			_ => return,
		}
		self.render()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn local_crop_stays_in_frame() {
		let mut lens = Lens::default();
		for aspect in [0.18, 0.6, 1., 2.4] {
			for (x, y) in [(0., 0.), (1., 1.), (0.25, 0.82)] {
				lens.locate(x, y, aspect);
				for level in [1, 2, 4, 6] {
					lens.level = level;
					let (start, size) = lens.crop(aspect, 1.15);
					assert!(start.min_element() >= 0. && (start + size).max_element() <= 1.);
					let point = Vec2::new(x, y);
					assert!((point - start).min_element() >= -0.00001 && (start + size - point).min_element() >= -0.00001);
					if level == 1 {
						assert!(size.abs_diff_eq(Vec2::ONE, 0.00001));
					}
				}
			}
		}
	}
	fn pending() -> Room {
		let mut room = Room {
			actor: 7,
			status: Status::Idle,
			live: false,
			lens: Lens::default(),
			proof: Default::default(),
			path: Default::default(),
			title: String::new(),
			editor: Some(Editor::new(
				Scene {
					height: 1.,
					..Default::default()
				},
				"check/hash".into(),
				"outfit".into(),
				Default::default(),
			)),
			error: None,
			confirm: false,
			until: None,
			pending: None,
		};
		room.request().unwrap();
		room
	}
	#[test]
	fn acknowledgement_needs_a_matching_request_and_then_a_frame() {
		let mut r = pending();
		let Status::Pending(t) = r.status else { panic!() };
		r.applied(t + 1, true, false);
		assert_eq!(r.status, Status::Pending(t));
		r.applied(t, true, false);
		assert!(r.live);
		assert_eq!(r.status, Status::Waiting);
		r.received();
		assert_eq!(r.status, Status::Applied);
		assert!(!r.tick(Instant::now() + Duration::from_secs(12)));
		r.run(Op::Live);
		assert!(!r.live);
	}
	#[test]
	fn failed_or_late_apply_does_not_discard_or_switch_views() {
		let mut r = pending();
		let Status::Pending(t) = r.status else { panic!() };
		r.applied(t, false, false);
		assert_eq!(r.status, Status::Failed);
		r.request();
		let Status::Pending(t) = r.status else { panic!() };
		let deadline = r.until.unwrap();
		assert!(!r.tick(deadline - Duration::from_millis(1)));
		assert!(r.tick(deadline));
		r.applied(t, true, false);
		assert_eq!(r.status, Status::Failed);
		assert!(r.editor.is_some() && !r.live);
		r.request();
		let Status::Pending(t) = r.status else { panic!() };
		r.applied(t, true, true);
		assert!(!r.live);
		r.run(Op::Live);
		assert!(r.live);
		assert!(r.tick(Instant::now() + Duration::from_secs(12)));
		assert!(!r.live);
	}
}
