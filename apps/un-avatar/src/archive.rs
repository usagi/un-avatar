//! 片付けたアバターの保管。以前の画面と同じ場所・同じ形なので、どちらで片付けても戻せる。

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Origin {
	User,
	Seed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
	version: u32,
	profile_id: String,
	name: String,
	original_filename: String,
	origin: Origin,
	seed_was_hidden: bool,
	manifest: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Archived {
	pub file: PathBuf,
	pub id: String,
	pub name: String,
}

/// 同じ名前のファイルがあれば失敗する。途中で止まっても、欠けたファイルを残さない。
fn publish_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
	let dir = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
	fs::create_dir_all(dir)?;
	let part = dir.join(format!(".profile-stage-{}.tmp", unique()));
	let written = fs::OpenOptions::new()
		.write(true)
		.create_new(true)
		.open(&part)
		.and_then(|mut file| {
			file.write_all(bytes)?;
			file.sync_all()
		});
	let done = written.and_then(|()| fs::hard_link(&part, path));
	let _ = fs::remove_file(&part);
	done
}

fn unique() -> String {
	let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
	format!("{}-{now}-0", std::process::id())
}

// Windows と Unix のどちらで保管しても、復元先のファイル名は一つに限る。
fn profile_filename(name: &str) -> bool {
	name.ends_with(".toml") && !name.contains(['/', '\\', ':', '\0'])
}

/// 控えを書き終えてから、元のファイルを消す。中身が読んだ物と違えば消さない。
pub fn put_away(root: &Path, id: &str, name: &str, path: &Path, expected: &[u8]) -> Result<(), String> {
	let manifest = fs::read(path).map_err(|e| e.to_string())?;
	if manifest != expected {
		return Err("the file was changed elsewhere".into());
	}
	let original_filename = path
		.file_name()
		.and_then(|n| n.to_str())
		.filter(|name| profile_filename(name))
		.ok_or("file name")?
		.to_string();
	let record = Record {
		version: 1,
		profile_id: id.into(),
		name: name.into(),
		original_filename,
		origin: Origin::User,
		seed_was_hidden: false,
		manifest,
	};
	let bytes = serde_json::to_vec(&record).map_err(|e| e.to_string())?;
	publish_new(&root.join(format!("{}.json", unique())), &bytes).map_err(|e| e.to_string())?;
	fs::remove_file(path).map_err(|e| e.to_string())
}

fn read(file: &Path) -> Option<Record> {
	let record: Record = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
	(record.version == 1 && record.origin == Origin::User && profile_filename(&record.original_filename)).then_some(record)
}

/// 新しく片付けた順。同じアバターを何度も片付けていれば、最後の1つだけ。
pub fn list(root: &Path) -> Vec<Archived> {
	let mut files: Vec<_> = fs::read_dir(root)
		.into_iter()
		.flatten()
		.flatten()
		.map(|e| e.path())
		.filter(|p| p.extension().is_some_and(|e| e == "json"))
		.map(|p| (fs::metadata(&p).and_then(|m| m.modified()).unwrap_or(UNIX_EPOCH), p))
		.collect();
	files.sort_by(|a, b| b.cmp(a));
	let mut out: Vec<Archived> = Vec::new();
	for (_, file) in files {
		if let Some(record) = read(&file)
			&& out.iter().all(|a| a.id != record.profile_id)
		{
			out.push(Archived {
				file,
				id: record.profile_id,
				name: record.name,
			});
		}
	}
	out
}

/// 元の場所へ戻す。控えは残す。
pub fn restore(archived: &Archived, profiles: &Path) -> Result<PathBuf, String> {
	let record = read(&archived.file).ok_or("the archive cannot be read")?;
	let path = profiles.join(&record.original_filename);
	publish_new(&path, &record.manifest).map_err(|e| e.to_string())?;
	Ok(path)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_put_away_avatar_comes_back_unchanged() {
		let dir = tempfile::tempdir().unwrap();
		let (root, profiles) = (dir.path().join("deleted"), dir.path().join("profiles"));
		fs::create_dir_all(&profiles).unwrap();
		let path = profiles.join("rin.toml");
		fs::write(&path, "# 注釈\r\ntitle = \"リン\"").unwrap();
		assert!(put_away(&root, "rin", "リン", &path, b"old").is_err());
		assert!(path.is_file());
		put_away(&root, "rin", "リン", &path, "# 注釈\r\ntitle = \"リン\"".as_bytes()).unwrap();
		assert!(!path.exists());
		let kept = list(&root);
		assert_eq!((kept.len(), kept[0].name.as_str()), (1, "リン"));
		restore(&kept[0], &profiles).unwrap();
		assert_eq!(fs::read_to_string(&path).unwrap(), "# 注釈\r\ntitle = \"リン\"");
		// すでにある物は上書きしない。
		assert!(restore(&kept[0], &profiles).is_err());
	}

	#[cfg(unix)]
	#[test]
	fn a_nonportable_name_is_rejected_before_removing_the_original() {
		let dir = tempfile::tempdir().unwrap();
		let root = dir.path().join("deleted");
		let path = dir.path().join(r"a\b.toml");
		fs::write(&path, b"original").unwrap();
		assert!(put_away(&root, "a", "A", &path, b"original").is_err());
		assert_eq!(fs::read(path).unwrap(), b"original");
		assert!(!root.exists());
	}

	#[test]
	fn a_record_cannot_write_outside_the_folder() {
		let dir = tempfile::tempdir().unwrap();
		for name in ["../x.toml", "a/b.toml", "a\\b.toml", "C:x.toml", "a\0b.toml", "x.exe"] {
			let json = serde_json::json!({"version": 1, "profile_id": "x", "name": "x", "original_filename": name, "origin": "User", "seed_was_hidden": false, "manifest": [1]});
			let file = dir.path().join("1.json");
			fs::write(&file, json.to_string()).unwrap();
			assert!(list(dir.path()).is_empty(), "{name}");
		}
	}
}
