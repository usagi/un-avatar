use super::*;
use std::time::Duration;
use un_avatar_core::UnaSceneSnapshot;

/// 腰・両腕・手首を持つ体。`lowered` は、作られた時の腕の下げ具合（度）。`turned` は、骨の軸のねじれ。
/// 前を向くのは `facing` で回した +Z。
fn body(lowered: f32, turned: Quat, facing: f32) -> (UnaDocument, Vec<UnaSceneNode>) {
	let face = Quat::from_rotation_y(facing.to_radians());
	let mut doc = UnaDocument::default();
	let mut profile = un_avatar_skeleton::HumanoidProfile::default();
	let mut nodes: Vec<UnaSceneNode> = Vec::new();
	let mut worlds: Vec<Mat4> = Vec::new();
	let mut add = |name: &str, parent: Option<usize>, at: Vec3| {
		let world = Mat4::from_rotation_translation(turned, face * at);
		let local = parent.map_or(world, |p| worlds[p].inverse() * world);
		if let Some(p) = parent {
			let next = nodes.len();
			nodes[p].children.push(next);
		}
		profile.bone_node_indices.insert(name.to_string(), nodes.len());
		nodes.push(UnaSceneNode {
			name: Some(name.into()),
			source_node_id: None,
			resolved_node_id: None,
			visible: true,
			transform: local.to_cols_array(),
			children: vec![],
			mesh: None,
			skin: None,
			probe_anchor_node: None,
			local_bounds: None,
		});
		worlds.push(world);
		nodes.len() - 1
	};
	let hips = add("hips", None, Vec3::Y);
	let spine = add("spine", Some(hips), Vec3::Y * 1.2);
	for (side, sign) in [("left", 1.), ("right", -1.)] {
		let along = Quat::from_rotation_z(-sign * lowered.to_radians()) * Vec3::new(sign, 0., 0.);
		let from = Vec3::new(sign * 0.1, 1.4, 0.);
		let upper = add(&format!("{side}UpperArm"), Some(spine), from);
		let lower = add(&format!("{side}LowerArm"), Some(upper), from + along * 0.3);
		add(&format!("{side}Hand"), Some(lower), from + along * 0.6);
	}
	doc.humanoid_profile = Some(profile);
	doc.scene = Some(UnaSceneSnapshot {
		nodes: nodes.clone(),
		roots: vec![0],
		..Default::default()
	});
	(doc, nodes)
}

fn at(doc: &UnaDocument, name: &str) -> Vec3 {
	let scene = doc.scene.as_ref().unwrap();
	let parents = scene_parent_indices(scene);
	let node = doc.humanoid_profile.as_ref().unwrap().bone_node_indices[name];
	let path = std::iter::successors(Some(node), |i| parents[*i]);
	path.fold(Mat4::IDENTITY, |m, i| Mat4::from_cols_array(&scene.nodes[i].transform) * m)
		.w_axis
		.truncate()
}

/// 1コマ進める。
fn draw(clips: &mut Clips, doc: &mut UnaDocument, rest: &[UnaSceneNode], now: Instant) {
	clips.restore(doc);
	if clips.step(now) {
		clips.lay(doc, rest, [None; 2]);
	}
}

fn run(clips: &mut Clips, doc: &mut UnaDocument, rest: &[UnaSceneNode], from: Instant, seconds: f32) -> Instant {
	(1..=(seconds * 60.) as u32)
		.map(|i| from + Duration::from_secs_f32(i as f32 / 60.))
		.inspect(|now| draw(clips, doc, rest, *now))
		.last()
		.unwrap()
}

#[test]
fn a_wave_looks_the_same_whatever_way_the_avatar_was_made() {
	let twist = Quat::from_euler(glam::EulerRot::XYZ, 0.7, -1.1, 0.4);
	for (lowered, turned, facing) in [
		(0., Quat::IDENTITY, 0.),
		(40., twist, 0.),
		(0., twist, 180.),
		(30., Quat::IDENTITY, 90.),
	] {
		let (mut doc, rest) = body(lowered, turned, facing);
		let mut clips = Clips::default();
		clips.play(Some("wave")).unwrap();
		let start = Instant::now();
		draw(&mut clips, &mut doc, &rest, start);
		run(&mut clips, &mut doc, &rest, start, 1.);
		let back = Quat::from_rotation_y(-facing.to_radians());
		let (elbow, hand) = (back * at(&doc, "rightLowerArm"), back * at(&doc, "rightHand"));
		// 右のひじは外側の下、手は、ひじの上。
		assert!(elbow.x < -0.25 && elbow.y < 1.3 && elbow.z > 0.03, "{lowered} {facing} {elbow}");
		assert!(
			hand.y > elbow.y + 0.25 && (hand.x - elbow.x).abs() < 0.15,
			"{lowered} {facing} {elbow} {hand}"
		);
		let left = back * at(&doc, "leftHand");
		let still = Vec3::new(0.1, 1.4, 0.) + Quat::from_rotation_z(-lowered.to_radians()) * Vec3::X * 0.6;
		assert!((left - still).length() < 1e-3);
	}
}

#[test]
fn the_motion_underneath_goes_on_after_it() {
	let (mut doc, rest) = body(0., Quat::IDENTITY, 0.);
	let before: Vec<_> = doc.scene.as_ref().unwrap().nodes.iter().map(|n| n.transform).collect();
	let mut clips = Clips::default();
	clips.play(Some("cheer")).unwrap();
	assert_eq!(clips.playing(), Some("cheer"));
	let mut now = Instant::now();
	draw(&mut clips, &mut doc, &rest, now);
	let (mut last, mut most, mut high) = (at(&doc, "leftHand"), 0f32, 0f32);
	for _ in 0..170 {
		now += Duration::from_millis(16);
		draw(&mut clips, &mut doc, &rest, now);
		let hand = at(&doc, "leftHand");
		(most, last, high) = (most.max(hand.distance(last)), hand, high.max(at(&doc, "hips").y));
	}
	assert!(most < 0.08 && (1.04..1.07).contains(&high), "{most} {high}");
	assert!(clips.playing().is_none() && !clips.active());
	let after: Vec<_> = doc.scene.as_ref().unwrap().nodes.iter().map(|n| n.transform).collect();
	assert_eq!(before, after);
}

#[test]
fn choosing_another_goes_over_without_dropping_the_arms() {
	let (mut doc, rest) = body(80., Quat::IDENTITY, 0.);
	let mut clips = Clips::default();
	clips.play(Some("wave")).unwrap();
	let start = Instant::now();
	draw(&mut clips, &mut doc, &rest, start);
	let mut now = run(&mut clips, &mut doc, &rest, start, 0.8);
	clips.play(Some("cheer")).unwrap();
	for _ in 0..55 {
		now += Duration::from_millis(16);
		draw(&mut clips, &mut doc, &rest, now);
		assert!(at(&doc, "rightHand").y > 1.4);
	}
	assert_eq!((clips.playing(), clips.layers.len()), (Some("cheer"), 1));
	// 同じ物をもう一度選ぶと、止まる。
	clips.play(Some("cheer")).unwrap();
	assert_eq!(clips.playing(), None);
	run(&mut clips, &mut doc, &rest, now, 0.6);
	assert!(!clips.active() && at(&doc, "rightHand").y < 1.);
	assert!(clips.play(Some("nothing")).is_err());
}

fn put(clips: &mut Clips, id: &str, clip: Clip, repeat: bool) {
	let file = ClipFile {
		id: id.into(),
		path: "a.vrma".into(),
		repeat,
	};
	clips.files.push(Entry {
		file,
		stored: Stored::Ready(Arc::new(clip)),
	});
}

#[test]
fn poses_stay_and_loops_close_their_seam() {
	let (mut doc, rest) = body(0., Quat::IDENTITY, 0.);
	let turn = |z: f32| Quat::from_rotation_z(z.to_radians());
	let arm = |times: Vec<f32>, values: Vec<Quat>| Clip {
		seconds: *times.last().unwrap(),
		bones: vec![BoneTrack {
			bone: 16,
			before: Quat::IDENTITY,
			track: Track {
				ease: Ease::Linear,
				times,
				values,
			},
			after: Quat::IDENTITY,
		}],
		..Default::default()
	};
	assert_eq!(HUMAN_BONES[16].0, "leftUpperArm");
	let mut clips = Clips::default();
	put(&mut clips, "pose", arm(vec![0.], vec![turn(-60.)]), false);
	put(&mut clips, "dance", arm(vec![0., 2.], vec![turn(-60.), turn(30.)]), true);
	clips.play(Some("pose")).unwrap();
	let start = Instant::now();
	draw(&mut clips, &mut doc, &rest, start);
	let mut now = run(&mut clips, &mut doc, &rest, start, 5.);
	let held = at(&doc, "leftHand");
	assert!(clips.playing() == Some("pose") && held.y < 1.);
	clips.play(Some("dance")).unwrap();
	let mut last = held;
	for _ in 0..400 {
		now += Duration::from_millis(16);
		draw(&mut clips, &mut doc, &rest, now);
		let hand = at(&doc, "leftHand");
		assert!(hand.distance(last) < 0.09, "{}", hand.distance(last));
		last = hand;
	}
	assert_eq!(clips.playing(), Some("dance"));
	// 一覧から外すと、止まる。
	clips.set_files(vec![]);
	run(&mut clips, &mut doc, &rest, now, 0.6);
	assert!(!clips.active());
}

#[test]
fn faces_rise_with_it_and_return() {
	let (mut doc, rest) = body(0., Quat::IDENTITY, 0.);
	doc.expression_weights
		.get_or_insert_default()
		.preset_weights
		.insert("smile".into(), 0.2);
	let mut clips = Clips::default();
	let track = |v: f32| Track {
		ease: Ease::Linear,
		times: vec![0., 1.],
		values: vec![v, v],
	};
	let clip = Clip {
		seconds: 1.,
		faces: vec![("smile".into(), track(1.)), ("wink".into(), track(0.5))],
		..Default::default()
	};
	put(&mut clips, "face", clip, false);
	clips.play(Some("face")).unwrap();
	let start = Instant::now();
	let mut most = 0f32;
	for i in 0..120 {
		clips.restore(&mut doc);
		let weights = &doc.expression_weights.as_ref().unwrap().preset_weights;
		assert_eq!((weights["smile"], weights.get("wink")), (0.2, None));
		if clips.step(start + Duration::from_millis(16 * i)) {
			for face in clips.lay(&mut doc, &rest, [None; 2]) {
				clips.face(&mut doc, face, [None; 2], |doc, frame| {
					for e in frame.face.unwrap().expressions {
						doc.expression_weights.as_mut().unwrap().preset_weights.insert(e.name, e.value);
					}
				});
			}
			most = most.max(doc.expression_weights.as_ref().unwrap().preset_weights["wink"]);
		}
	}
	assert!((most - 0.5).abs() < 1e-4 && !clips.active());
}

#[test]
fn a_missing_file_is_told_and_not_played() {
	let mut clips = Clips::default();
	clips.set_files(vec![ClipFile {
		id: "vrma:a".into(),
		path: "Z:/no such file.vrma".into(),
		repeat: false,
	}]);
	clips.play(Some("vrma:a")).unwrap();
	while clips.failed().is_empty() {
		clips.step(Instant::now());
		std::thread::sleep(Duration::from_millis(5));
	}
	assert!(clips.playing().is_none() && clips.play(Some("vrma:a")).is_err());
}
