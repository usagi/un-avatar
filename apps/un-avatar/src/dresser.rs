//! 裏で働く着付け係。`.unitypackage` を読み、脱がせる物を考え、`.unavatar` を作る。

use crate::backend::{AppEvent, BackendEvent};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use un_avatar_io_unity::contents::Contents;
use un_avatar_io_unity::dress::{self, Set};
use un_avatar_io_unity::export;
use un_avatar_io_unity::pace::Pace;
use un_avatar_io_unity::package::Library;
use un_avatar_io_unity::plan::{self, Plan};
use winit::event_loop::EventLoopProxy;

#[derive(Clone, Debug)]
pub enum Job {
	Open(Vec<PathBuf>),
	Plan {
		avatar: String,
		outfits: Vec<String>,
		mixes: Vec<Set>,
	},
	/// `to` へ作る。なければ、置き場所をたずねる。
	Make {
		fbx_materials: bool,
		avatar: String,
		outfits: Vec<String>,
		sets: Vec<Set>,
		name: String,
		to: Option<PathBuf>,
	},
	/// 着せた姿を、Unity に入れる `.unitypackage` にする。
	Hand {
		avatar: String,
		outfits: Vec<String>,
		sets: Vec<Set>,
		name: String,
	},
	/// 読んだ物を手放す。
	Forget,
}

#[derive(Clone, Debug)]
pub enum Done {
	Opened(Contents),
	Planned(Box<Plan>),
	/// 置き場所が決まり、作り始めた。
	Making,
	Made {
		path: PathBuf,
		notes: Vec<String>,
	},
	/// Unity に入れるファイルができた。
	Handed {
		path: PathBuf,
		notes: Vec<String>,
	},
	/// 置き場所を選ばずに戻ったか、途中で止めた。
	Cancelled,
	Failed(String),
}

/// 頼んだ順に働く。後から来た頼みで要らなくなった分は飛ばす。値の数字は、何番目の頼みか。
pub fn start(proxy: EventLoopProxy<AppEvent>) -> mpsc::Sender<(u64, Job, Arc<Pace>)> {
	let (to, jobs) = mpsc::channel::<(u64, Job, Arc<Pace>)>();
	std::thread::spawn(move || {
		let mut library = Library::default();
		while let Ok(first) = jobs.recv() {
			let mut waiting: Vec<_> = std::iter::once(first).chain(jobs.try_iter()).collect();
			while !waiting.is_empty() {
				let (turn, job, pace) = waiting.remove(0);
				waiting.extend(jobs.try_iter());
				if waiting.iter().any(|(_, later, _)| replaces(later, &job)) {
					continue;
				}
				let tell = |done| {
					let _ = proxy.send_event(AppEvent::Backend(BackendEvent::Dress { turn, done }));
				};
				// 壊れたファイルで倒れても、窓を待たせたままにしない。
				let done = catch_unwind(AssertUnwindSafe(|| work(&mut library, job, &pace, &tell)));
				match done {
					Ok(Ok(Some(done))) => tell(done),
					Ok(Ok(None)) => {}
					Ok(Err(reason)) => tell(Done::Failed(reason)),
					Err(_) => tell(Done::Failed("a file could not be understood".into())),
				}
			}
		}
	});
	to
}

fn replaces(later: &Job, job: &Job) -> bool {
	match job {
		Job::Open(_) => matches!(later, Job::Open(_) | Job::Forget),
		Job::Plan { .. } => !matches!(later, Job::Make { .. } | Job::Hand { .. }),
		Job::Make { .. } | Job::Hand { .. } | Job::Forget => false,
	}
}

/// 止められたための失敗は、失敗として知らせない。
fn work(library: &mut Library, job: Job, pace: &Arc<Pace>, tell: &dyn Fn(Done)) -> Result<Option<Done>, String> {
	match try_work(library, job, pace, tell) {
		Err(_) if pace.stopped() => Ok(Some(Done::Cancelled)),
		done => done,
	}
}

fn try_work(library: &mut Library, job: Job, pace: &Arc<Pace>, tell: &dyn Fn(Done)) -> Result<Option<Done>, String> {
	library.pace = pace.clone();
	match job {
		Job::Open(files) => {
			// 途中で止めたら前に読んだ物を使い続けるので、読み終えてから入れ替える。
			let opened = Library::open_at(&files, pace.clone()).map_err(|e| e.to_string())?;
			let contents = Contents::read(&opened);
			pace.check()?;
			*library = opened;
			Ok(Some(Done::Opened(contents)))
		}
		Job::Plan { avatar, outfits, mixes } => {
			let outfits = outfits.iter().map(String::as_str).collect::<Vec<_>>();
			Ok(Some(Done::Planned(Box::new(plan::plan(library, &avatar, &outfits, &mixes)?))))
		}
		Job::Make {
			fbx_materials,
			avatar,
			outfits,
			sets,
			name,
			to,
		} => {
			let dialog = rfd::FileDialog::new()
				.set_file_name(format!("{name}.unavatar"))
				.add_filter("U.N. Avatar", &["unavatar"]);
			let Some(path) = to.or_else(|| dialog.save_file()) else {
				return Ok(Some(Done::Cancelled));
			};
			tell(Done::Making);
			let path = ending(path, "unavatar");
			let outfits = outfits.iter().map(String::as_str).collect::<Vec<_>>();
			let mode = if fbx_materials {
				dress::OutfitMaterials::MatchSource
			} else {
				dress::OutfitMaterials::Prefab
			};
			let notes = make(&path, |part| {
				dress::build_with_materials(library, &avatar, &outfits, &sets, part, mode)
			})?;
			Ok(Some(Done::Made { path, notes }))
		}
		Job::Hand {
			avatar,
			outfits,
			sets,
			name,
		} => {
			let dialog = rfd::FileDialog::new()
				.set_file_name(format!("{name}-for-unity.unitypackage"))
				.add_filter("Unity", &["unitypackage"]);
			let Some(path) = dialog.save_file() else {
				return Ok(Some(Done::Cancelled));
			};
			tell(Done::Making);
			let path = ending(path, "unitypackage");
			if library.reads(&path) {
				return Err(format!(
					"{}: this is one of the files being read, so it was left alone",
					path.display()
				));
			}
			let outfits = outfits.iter().map(String::as_str).collect::<Vec<_>>();
			let notes = make(&path, |part| export::package(library, &avatar, &outfits, &sets, part))?;
			Ok(Some(Done::Handed { path, notes }))
		}
		Job::Forget => {
			*library = Library::default();
			Ok(None)
		}
	}
}

fn ending(path: PathBuf, extension: &str) -> PathBuf {
	if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(extension)) {
		path
	} else {
		path.with_added_extension(extension)
	}
}

/// 途中で止まっても、前のファイルを壊さない。
fn make(path: &Path, write: impl FnOnce(&Path) -> Result<Vec<String>, String>) -> Result<Vec<String>, String> {
	let part = path.with_added_extension("part");
	let result = write(&part).and_then(|notes| {
		std::fs::rename(&part, path)
			.map(|()| notes)
			.map_err(|e| format!("{}: {e}", path.display()))
	});
	if result.is_err() {
		let _ = std::fs::remove_file(&part);
	}
	result
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn only_the_newest_question_is_answered() {
		let plan = || Job::Plan {
			avatar: String::new(),
			outfits: Vec::new(),
			mixes: Vec::new(),
		};
		let make = Job::Make {
			fbx_materials: false,
			avatar: String::new(),
			outfits: Vec::new(),
			sets: Vec::new(),
			name: String::new(),
			to: None,
		};
		assert!(replaces(&plan(), &plan()) && replaces(&Job::Open(Vec::new()), &plan()) && replaces(&Job::Forget, &Job::Open(Vec::new())));
		assert!(!replaces(&plan(), &Job::Open(Vec::new())) && !replaces(&Job::Forget, &make) && !replaces(&make, &plan()));
	}

	#[test]
	fn a_stopped_job_is_not_a_failure_and_keeps_what_was_read() {
		let dir = tempfile::tempdir().unwrap();
		let file = dir.path().join("a.unitypackage");
		std::fs::write(&file, "not a package").unwrap();
		let mut library = Library::default();
		library.bundle("old", "Assets/old.prefab".into(), String::new(), b"");
		let run = |library: &mut Library, pace: &Arc<Pace>| work(library, Job::Open(vec![file.clone()]), pace, &|_| {});
		assert!(run(&mut library, &Arc::default()).is_err());
		let pace: Arc<Pace> = Arc::default();
		pace.stop();
		assert!(matches!(run(&mut library, &pace), Ok(Some(Done::Cancelled))));
		assert!(library.assets.contains_key("old"));
	}

	#[test]
	fn a_failed_attempt_leaves_the_old_file_alone() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("a.unavatar");
		std::fs::write(&path, "old").unwrap();
		assert!(
			make(&path, |part| dress::build(
				&mut Library::default(),
				"none",
				&[],
				&[Set::default()],
				part
			))
			.is_err()
		);
		assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
		assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
	}
}
