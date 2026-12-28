//! How far a long job is, and a way to stop it.

use std::io::{self, Read, Seek, SeekFrom};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// Shared between the one that works and the one that waits.
#[derive(Debug, Default)]
pub struct Pace {
	stopped: AtomicBool,
	stage: Mutex<Stage>,
}

#[derive(Clone, Copy, Debug, Default)]
struct Stage {
	from: f32,
	to: f32,
	done: u64,
	total: u64,
}

impl Stage {
	fn at(self) -> f32 {
		let share = if self.total == 0 {
			0.0
		} else {
			(self.done as f64 / self.total as f64).min(1.0) as f32
		};
		self.from + (self.to - self.from) * share
	}
}

impl Pace {
	/// Asks the work to end. It ends with an error soon after.
	pub fn stop(&self) {
		self.stopped.store(true, Ordering::Relaxed);
	}

	pub fn stopped(&self) -> bool {
		self.stopped.load(Ordering::Relaxed)
	}

	pub fn check(&self) -> Result<(), String> {
		if self.stopped() { Err("stopped".into()) } else { Ok(()) }
	}

	/// From 0 to 1. It never goes back.
	pub fn at(&self) -> f32 {
		self.lock().at()
	}

	/// The work up to `to` consists of `total` steps. What came before it is over.
	pub(crate) fn stage(&self, to: f32, total: u64) {
		let mut stage = self.lock();
		*stage = Stage {
			from: stage.to,
			to,
			done: 0,
			total,
		};
	}

	pub(crate) fn step(&self, much: u64) {
		self.lock().done += much;
	}

	fn lock(&self) -> std::sync::MutexGuard<'_, Stage> {
		self.stage.lock().unwrap_or_else(|e| e.into_inner())
	}
}

/// Counts the bytes that are read, and fails once the work is stopped.
pub(crate) struct Metered<'a, R> {
	pub inner: R,
	pub pace: &'a Pace,
}

impl<R: Read> Read for Metered<'_, R> {
	fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
		self.pace.check().map_err(io::Error::other)?;
		let n = self.inner.read(buf)?;
		self.pace.step(n as u64);
		Ok(n)
	}
}

impl<R: Seek> Seek for Metered<'_, R> {
	fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
		self.inner.seek(to)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn it_goes_forward_only_and_ends_the_reading_when_stopped() {
		let pace = Pace::default();
		assert_eq!(pace.at(), 0.0);
		pace.stage(0.5, 8);
		let mut r = Metered {
			inner: io::Cursor::new([0u8; 16]),
			pace: &pace,
		};
		r.read_exact(&mut [0; 4]).unwrap();
		assert_eq!(pace.at(), 0.25);
		r.read_exact(&mut [0; 12]).unwrap();
		assert_eq!(pace.at(), 0.5);
		pace.stage(1.0, 0);
		assert_eq!(pace.at(), 0.5);
		pace.stop();
		assert!(r.read(&mut [0; 1]).is_err() && pace.check().is_err());
	}
}
