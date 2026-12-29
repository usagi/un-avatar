//! 設定ファイルの控え。上書きする前の中身を、ファイルごとのフォルダーに残す。
//!
//! 名前は、その中身が書かれた時刻（1970 年からのミリ秒）。最近の物と、日ごとの最後の物だけを残す。

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 時刻によらず残す数。
const RECENT: usize = 6;
/// それより前は、1日に1つずつ、この日数だけ残す。
const DAYS: usize = 10;
/// 読めなかったファイルを取っておく数。
const UNREADABLE: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
	/// 書かれた時刻。1970 年からのミリ秒。
	pub at: i64,
	pub file: PathBuf,
}

impl Kept {
	pub fn text(&self) -> io::Result<String> {
		fs::read_to_string(&self.file)
	}

	/// 画面に出す日時。今日の物は時刻だけを返す。
	pub fn when(&self) -> (bool, String) {
		let zone = jiff::tz::TimeZone::system();
		let (now, at) = (
			jiff::Zoned::now(),
			jiff::Timestamp::from_millisecond(self.at).unwrap_or_default().to_zoned(zone),
		);
		let today = now.date() == at.date();
		(
			today,
			at.strftime(if today {
				"%H:%M"
			} else if now.year() == at.year() {
				"%-m/%-d %H:%M"
			} else {
				"%Y/%-m/%-d %H:%M"
			})
			.to_string(),
		)
	}
}

/// `file` の控えを置くフォルダー。
pub fn place(file: &Path) -> PathBuf {
	file.parent()
		.unwrap_or(Path::new(""))
		.join("history")
		.join(file.file_name().unwrap_or_default())
}

fn millis(time: SystemTime) -> i64 {
	time.duration_since(UNIX_EPOCH)
		.ok()
		.and_then(|d| i64::try_from(d.as_millis()).ok())
		.unwrap_or(0)
}

/// 新しい順。
pub fn list(file: &Path) -> Vec<Kept> {
	let number = |path: &Path| path.file_stem()?.to_str()?.parse::<i64>().ok();
	let mut out: Vec<Kept> = fs::read_dir(place(file))
		.into_iter()
		.flatten()
		.flatten()
		.map(|e| e.path())
		.filter_map(|file| Some(Kept { at: number(&file)?, file }))
		.collect();
	out.sort_by_key(|k| std::cmp::Reverse(k.at));
	out
}

/// いまファイルにある中身を控える。最後の控えと同じなら、何もしない。
pub fn keep(file: &Path) -> io::Result<()> {
	let bytes = match fs::read(file) {
		Ok(bytes) if !bytes.trim_ascii().is_empty() => bytes,
		Ok(_) => return Ok(()),
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
		Err(e) => return Err(e),
	};
	let known = list(file);
	if known.first().is_some_and(|k| fs::read(&k.file).is_ok_and(|old| old == bytes)) {
		return Ok(());
	}
	// 時計が戻っていても、並びは書いた順にする。
	let written = millis(fs::metadata(file)?.modified()?);
	let at = known.first().map_or(written, |k| written.max(k.at + 1));
	write_whole(
		&place(file)
			.join(at.to_string())
			.with_extension(file.extension().unwrap_or_default()),
		&bytes,
	)?;
	prune(file);
	Ok(())
}

/// 読めないファイルを、上書きする前に取っておく。
pub fn set_aside(file: &Path) -> io::Result<PathBuf> {
	let bytes = fs::read(file)?;
	let to = place(file).join(format!("unreadable-{}.txt", millis(SystemTime::now())));
	write_whole(&to, &bytes)?;
	let mut old: Vec<PathBuf> = fs::read_dir(place(file))?
		.flatten()
		.map(|e| e.path())
		.filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("unreadable-")))
		.collect();
	old.sort();
	for gone in old.iter().rev().skip(UNREADABLE) {
		let _ = fs::remove_file(gone);
	}
	Ok(to)
}

fn prune(file: &Path) {
	let zone = jiff::tz::TimeZone::system();
	let mut days = Vec::new();
	for kept in list(file).into_iter().skip(RECENT) {
		let day = jiff::Timestamp::from_millisecond(kept.at)
			.unwrap_or_default()
			.to_zoned(zone.clone())
			.date();
		if !days.contains(&day) && days.len() < DAYS {
			days.push(day);
		} else {
			let _ = fs::remove_file(&kept.file);
		}
	}
}

/// 途中で止まっても、欠けたファイルを残さない。電源が落ちても、元の中身か新しい中身のどちらかになる。
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
	if let Some(dir) = path.parent() {
		fs::create_dir_all(dir)?;
	}
	let part = path.with_added_extension("tmp");
	let written = fs::File::create(&part).and_then(|mut file| {
		file.write_all(bytes)?;
		file.sync_all()
	});
	written.and_then(|()| fs::rename(&part, path)).inspect_err(|_| {
		let _ = fs::remove_file(&part);
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_same_contents_are_kept_once_and_broken_files_are_set_aside() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("a.toml");
		keep(&file).unwrap();
		assert!(list(&file).is_empty());
		for text in ["1", "1", "2", "1"] {
			fs::write(&file, text).unwrap();
			keep(&file).unwrap();
			keep(&file).unwrap();
		}
		let texts: Vec<_> = list(&file).iter().map(|k| k.text().unwrap()).collect();
		assert_eq!(texts, ["1", "2", "1"]);
		fs::write(&file, b"\0\0").unwrap();
		assert_eq!(fs::read(set_aside(&file).unwrap()).unwrap(), b"\0\0");
		assert_eq!(list(&file).len(), 3);
	}

	#[test]
	fn recent_ones_and_the_last_of_each_day_stay() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("a.toml");
		let noon = jiff::Zoned::now()
			.date()
			.at(12, 0, 0, 0)
			.to_zoned(jiff::tz::TimeZone::system())
			.unwrap();
		for day in 0..20 {
			for hour in 0..3 {
				let at = noon
					.checked_sub(jiff::Span::new().days(day).hours(hour))
					.unwrap()
					.timestamp()
					.as_millisecond();
				write_whole(&place(&file).join(format!("{at}.toml")), b"x").unwrap();
			}
		}
		prune(&file);
		let left = list(&file);
		assert_eq!(left.len(), RECENT + DAYS);
		let hours: Vec<_> = left[RECENT..]
			.iter()
			.map(|k| {
				jiff::Timestamp::from_millisecond(k.at)
					.unwrap()
					.to_zoned(jiff::tz::TimeZone::system())
					.hour()
			})
			.collect();
		assert_eq!(hours, [12; DAYS]);
	}
}
