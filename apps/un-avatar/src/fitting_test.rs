use super::*;
use crate::fitting::{Kind, Op};
use Action::Fit;

#[test]
#[ignore = "requires an isolated settings directory and a local wardrobe GLB"]
fn fitting_walk() {
	let dir = PathBuf::from(std::env::var_os("UNA_FIT_TEST").unwrap());
	assert!(un_avatar_core::fitting::root().unwrap().starts_with(&dir));
	let path = PathBuf::from(std::env::var_os("UNA_FIT_MODEL").unwrap());
	let n = std::env::var("UNA_FIT_NAME").unwrap();
	let id = std::env::var("UNA_FIT_SET").unwrap();
	let w = 1360;
	let h = 840;
	let mut fonts = load_font_set().unwrap();
	let mut pixels = vec![0; w * h];
	let mut s = AppState::preview_sample(Tab::Home, ThemePreference::AnnularEclipse, "ja-JP");
	s.profiles[0].set_model(path.to_str().unwrap());
	s.renderers.truncate(1);
	s.renderers[0].profile_name = n.clone();
	let live = &mut s.renderers[0].live;
	live.outfit = Some(id.clone());
	live.outfits = vec![("base".into(), "元の姿".into()), (id.clone(), id.clone())];
	live.faces.clear();
	live.dials.clear();
	live.signs = None;
	let mut shot = |s: &AppState, step: &str, action: Option<Action>| {
		if matches!(step, "cached" | "live-end") {
			let mut times = Vec::new();
			for _ in 0..17 {
				let t = Instant::now();
				let _ = ui::render(&mut pixels, w, h, 1., &mut fonts, s);
				times.push(t.elapsed().as_micros());
			}
			times.sort();
			println!("BENCH {step} {} {}", times[8], times[15]);
		}
		let out = ui::render(&mut pixels, w, h, 1., &mut fonts, s);
		if let Some(a) = action {
			let rect = out
				.hits
				.iter()
				.find(|(act, _)| *act == a)
				.unwrap_or_else(|| panic!("missing {a:?}"))
				.1;
			let (x, mut y) = rect.center();
			if matches!(a, Fit(Op::Test(_))) {
				y = rect.y + 16.
			}
			assert_eq!(out.hits.iter().rev().find(|(_, r)| r.contains(x, y)).unwrap().0, a);
			println!("HIT {step} {x} {y}");
		}
		save_rgb_png(&dir.join(format!("{n}-{step}.png")), &pixels, w, h).unwrap()
	};
	let open = |s: &mut AppState| {
		s.apply(Action::OpenFit);
		let room = s.fitting.as_mut().unwrap();
		while !room.tick(Instant::now()) {
			std::thread::sleep(Duration::from_millis(15))
		}
		assert!(room.error.is_none(), "{:?}", room.error);
	};
	open(&mut s);
	let ed = s.fitting.as_mut().unwrap().editor.as_mut().unwrap();
	s.stage.actors.entry(1).or_default().show(ed.picture.clone());
	let room = s.fitting.take();
	shot(&s, "stage", Some(Action::OpenFit));
	s.fitting = room;
	shot(&s, "entry", Some(Fit(Op::Pick)));
	let ed = s.fitting.as_mut().unwrap().editor.as_mut().unwrap();
	let x: f32 = std::env::var("UNA_FIT_X").unwrap().parse().unwrap();
	let y: f32 = std::env::var("UNA_FIT_Y").unwrap().parse().unwrap();
	ed.pick(x, y);
	for &i in ed.list.iter().take(8) {
		let k = ed.key(i);
		println!("MATCH {i} {:?} {} {} {} {}", k.kind, k.node, k.name, k.label, k.auto)
	}
	let label = std::env::var("UNA_FIT_LABEL").unwrap();
	let key = *ed
		.list
		.iter()
		.take(3)
		.find(|&&i| ed.key(i).label == label)
		.expect("not in top three");
	assert_eq!(
		ed.key(key).kind,
		if std::env::var("UNA_FIT_KIND").unwrap() == "cloth" {
			Kind::Cloth
		} else {
			Kind::Body
		}
	);
	let v = ed.values[key];
	let to = if v == 0 { 100 } else { 0 };
	shot(&s, "pick", Some(Fit(Op::Zoom)));
	s.apply(Fit(Op::Zoom));
	shot(&s, "zoom", Some(Fit(Op::Test(key))));
	let room = s.fitting.as_mut().unwrap();
	let ed = room.editor.as_mut().unwrap();
	let before = ed.picture.rgba.clone();
	ed.hover(Some(Fit(Op::Test(key))));
	shot(&s, "light", None);
	assert!(s.fitting.as_mut().unwrap().tick(Instant::now() + Duration::from_secs(1)));
	shot(&s, "trial", Some(Fit(Op::Set(key, to))));
	let ed = s.fitting.as_mut().unwrap().editor.as_mut().unwrap();
	let trial = ed.picture.rgba.clone();
	assert!(trial != before);
	ed.hover(None);
	assert!(ed.picture.rgba == before);
	assert!(!ed.dirty());
	shot(&s, "leave", None);
	s.apply(Fit(Op::Set(key, to)));
	assert!(s.fitting.as_ref().unwrap().editor.as_ref().unwrap().picture.rgba == trial);
	shot(&s, "edit", Some(Fit(Op::Undo)));
	for (op, step) in [
		(Op::Compare, "compare"),
		(Op::Compare, "after"),
		(Op::Turn, "angle"),
		(Op::Front, "front"),
	] {
		s.apply(Fit(op));
		shot(&s, step, None);
	}
	s.apply(Fit(Op::Undo));
	shot(&s, "undo", Some(Fit(Op::Redo)));
	s.apply(Fit(Op::Redo));
	s.leave_for_update();
	assert!(!s.exit_now && s.fitting.as_ref().unwrap().confirm);
	shot(&s, "guard", Some(Fit(Op::Back)));
	s.apply(Fit(Op::Back));
	shot(&s, "again", Some(Fit(Op::Save)));
	s.apply(Fit(Op::Save));
	assert!(!s.fitting.as_ref().unwrap().editor.as_ref().unwrap().dirty());
	shot(&s, "save", Some(Fit(Op::Back)));
	let Some(BackendCmd::SendControl { id: actor, command }) = s.pending_cmds.pop() else {
		panic!("missing fitting command")
	};
	let request = command.json();
	assert_eq!(request["command"], "refresh_fit");
	assert_eq!(request["set_id"], id);
	let ticket = request["ticket"].as_u64().unwrap();
	s.handle_backend_event(BackendEvent::FitApplied {
		id: actor,
		ticket: ticket + 1,
		ok: true,
	});
	assert!(!s.fitting.as_ref().unwrap().live);
	if std::env::var_os("UNA_FIT_CAPTURE").is_some() {
		let tmp = dir.join("pending.json");
		std::fs::write(&tmp, request.to_string()).unwrap();
		std::fs::rename(tmp, dir.join("request.json")).unwrap();
		let start = Instant::now();
		while !dir.join("done").is_file() {
			assert!(start.elapsed() < Duration::from_secs(90));
			std::thread::sleep(Duration::from_millis(80));
		}
		s.handle_backend_event(BackendEvent::FitApplied {
			id: actor,
			ticket,
			ok: true,
		});
		assert!(s.fitting.as_ref().unwrap().live);
		shot(&s, "waiting", None);
		let replay = std::env::var_os("UNA_FIT_LENS").is_some();
		let frames: &[&str] = if replay {
			&["frame0", "frame1", "frame2"]
		} else {
			&["after", "195", "210", "225", "180"]
		};
		for &name in frames {
			let im = image::open(dir.join(format!("{name}.png"))).unwrap().into_rgba8();
			let size = im.dimensions();
			let pic = crate::picture::Picture {
				canvas: size,
				origin: (0, 0),
				size,
				rgba: im.into_raw(),
			};
			s.handle_backend_event(BackendEvent::Picture {
				id: actor,
				slot: std::sync::Arc::new(std::sync::Mutex::new(Some(pic))),
			});
			shot(&s, &format!("live-{name}"), Some(Fit(Op::Live)));
			if replay {
				let original = s.stage.actors[&actor].picture.as_ref().unwrap().clone();
				let count = s.pending_cmds.len();
				if name == "frame0" {
					assert_eq!(s.fitting.as_ref().unwrap().lens.level, 2);
					for (level, step) in [(1, "whole"), (4, "detail"), (6, "close")] {
						s.apply(Fit(Op::Magnify(level)));
						shot(&s, step, Some(Fit(Op::Magnify(level))));
					}
					shot(&s, "map", Some(Fit(Op::Overview)));
					let aspect = original.size.0 as f32 / original.size.1 as f32;
					let (mx, my) = match n.as_str() {
						"Blanca" => (0.20, 0.47),
						"Dr.USAGI" => (0.56, 0.64),
						"Mizuki" => (0.61, 0.94),
						_ => (0.61, 0.72),
					};
					s.fitting.as_mut().unwrap().lens.locate(mx, my, aspect);
					shot(&s, "inspect", Some(Fit(Op::Locate)));
					if std::env::var_os("UNA_FIT_PROOF").is_some() {
						let start = Instant::now();
						s.apply(Fit(Op::Proof));
						shot(&s, "pending", Some(Fit(Op::Proof)));
						while s.fitting.as_ref().unwrap().proof.busy() {
							s.fitting.as_mut().unwrap().tick(Instant::now());
							std::thread::sleep(Duration::from_millis(10));
						}
						let elapsed = start.elapsed();
						let pic = s.fitting.as_ref().unwrap().proof.picture().expect("missing proof");
						println!(
							"PROOF {} {} {} {} {}",
							elapsed.as_millis(),
							pic.size.0,
							pic.size.1,
							original.size.0,
							original.size.1
						);
						shot(&s, "proof", Some(Fit(Op::Proof)));
						for (level, step) in [(1, "hp-full"), (2, "hp-two"), (4, "hp-four"), (6, "hp-six")] {
							s.apply(Fit(Op::Magnify(level)));
							while s.fitting.as_ref().unwrap().proof.busy() {
								s.fitting.as_mut().unwrap().tick(Instant::now());
								std::thread::sleep(Duration::from_millis(2));
							}
							shot(&s, step, Some(Fit(Op::Magnify(level))));
						}
						let original_tile = s.fitting.as_ref().unwrap().proof.tile.clone().unwrap();
						for i in 1..=12 {
							let now = Instant::now();
							s.apply(Fit(Op::Orbit(30)));
							while s.fitting.as_ref().unwrap().proof.busy() {
								s.fitting.as_mut().unwrap().tick(Instant::now());
								std::thread::sleep(Duration::from_millis(2));
							}
							println!("ORBIT {i} {}", now.elapsed().as_millis());
							assert!(s.fitting.as_ref().unwrap().proof.visible);
							shot(&s, &format!("orbit{i}"), Some(Fit(Op::Orbit(30))));
						}
						assert!(s.fitting.as_ref().unwrap().proof.tile.as_ref() == Some(&original_tile));
						let room = s.fitting.as_mut().unwrap();
						let saved = room.lens;
						for _ in 0..4 {
							room.proof.track = false;
							room.lens.pan(0., -1., 1.);
							room.proof.update(room.lens);
						}
						while room.proof.busy() {
							room.tick(Instant::now());
							std::thread::sleep(Duration::from_millis(2));
						}
						shot(&s, "shift", Some(Fit(Op::Overview)));
						let room = s.fitting.as_mut().unwrap();
						room.lens = saved;
						room.proof.update(saved);
						while room.proof.busy() {
							room.tick(Instant::now());
							std::thread::sleep(Duration::from_millis(2));
						}
						assert!(room.proof.tile.as_ref() == Some(&original_tile));
						let path = un_avatar_core::fitting::file(
							&un_avatar_core::fitting::root().unwrap().join(request["model"].as_str().unwrap()),
							&id,
						);
						assert!(path.starts_with(&dir));
						let bytes = std::fs::read(&path).unwrap();
						let mut cleared: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
						cleared["values"] = serde_json::json!({});
						std::fs::write(&path, cleared.to_string()).unwrap();
						room.proof.leave();
						s.apply(Fit(Op::Proof));
						while s.fitting.as_ref().unwrap().proof.busy() {
							s.fitting.as_mut().unwrap().tick(Instant::now());
							std::thread::sleep(Duration::from_millis(2));
						}
						std::fs::write(&path, bytes).unwrap();
						let room = s.fitting.as_mut().unwrap();
						assert!(room.proof.visible);
						let changed = room.proof.tile.as_ref() != Some(&original_tile);
						println!("CHANGED {changed}");
						shot(&s, "cleared", Some(Fit(Op::Proof)));
						let room = s.fitting.as_mut().unwrap();
						let now = Instant::now();
						room.proof.leave();
						room.lens.level = 6;
						s.apply(Fit(Op::Proof));
						while s.fitting.as_ref().unwrap().proof.busy() {
							s.fitting.as_mut().unwrap().tick(Instant::now());
							std::thread::sleep(Duration::from_millis(2));
						}
						println!("WARM {}", now.elapsed().as_millis());
						assert!(s.fitting.as_ref().unwrap().proof.tile.as_ref() == Some(&original_tile));
						shot(&s, "warm", Some(Fit(Op::Proof)));
						for (mode, step) in [("live", "back-live"), ("proof", "cached"), ("live", "live-end")] {
							s.apply(Fit(Op::Proof));
							assert_eq!(s.fitting.as_ref().unwrap().proof.visible, mode == "proof");
							assert!(!s.fitting.as_ref().unwrap().proof.busy());
							shot(&s, step, Some(Fit(Op::Proof)));
						}
					}
					s.fitting.as_mut().unwrap().lens.pan(0., -1., aspect);
					shot(&s, "pan", Some(Fit(Op::Locate)));
					s.apply(Fit(Op::Locate));
					assert_eq!(s.fitting.as_ref().unwrap().lens.level, 2);
					shot(&s, "located", Some(Fit(Op::Live)));
					s.apply(Fit(Op::Magnify(4)));
				}
				assert_eq!(s.pending_cmds.len(), count);
				assert_eq!(&original, s.stage.actors[&actor].picture.as_ref().unwrap());
			}
		}
		s.apply(Fit(Op::Live));
		shot(&s, "return", Some(Fit(Op::Live)));
		if replay {
			return;
		}
	} else {
		s.handle_backend_event(BackendEvent::FitApplied {
			id: actor,
			ticket,
			ok: false,
		});
		shot(&s, "failed", Some(Fit(Op::Save)));
	}
	s.apply(Fit(Op::Back));
	assert!(s.fitting.is_none());
	let restart = store_record(&dir, &path, &id);
	assert!(!restart.is_empty());
	open(&mut s);
	let ed = s.fitting.as_mut().unwrap().editor.as_mut().unwrap();
	assert_eq!(ed.values[key], to);
	ed.pick(x, y);
	shot(&s, "reopen", None);
	s.apply(Fit(Op::Reset));
	s.apply(Fit(Op::Save));
	s.apply(Fit(Op::Back));
	open(&mut s);
	assert_eq!(s.fitting.as_ref().unwrap().editor.as_ref().unwrap().values[key], v);
	shot(&s, "reset", None);
}
fn store_record(dir: &Path, path: &Path, id: &str) -> un_avatar_core::fitting::Values {
	use un_avatar_core::fitting as store;
	let root = store::root().unwrap();
	assert!(root.starts_with(dir));
	let folder = store::folder(&root, &std::fs::read(path).unwrap());
	assert!(store::read(&folder, "base").unwrap().is_empty());
	std::fs::copy(store::file(&folder, id), dir.join("transfer.json")).unwrap();
	store::read(&folder, id).unwrap()
}
