//! One private renderer per fitting room, reused across edits. Only the child's stdout is accepted as an image.
use super::*;
use std::{
	io::{Read, Write},
	process::{Child, Command, Stdio},
};

struct Job {
	child: Child,
	tx: mpsc::Sender<[f32; 9]>,
	rx: mpsc::Receiver<(Picture, Picture, Vec2)>,
	start: Instant,
}
impl Drop for Job {
	fn drop(&mut self) {
		if self.child.try_wait().ok().flatten().is_none() {
			let _ = self.child.kill();
			let _ = self.child.wait();
		}
	}
}

#[derive(Default)]
pub struct Proof {
	job: Option<Job>,
	image: Option<Picture>,
	pub visible: bool,
	pub tile: Option<Picture>,
	pub angle: i16,
	pub anchor: Option<Vec3>,
	pub track: bool,
	pub focus: Vec2,
	queued: Option<[f32; 9]>,
	pending: bool,
	pub alternate: Option<Lens>,
	pub failed: bool,
}
impl Proof {
	pub fn busy(&self) -> bool {
		self.pending
	}
	pub fn picture(&self) -> Option<&Picture> {
		self.image.as_ref().filter(|_| self.visible)
	}

	pub fn leave(&mut self) {
		if self.busy() {
			self.job = None;
		}
		*self = Self {
			job: self.job.take(),
			..Default::default()
		};
	}
	pub fn toggle(&mut self, path: &Path, outfit: &str, dir: &Path, lens: Lens) {
		if self.busy() {
			*self = Self::default();
			return;
		}
		if self.image.is_some() {
			self.visible = !self.visible;
			return;
		}
		let reload = self.job.is_some();
		if !reload {
			self.open(path, outfit, dir);
		}
		self.request(lens, reload);
	}

	pub fn update(&mut self, lens: Lens) {
		if self.visible {
			self.request(lens, false);
		}
	}
	fn request(&mut self, lens: Lens, reload: bool) {
		let point = self.anchor.unwrap_or_default();
		let req = [
			self.angle as f32,
			lens.focus.x.clamp(-4., 4.),
			lens.focus.y.clamp(0., 1.),
			lens.level.max(1) as f32,
			if reload { 1. } else { 0. },
			if self.track && self.anchor.is_some() { 1. } else { 0. },
			point.x,
			point.y,
			point.z,
		];
		if self.pending {
			self.queued = Some(req);
		} else {
			self.send(req);
		}
	}
	fn send(&mut self, req: [f32; 9]) {
		if let Some(job) = &mut self.job
			&& job.tx.send(req).is_ok()
		{
			job.start = Instant::now();
			self.pending = true;
			self.failed = false;
		} else {
			self.fail();
		}
	}
	fn fail(&mut self) {
		*self = Self {
			failed: true,
			..Default::default()
		};
	}
	fn open(&mut self, path: &Path, outfit: &str, dir: &Path) {
		let Some(model) = dir.file_name() else { return };
		let Some(exe) = crate::backend::find_renderer_exe() else { return };
		#[cfg(test)]
		if std::env::var_os("UNA_FIT_PROOF").is_some() {
			assert_eq!(
				exe.canonicalize().unwrap(),
				PathBuf::from(std::env::var_os("UNA_FIT_PROOF").unwrap()).canonicalize().unwrap()
			);
		}
		let mut cmd = Command::new(exe);
		#[cfg(windows)]
		{
			use std::os::windows::process::CommandExt;
			cmd.creation_flags(0x08000000);
		}
		let Ok(mut child) = cmd
			.arg("--fitting-proof")
			.arg(path)
			.arg(outfit)
			.arg(model)
			.stdin(Stdio::piped())
			.stdout(Stdio::piped())
			.spawn()
		else {
			return;
		};

		let mut pipe = child.stdout.take().expect("piped proof");
		let mut input = child.stdin.take().expect("proof controls");
		let (tx, requests) = mpsc::channel::<[f32; 9]>();
		let (reply, rx) = mpsc::channel();
		let job = Job {
			child,
			tx,
			rx,
			start: Instant::now(),
		};
		if std::thread::Builder::new()
			.name("fitting-proof".into())
			.spawn(move || {
				let read = |pipe: &mut std::process::ChildStdout, canvas: (u32, u32)| -> Option<Picture> {
					let mut length = [0; 4];
					pipe.read_exact(&mut length).ok()?;
					let len = u32::from_le_bytes(length);
					if !(28..=28 + canvas.0 * canvas.1 * 4).contains(&len) {
						return None;
					}
					let mut data = vec![0; len as usize];
					pipe.read_exact(&mut data).ok()?;
					if len == 28 && canvas == (1520, 1320) && data.starts_with(b"UNP1") {
						return Some(Picture {
							canvas,
							origin: (0, 0),
							size: (1, 1),
							rgba: vec![0; 4],
						});
					}
					Picture::decode_raw(&data).filter(|p| p.canvas == canvas)
				};
				for cmd in requests {
					if input.write_all(&cmd.map(f32::to_le_bytes).concat()).is_err() {
						break;
					}
					let mut header = [0; 8];
					if pipe.read_exact(&mut header).is_err() {
						break;
					}
					let focus = Vec2::new(
						f32::from_le_bytes(header[..4].try_into().unwrap()),
						f32::from_le_bytes(header[4..].try_into().unwrap()),
					);
					if !focus.is_finite() {
						break;
					}
					let Some(map) = read(&mut pipe, (768, 960)) else { break };
					let Some(tile) = read(&mut pipe, (1520, 1320)) else { break };
					if reply.send((map, tile, focus)).is_err() {
						break;
					}
				}
			})
			.is_ok()
		{
			self.job = Some(job);
		}
	}
	pub fn tick(&mut self, now: Instant) -> bool {
		if !self.pending {
			return false;
		}
		let Some(job) = self.job.as_mut() else { return false };
		match job.rx.try_recv() {
			Ok((map, tile, focus)) => {
				if let Some(req) = self.queued.take() {
					self.send(req);
					return false;
				}
				self.pending = false;
				self.focus = focus;
				self.image = Some(map);
				self.tile = Some(tile);
				self.visible = true;
			}
			Err(mpsc::TryRecvError::Empty) if now.duration_since(job.start) < Duration::from_secs(180) => return false,
			_ => self.fail(),
		}
		true
	}
}
