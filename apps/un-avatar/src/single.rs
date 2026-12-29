//! One window per app. The tray menu of a running avatar or capturer starts this program again
//! to bring the window back, so a second start shows the open window instead of adding another.

// Three plain user32 calls; no safe wrapper is among the dependencies.
#![allow(unsafe_code)]

use std::{
	fs::{File, TryLockError},
	path::{Path, PathBuf},
	time::Duration,
};

const REQUEST: &str = "open-request.txt";

/// The right to be the one app that uses the settings in `dir`; keep it until the app ends.
/// `None` when another start has it: `page` is handed over and `show` has brought its window up.
pub fn claim(dir: &Path, page: Option<&Path>, show: impl Fn() -> bool) -> Option<Option<File>> {
	let file =
		std::fs::create_dir_all(dir).and_then(|()| File::options().create(true).truncate(false).write(true).open(dir.join("app.lock")));
	let taken = file
		.as_ref()
		.is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)));
	if let Some(page) = page {
		let _ = std::fs::write(dir.join(REQUEST), page.to_string_lossy().as_bytes());
	}
	// An app that has only just started has no window yet.
	for _ in 0..if taken { 50 } else { 1 } {
		if show() {
			return None;
		}
		if taken {
			std::thread::sleep(Duration::from_millis(200));
		}
	}
	let _ = std::fs::remove_file(dir.join(REQUEST));
	(!taken).then(|| file.ok())
}

/// The page another start has just asked for.
pub fn take_request(dir: &Path) -> Option<PathBuf> {
	let file = dir.join(REQUEST);
	let page = std::fs::read_to_string(&file).ok()?;
	let fresh = file
		.metadata()
		.and_then(|m| m.modified())
		.is_ok_and(|at| at.elapsed().is_ok_and(|age| age < Duration::from_secs(30)));
	let _ = std::fs::remove_file(&file);
	fresh.then(|| PathBuf::from(page))
}

/// Show the window titled `title` if this app already has one on this desktop.
#[cfg(windows)]
pub fn show_existing(title: &str) -> bool {
	#[link(name = "user32")]
	unsafe extern "system" {
		fn FindWindowW(class: *const u16, title: *const u16) -> isize;
		fn ShowWindow(hwnd: isize, command: i32) -> i32;
		fn IsIconic(hwnd: isize) -> i32;
		fn SetForegroundWindow(hwnd: isize) -> i32;
	}
	const SW_SHOW: i32 = 5;
	const SW_RESTORE: i32 = 9;
	let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
	// winit's class name. Without it, a folder window of the same name would match.
	let (class, title) = (wide("Window Class"), wide(title));
	// SAFETY: both strings are NUL-terminated and outlive the call; the handle is checked.
	unsafe {
		let hwnd = FindWindowW(class.as_ptr(), title.as_ptr());
		if hwnd == 0 {
			return false;
		}
		ShowWindow(hwnd, if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
		SetForegroundWindow(hwnd);
	}
	true
}

#[cfg(not(windows))]
pub fn show_existing(_title: &str) -> bool {
	false
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_second_start_hands_its_page_over() {
		let dir = tempfile::tempdir().unwrap();
		let first = claim(dir.path(), Some(Path::new("a.toml")), || false).unwrap();
		assert!(first.is_some() && take_request(dir.path()).is_none());
		assert!(claim(dir.path(), Some(Path::new("b.toml")), || true).is_none());
		assert_eq!(take_request(dir.path()).as_deref(), Some(Path::new("b.toml")));
		assert!(take_request(dir.path()).is_none());
	}
}
