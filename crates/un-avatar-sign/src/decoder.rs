//! Optional per-user FFmpeg. Only the GUI can initiate a download.
//! Keep the pinned monthly build, ZIP digest, executable digest and notice in sync.
use sha2::{Digest, Sha256};
use std::{
	fs, io,
	path::{Path, PathBuf},
};

const BUILD: &str = "ffmpeg-n9.1-7-gb19b76de55-win64-lgpl-9.1";
const EXE_HASH: &str = "4924d3c588793824472614caa2f081bdf59c76bcec7fd9f2943b5a70858f6722";
fn root() -> Option<PathBuf> {
	let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
	(base.is_absolute() && !base.to_string_lossy().starts_with(r"\\")).then(|| base.join("UN Avatar").join("tools"))
}
fn matches(path: &Path, expected: &str) -> bool {
	let mut hash = Sha256::new();
	let Ok(mut file) = fs::File::open(path) else { return false };
	io::copy(&mut file, &mut hash).is_ok() && format!("{:x}", hash.finalize()) == expected
}
fn verified(folder: &Path) -> Option<PathBuf> {
	let exe = folder.join("ffmpeg.exe");
	(folder.join("LICENSE.txt").is_file() && matches(&exe, EXE_HASH)).then_some(exe)
}
pub(super) fn installed() -> Option<PathBuf> {
	verified(&root()?.join(BUILD))
}

#[cfg(feature = "install")]
pub fn install() -> io::Result<()> {
	install_in(&root().ok_or_else(|| io::Error::other("missing LOCALAPPDATA"))?)
}

#[cfg(feature = "install")]
fn install_in(base: &Path) -> io::Result<()> {
	use std::{
		os::windows::process::CommandExt,
		process::{Command, Stdio},
	};
	static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
	let _guard = LOCK.lock().unwrap_or_else(|p| p.into_inner());
	let dest = base.join(BUILD);
	if dest.try_exists()? {
		return verified(&dest)
			.map(|_| ())
			.ok_or_else(|| io::Error::other("invalid existing decoder folder"));
	}
	fs::create_dir_all(base)?;
	let work = tempfile::Builder::new().prefix("decoder-").tempdir_in(base)?;
	let archive = work.path().join("input.zip");
	let curl =
		PathBuf::from(std::env::var_os("SystemRoot").ok_or_else(|| io::Error::other("missing SystemRoot"))?).join("System32/curl.exe");
	let url = format!("https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/{BUILD}.zip");
	let status = Command::new(curl)
		.creation_flags(0x08000000)
		.stdin(Stdio::null())
		.args([
			"-q",
			"-fsSL",
			"--proto",
			"=https",
			"--max-time",
			"180",
			"--max-filesize",
			"178485182",
			"-o",
		])
		.arg(&archive)
		.arg(url)
		.status()?;
	if !status.success() || !matches(&archive, "b6542fbb6d391bab3c52f77210e2403b3804b90241c3099f8497d8f4ca772536") {
		return Err(io::Error::other("FFmpeg download or ZIP verification failed"));
	}
	let staged = work.path().join("checked");
	fs::create_dir(&staged)?;
	let mut zip = zip::ZipArchive::new(fs::File::open(archive)?)?;
	for (from, to) in [("bin/ffmpeg.exe", "ffmpeg.exe"), ("LICENSE.txt", "LICENSE.txt")] {
		let mut entry = zip.by_name(&format!("{BUILD}/{from}"))?;
		let mut output = fs::File::create_new(staged.join(to))?;
		io::copy(&mut entry, &mut output)?;
		output.sync_all()?;
	}
	if verified(&staged).is_none() {
		return Err(io::Error::other("FFmpeg verification failed"));
	}
	// Never overwrite an unrelated directory or a working installation.
	if dest.exists() {
		if verified(&dest).is_some() {
			return Ok(());
		}
		return Err(io::Error::other("invalid existing decoder folder"));
	}
	fs::rename(staged, dest)
}

#[cfg(all(test, feature = "install"))]
#[test]
fn rejects_substituted_binary() {
	let tmp = tempfile::tempdir().unwrap();
	fs::write(tmp.path().join("LICENSE.txt"), "test").unwrap();
	fs::write(tmp.path().join("ffmpeg.exe"), "untrusted").unwrap();
	assert!(verified(tmp.path()).is_none());
}

#[cfg(all(test, feature = "install"))]
#[test]
#[ignore = "explicit online check in a temporary directory"]
fn verify_upstream() {
	let tmp = tempfile::tempdir().unwrap();
	install_in(tmp.path()).unwrap();
	let bin = verified(&tmp.path().join(BUILD)).unwrap();
	let time = bin.metadata().unwrap().modified().unwrap();
	install_in(tmp.path()).unwrap();
	assert_eq!(time, bin.metadata().unwrap().modified().unwrap());
	fs::write(&bin, b"replaced").unwrap();
	assert!(verified(&tmp.path().join(BUILD)).is_none());
	assert!(install_in(tmp.path()).is_err());
	assert_eq!(fs::read(&bin).unwrap(), b"replaced");
}
