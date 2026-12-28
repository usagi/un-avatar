//! `.unitypackage` files: a gzip tar that holds `<guid>/{asset,asset.meta,pathname}` for each asset.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rayon::prelude::*;

use crate::pace::{Metered, Pace};

pub struct Asset {
	/// Where Unity would put it, such as `Assets/Shop/Avatar.prefab`.
	pub path: String,
	pub meta: String,
	/// `None` until [`Library::load`] reads it. Text and model assets are kept from the start.
	pub data: Option<Arc<Vec<u8>>>,
	source: usize,
	/// When it was packed, in seconds.
	time: u64,
}

/// Everything found in one or more packages, by GUID.
#[derive(Default)]
pub struct Library {
	files: Vec<PathBuf>,
	/// What the person gave, for each of `files`: the same file, or the ZIP or folder it was in.
	given: Vec<PathBuf>,
	/// Where packages from ZIP files are. Removed with the library.
	_unpacked: Option<tempfile::TempDir>,
	pub assets: HashMap<String, Asset>,
	/// How far the work on this library is.
	pub pace: Arc<Pace>,
}

/// Calls `f(guid, part, (size, time), reader)` for each entry.
fn walk(file: &Path, pace: &Pace, mut f: impl FnMut(&str, &str, (u64, u64), &mut dyn Read) -> io::Result<()>) -> io::Result<()> {
	let inner = std::fs::File::open(file)?;
	let gz = flate2::read::GzDecoder::new(BufReader::with_capacity(1 << 20, Metered { inner, pace }));
	let mut tar = BufReader::with_capacity(1 << 18, gz);
	let mut head = [0u8; 512];
	loop {
		match tar.read_exact(&mut head) {
			Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
			r => r?,
		}
		if head.iter().all(|b| *b == 0) {
			return Ok(());
		}
		let text = |r: std::ops::Range<usize>| {
			let b = &head[r];
			String::from_utf8_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]).into_owned()
		};
		let size = if head[124] & 0x80 != 0 {
			head[128..136].iter().fold(0u64, |a, b| a << 8 | u64::from(*b))
		} else {
			u64::from_str_radix(text(124..136).trim(), 8)
				.map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a .unitypackage: broken tar header"))?
		};
		let name = text(0..100);
		let mut parts = name.trim_start_matches("./").split('/');
		let mut body = (&mut tar).take(size);
		if matches!(head[156], b'0' | 0)
			&& let (Some(guid), Some(part), None) = (parts.next(), parts.next(), parts.next())
		{
			let time = u64::from_str_radix(text(136..148).trim(), 8).unwrap_or(0);
			f(guid, part, (size, time), &mut body)?;
		}
		io::copy(&mut body, &mut io::sink())?;
		io::copy(&mut (&mut tar).take((512 - size % 512) % 512), &mut io::sink())?;
	}
}

/// Room for the `size` bytes a header promises. A broken header may promise more than there is.
fn room(size: u64) -> usize {
	size.min(16 << 20) as usize
}

fn read_text(size: u64, r: &mut dyn Read) -> io::Result<String> {
	let mut v = Vec::with_capacity(room(size));
	r.read_to_end(&mut v)?;
	Ok(String::from_utf8_lossy(&v).into_owned())
}

/// Text and models are needed to decide what else is needed, so they are kept while indexing.
fn keep(start: &[u8]) -> bool {
	start.starts_with(b"%YAML") || start.starts_with(b"Kaydara FBX") || start.starts_with(b"; FBX")
}

fn is_kind(path: &Path, extension: &str) -> bool {
	path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

/// Whether packages can be read from this file or folder.
pub fn is_source(path: &Path) -> bool {
	path.is_dir() || is_kind(path, "unitypackage") || is_kind(path, "zip")
}

/// How far [`crate::dress::build`] is once the images are loaded.
const LOADED: f32 = 0.55;

fn size(file: &Path) -> u64 {
	std::fs::metadata(file).map_or(0, |m| m.len())
}

/// How many bytes of ZIP files there are to unpack.
fn zipped(path: &Path, depth: usize) -> u64 {
	if depth > Search::DEEPEST {
		0
	} else if path.is_dir() {
		let inside = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path());
		inside.filter(|p| !p.is_symlink()).map(|p| zipped(&p, depth + 1)).sum()
	} else if is_kind(path, "zip") {
		size(path)
	} else {
		0
	}
}

/// Shops put packages in ZIP files, now and then in a ZIP inside a ZIP.
struct Search<'a> {
	pace: &'a Pace,
	room: Option<tempfile::TempDir>,
	/// `(package, what was given)`
	found: Vec<(PathBuf, PathBuf)>,
}

impl Search<'_> {
	/// Folders and ZIP files inside each other deeper than this are not looked at.
	const DEEPEST: usize = 8;

	fn look(&mut self, path: &Path, given: &Path, depth: usize) -> io::Result<()> {
		if depth > Self::DEEPEST {
			return Ok(());
		}
		if path.is_dir() {
			let mut inside = std::fs::read_dir(path)?
				.map(|e| e.map(|e| e.path()))
				.collect::<io::Result<Vec<_>>>()?;
			inside.sort();
			for p in inside.iter().filter(|p| is_source(p) && !p.is_symlink()) {
				self.look(p, given, depth + 1)?;
			}
		} else if is_kind(path, "zip") {
			let inner = std::fs::File::open(path)?;
			let mut zip = zip::ZipArchive::new(BufReader::new(Metered { inner, pace: self.pace }))?;
			for i in 0..zip.len() {
				let mut entry = zip.by_index(i)?;
				// Only the ending counts: the names may be in any encoding, and are not used as paths.
				let name = String::from_utf8_lossy(entry.name_raw()).to_ascii_lowercase();
				let Some(kind) = ["unitypackage", "zip"].into_iter().find(|k| name.ends_with(&format!(".{k}"))) else {
					continue;
				};
				let room = match &self.room {
					Some(room) => room,
					None => self.room.insert(tempfile::Builder::new().prefix("un-avatar-").tempdir()?),
				};
				let to = room.path().join(format!("{}-{i}.{kind}", self.found.len()));
				let to = if to.exists() {
					room.path().join(format!("{}-{depth}-{i}.{kind}", self.found.len()))
				} else {
					to
				};
				io::copy(&mut entry, &mut std::fs::File::create(&to)?)?;
				self.look(&to, given, depth + 1)?;
				if kind == "zip" {
					std::fs::remove_file(&to)?;
				}
			}
		} else {
			self.found.push((path.to_path_buf(), given.to_path_buf()));
		}
		Ok(())
	}
}

impl Library {
	/// Reads packages, and those inside ZIP files and folders.
	pub fn open(sources: &[PathBuf]) -> io::Result<Self> {
		Self::open_at(sources, Arc::default())
	}

	/// The same, while someone looks at `pace`. Files unpacked so far are removed when it is stopped.
	pub fn open_at(sources: &[PathBuf], pace: Arc<Pace>) -> io::Result<Self> {
		let zipped = sources.iter().map(|s| zipped(s, 0)).sum();
		pace.stage(if zipped > 0 { 0.3 } else { 0.0 }, zipped);
		let mut search = Search {
			pace: &pace,
			room: None,
			found: Vec::new(),
		};
		for source in sources {
			search
				.look(source, source, 0)
				.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", source.display())))?;
		}
		let (unpacked, found) = (search.room, search.found);
		let (files, given): (Vec<_>, Vec<_>) = found.into_iter().unzip();
		pace.stage(0.95, files.iter().map(|f| size(f)).sum());
		let found = files
			.par_iter()
			.enumerate()
			.map(|(source, file)| {
				let mut all: HashMap<String, Asset> = HashMap::new();
				walk(file, &pace, |guid, part, (size, time), r| {
					let new = || Asset {
						path: String::new(),
						meta: String::new(),
						data: None,
						source,
						time: 0,
					};
					let asset = all.entry(guid.to_string()).or_insert_with(new);
					asset.time = asset.time.max(time);
					match part {
						"pathname" => asset.path = read_text(size, r)?.lines().next().unwrap_or("").to_string(),
						"asset.meta" => asset.meta = read_text(size, r)?,
						"asset" => {
							let mut start = Vec::new();
							r.take(16).read_to_end(&mut start)?;
							// Some editors put a byte order mark before the text.
							if start.starts_with(b"\xEF\xBB\xBF") {
								start.drain(..3);
							}
							if keep(&start) {
								start.reserve(room(size));
								r.read_to_end(&mut start)?;
								asset.data = Some(Arc::new(start));
							}
						}
						_ => {}
					}
					Ok(())
				})?;
				Ok(all)
			})
			.collect::<io::Result<Vec<_>>>()?;
		// Shops ship shared materials in several packages. The newest is the one that was mended last.
		let mut assets: HashMap<String, Asset> = HashMap::new();
		for (guid, asset) in found.into_iter().flatten() {
			if assets.get(&guid).is_none_or(|a| a.time <= asset.time) {
				assets.insert(guid, asset);
			}
		}
		Ok(Self {
			files,
			given,
			_unpacked: unpacked,
			assets,
			pace,
		})
	}

	/// Reads the bytes of `guids` that were left out while indexing, such as images.
	pub fn load(&mut self, guids: &HashSet<String>) -> io::Result<()> {
		let mut want = vec![HashSet::new(); self.files.len()];
		for guid in guids {
			if let Some(a) = self.assets.get(guid).filter(|a| a.data.is_none()) {
				want[a.source].insert(guid.as_str());
			}
		}
		let used = self.files.iter().zip(&want).filter(|(_, w)| !w.is_empty());
		self.pace.stage(LOADED, used.map(|(f, _)| size(f)).sum());
		let read = self
			.files
			.par_iter()
			.zip(&want)
			.filter(|(_, w)| !w.is_empty())
			.map(|(file, w)| {
				let mut out = Vec::new();
				walk(file, &self.pace, |guid, part, (size, _), r| {
					if part == "asset" && w.contains(guid) {
						let mut v = Vec::with_capacity(room(size));
						r.read_to_end(&mut v)?;
						out.push((guid.to_string(), v));
					}
					Ok(())
				})?;
				Ok(out)
			})
			.collect::<io::Result<Vec<_>>>()?;
		for (guid, v) in read.into_iter().flatten() {
			if let Some(a) = self.assets.get_mut(&guid) {
				a.data = Some(Arc::new(v));
			}
		}
		Ok(())
	}

	/// Adds a file that comes with the app, unless a package has it.
	pub fn bundle(&mut self, guid: &str, path: String, meta: String, data: &[u8]) {
		let new = || Asset {
			path,
			meta,
			data: Some(Arc::new(data.to_vec())),
			source: usize::MAX,
			time: 0,
		};
		self.assets.entry(guid.to_string()).or_insert_with(new);
	}

	/// What the person gave that this asset came in.
	pub fn file_of(&self, asset: &Asset) -> Option<&Path> {
		self.given.get(asset.source).map(PathBuf::as_path)
	}

	/// Whether this is one of the files that were read, so that nothing is written over it.
	pub fn reads(&self, file: &Path) -> bool {
		let real = |p: &Path| std::fs::canonicalize(p).ok();
		real(file).is_some_and(|file| self.files.iter().chain(&self.given).any(|f| real(f).as_ref() == Some(&file)))
	}

	pub fn text(&self, guid: &str) -> Option<String> {
		let a = self.assets.get(guid)?;
		a.data
			.as_ref()
			.filter(|d| d.starts_with(b"%YAML"))
			.map(|d| String::from_utf8_lossy(d).into_owned())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::io::Write;

	fn pack(name: &str, time: u64, entries: &[(&str, &[u8])]) -> PathBuf {
		let mut tar = Vec::new();
		for (path, data) in entries {
			let mut head = [0u8; 512];
			head[..path.len()].copy_from_slice(path.as_bytes());
			head[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
			head[136..147].copy_from_slice(format!("{time:011o}").as_bytes());
			head[156] = b'0';
			tar.extend(head);
			tar.extend(*data);
			tar.resize(tar.len().next_multiple_of(512), 0);
		}
		tar.resize(tar.len() + 1024, 0);
		let file = std::env::temp_dir().join(format!("un-avatar-{}-{name}.unitypackage", std::process::id()));
		let mut gz = flate2::write::GzEncoder::new(std::fs::File::create(&file).unwrap(), flate2::Compression::fast());
		gz.write_all(&tar).unwrap();
		gz.finish().unwrap();
		file
	}

	#[test]
	fn reads_packages_and_prefers_the_newest() {
		let old = pack(
			"old",
			5,
			&[
				("aa/asset", b"%YAML 1.1 old"),
				("aa/asset.meta", b"guid: aa"),
				("aa/pathname", b"Assets/A.mat"),
			],
		);
		let new = pack(
			"new",
			9,
			&[
				("aa/asset", b"%YAML 1.1 new"),
				("aa/pathname", b"Assets/A.mat\n00"),
				("bb/asset", b"\x89PNG..."),
			],
		);
		// The order in which they are given does not matter.
		let mut library = Library::open(&[new.clone(), old.clone()]).unwrap();
		assert_eq!(library.text("aa").unwrap(), "%YAML 1.1 new");
		assert_eq!(library.assets["aa"].path, "Assets/A.mat");
		assert!(library.assets["bb"].data.is_none());
		library.load(&HashSet::from(["bb".to_string()])).unwrap();
		assert_eq!(library.assets["bb"].data.as_ref().unwrap().as_slice(), b"\x89PNG...");
		for f in [old, new] {
			std::fs::remove_file(f).unwrap();
		}
	}
}
