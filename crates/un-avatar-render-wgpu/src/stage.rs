//! A local-only, demand driven still. No connection to the motion/LAN bus.
use crate::preview::PreviewImage;
use std::{
	sync::{
		Arc,
		atomic::{AtomicU64, Ordering},
		mpsc,
	},
	time::{Duration, Instant},
};
use un_link_session::{
	Wait as _,
	local::{Place, Role, open_in},
};

#[derive(Default)]
struct Shared {
	revision: AtomicU64,
	requested: AtomicU64,
}

pub(crate) struct Stage {
	shared: Arc<Shared>,
	frames: mpsc::SyncSender<(u64, PreviewImage)>,
	pub pending: Option<u64>,
	ready: Instant,
}
impl Stage {
	pub fn new(title: String) -> Self {
		let shared = Arc::new(Shared::default());
		shared.revision.store(1, Ordering::Relaxed);
		let (tx, rx) = mpsc::sync_channel(1);
		let state = shared.clone();
		if let Err(e) = std::thread::Builder::new().name("una-stage".into()).spawn(move || {
			if let Err(e) = serve(state, rx, title) {
				eprintln!("una-stage: {e}");
			}
		}) {
			eprintln!("una-stage: {e}");
		}
		Self {
			shared,
			frames: tx,
			pending: None,
			ready: Instant::now() + Duration::from_millis(500),
		}
	}
	pub fn invalidate(&self) {
		self.shared.revision.fetch_add(1, Ordering::Relaxed);
	}
	pub fn request(&self, now: Instant) -> Option<u64> {
		let rev = self.shared.requested.load(Ordering::Relaxed);
		(rev != 0 && rev == self.shared.revision.load(Ordering::Relaxed) && now >= self.ready).then_some(rev)
	}
	pub fn finish(&mut self, rev: u64, image: PreviewImage) {
		if image.rgba.is_empty() {
			self.ready = Instant::now() + Duration::from_millis(500);
			return;
		}
		if self.frames.try_send((rev, image)).is_ok() {
			let _ = self.shared.requested.compare_exchange(rev, 0, Ordering::Relaxed, Ordering::Relaxed);
		}
	}
}

fn serve(state: Arc<Shared>, rx: mpsc::Receiver<(u64, PreviewImage)>, title: String) -> std::io::Result<()> {
	let place = Place::new(std::env::var("UN_STAGE_PLACE").unwrap_or_else(|_| "UN.stage.v1".into()), 4)?;
	let bus = open_in(&place, &[], Role::Receiver, None)?.session;
	let requests = bus.declare_subscriber("stage/v1/request").wait()?;
	let id = std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default()
		.as_nanos() as u64
		^ u64::from(std::process::id());
	let name = title.chars().filter(|c| !c.is_control()).take(48).collect::<String>();
	let mut next = Instant::now();
	let mut until = next;
	loop {
		let frame = match rx.try_recv() {
			Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
			Ok((rev, img)) if rev == state.revision.load(Ordering::Relaxed) && Instant::now() < until => Some((rev, img)),
			_ => None,
		};
		let mut data = Vec::new();
		let rev = if let Some((rev, img)) = frame {
			data = img.encode();
			rev
		} else {
			if Instant::now() >= until {
				state.requested.store(0, Ordering::Relaxed);
			}
			let Some(sample) = requests.recv_timeout(Duration::from_millis(150))? else {
				continue;
			};
			let bytes = sample.payload().to_bytes();
			if bytes.len() > 32 || !bytes.len().is_multiple_of(16) || Instant::now() < next {
				continue;
			}
			// A full stage has no use for a third renderer's pixels.
			if bytes.len() == 32 && !bytes.chunks_exact(16).any(|c| c[..8] == id.to_le_bytes()) {
				continue;
			}
			next = Instant::now() + Duration::from_millis(200);
			let rev = state.revision.load(Ordering::Relaxed);
			if !bytes
				.chunks_exact(16)
				.any(|c| c[..8] == id.to_le_bytes() && c[8..] == rev.to_le_bytes())
			{
				until = Instant::now() + Duration::from_secs(2);
				state.requested.store(rev, Ordering::Relaxed);
			}
			rev
		};
		let payload = [
			&id.to_le_bytes()[..],
			&rev.to_le_bytes(),
			&[name.len() as u8],
			name.as_bytes(),
			&data,
		]
		.concat();
		bus.put("stage/v1/still", payload).wait()?;
	}
}
