use super::*;
use serde_json::json;
use un_avatar_core::{UnaSceneNode, UnaUnavatarExtension};
use un_motion_frame::{FingerPose, Quatf, TransformSample};

/// 曲がりは度。指ごとに、関節へ割り振る。
fn hand(left: bool, thumb: f32, bent: [f32; 4], wide: f32) -> HandMotion {
	let side = if left { 1. } else { -1. };
	let joint = |q: Quat| TransformSample {
		translation: None,
		rotation: Some(Quatf {
			x: q.x,
			y: q.y,
			z: q.z,
			w: q.w,
		}),
		scale: None,
		linear_velocity: None,
		angular_velocity: None,
	};
	let yaw = [wide * 0.5, 0., -wide * 0.2, -wide * 0.5];
	let mut fingers = vec![FingerPose {
		finger: Finger::Thumb,
		joints: [side * -25., side * thumb * 0.5, side * thumb * 0.5]
			.map(|d: f32| joint(Quat::from_rotation_y(d.to_radians())))
			.into(),
		confidence: 1.,
	}];
	for (i, finger) in [Finger::Index, Finger::Middle, Finger::Ring, Finger::Little]
		.into_iter()
		.enumerate()
	{
		let bend = |part: f32| Quat::from_rotation_z((side * bent[i] * part).to_radians());
		let first = Quat::from_rotation_y(yaw[i].to_radians()) * bend(0.34);
		fingers.push(FingerPose {
			finger,
			joints: vec![joint(first), joint(bend(0.44)), joint(bend(0.22))],
			confidence: 1.,
		});
	}
	HandMotion {
		tracking_state: TrackingState::Valid,
		confidence: 1.,
		wrist: None,
		fingers,
	}
}

const SHAPES: [(u8, f32, [f32; 4], f32); 8] = [
	(NONE, 40., [12., 14., 18., 20.], 6.),
	(FIST, 110., [170., 175., 175., 165.], 0.),
	(OPEN, 20., [2., 3., 4., 6.], 28.),
	(POINT, 100., [5., 160., 165., 150.], 0.),
	(VICTORY, 100., [5., 6., 140., 130.], 16.),
	(ROCK, 60., [5., 150., 150., 20.], 10.),
	(GUN, 20., [5., 160., 165., 150.], 0.),
	(THUMB_UP, 15., [160., 170., 170., 160.], 0.),
];

fn ms(at: u64) -> Duration {
	Duration::from_millis(at)
}

#[test]
fn eight_shapes_are_told_apart_on_both_hands() {
	for left in [true, false] {
		for (sign, thumb, bent, wide) in SHAPES {
			let (mut h, start) = (Hand::default(), Instant::now());
			for i in 0..30 {
				h.read(&hand(left, thumb, bent, wide), start + ms(i * 16));
				h.settle(start + ms(i * 16));
			}
			assert_eq!(h.shown, sign, "left {left}, sign {sign}");
		}
	}
}

#[test]
fn a_sign_waits_for_the_hand_to_settle_and_ends_when_the_hand_is_lost() {
	let (mut h, start) = (Hand::default(), Instant::now());
	let (peace, fist) = (hand(true, 100., [5., 6., 140., 130.], 16.), hand(true, 110., [170.; 4], 0.));
	h.read(&fist, start);
	h.settle(start);
	h.read(&peace, start + ms(60));
	assert!(!h.settle(start + ms(150)), "passing through another shape shows nothing");
	h.read(&peace, start + ms(180));
	assert!(h.settle(start + ms(200)));
	assert_eq!(h.shown, VICTORY);
	// 見失った後に送られてくる「前の形」では、続けも変えもしない。
	let held = HandMotion {
		tracking_state: TrackingState::Recovering,
		..fist
	};
	h.read(&held, start + ms(400));
	assert!(!h.settle(start + ms(500)) && h.shown == VICTORY);
	assert!(h.settle(start + ms(700)));
	assert_eq!(h.shown, NONE);
}

#[test]
fn a_sender_without_fingers_makes_no_sign() {
	let (mut h, now) = (Hand::default(), Instant::now());
	let mut still = hand(true, 0., [0.; 4], 0.);
	for finger in &mut still.fingers {
		finger.joints.iter_mut().for_each(|j| {
			j.rotation = Some(Quatf {
				x: 0.,
				y: 0.,
				z: 0.,
				w: 1.,
			})
		});
	}
	h.read(&still, now);
	assert!(!h.settle(now + ms(900)) && h.shown == NONE && h.seen.is_none());
}

fn go(to: &str, conditions: &[(&str, &str, f32)], seconds: f32) -> Value {
	let conditions: Vec<_> = conditions
		.iter()
		.map(|(p, m, t)| json!({"parameter": p, "mode": m, "threshold": t}))
		.collect();
	json!({"destinationState": to, "conditions": conditions, "duration": seconds})
}

fn state(name: &str, values: &[(&str, f32)]) -> Value {
	let curves: Vec<_> = values
		.iter()
		.map(|(n, v)| json!({"path": "Face", "propertyName": format!("blendShape.{n}"), "lastValue": v}))
		.collect();
	json!({"name": name, "transitions": [], "motion": {"motionType": "AnimationClip", "curveBindings": curves}})
}

fn avatar(layers: Value) -> UnaDocument {
	let names = ["smile", "angry", "mouth", "vrc.blink"];
	// 1つ目の頂点がまぶた、2つ目が口。
	let moves = |eye: f32, mouth: f32| json!({"position_deltas": [[0., eye, 0.], [0., mouth, 0.]]});
	let mesh = serde_json::from_value(json!({
		"positions": [[0., 0., 0.], [0., -1., 0.]],
		"morph_targets": [moves(0.1, 0.1), moves(0.1, 0.), moves(0., 0.1), moves(0.1, 0.)],
		"morph_target_names": names, "default_morph_weights": [0., 0., 0.3, 0.],
	}));
	let mesh = mesh.expect("mesh");
	let node = |name: &str, children: Vec<usize>, mesh: Option<usize>| -> UnaSceneNode {
		let transform = glam::Mat4::IDENTITY.to_cols_array();
		serde_json::from_value(json!({"name": name, "transform": transform, "children": children, "mesh": mesh})).expect("node")
	};
	UnaDocument {
		scene: Some(UnaSceneSnapshot {
			nodes: vec![node("Avatar", vec![1], None), node("Face", vec![], Some(0))],
			roots: vec![0],
			meshes: vec![vec![mesh]],
			..Default::default()
		}),
		unavatar: Some(UnaUnavatarExtension {
			source: json!({
				"faceInputs": {"blink": {"path": "Face", "shape": "vrc.blink"}},
				"animator": {"menuDefaults": {"Set": 1.0}, "controllers": [{
					"source": "vrcDescriptor", "vrcLayerType": "FX", "motionBasePath": "",
					"parameters": [{"name": "Set", "type": "Int", "defaultInt": 0}, {"name": "Lock", "type": "Bool", "defaultBool": false}],
					"layers": layers,
				}]}
			}),
			spec_version: String::new(),
		}),
		..Default::default()
	}
}

fn hands_layer(side: &str, smile: f32) -> Value {
	json!({"name": side, "defaultWeight": 1, "defaultState": "Idle",
	"states": [state("Idle", &[]), state("Fist", &[("angry", 100.), ("mouth", 30.)]), state("Peace", &[("smile", smile)])],
	"anyStateTransitions": [
		go("Idle", &[(side, "Equals", 0.)], 0.1),
		go("Fist", &[(side, "Equals", 1.), ("Lock", "IfNot", 0.), ("Set", "Equals", 1.)], 0.1),
		go("Peace", &[(side, "Equals", 4.), ("Lock", "IfNot", 0.)], 0.1),
	]})
}

fn signs(doc: &UnaDocument, now: Instant) -> HandSigns {
	let mut s = HandSigns {
		enabled: true,
		..Default::default()
	};
	s.load(doc, &Arc::default(), now);
	s
}

fn show(s: &mut HandSigns, hands: [u8; 2], now: Instant, params: &Values) -> Values {
	for (hand, sign) in s.hands.iter_mut().zip(hands) {
		hand.shown = sign;
	}
	s.apply(now, params, None, None, &mut Default::default())
		.0
		.cloned()
		.unwrap_or_default()
}

fn key(name: &str) -> String {
	format!("Face\0{name}")
}

#[test]
fn a_sign_fades_the_avatars_own_face_in_and_out() {
	let start = Instant::now();
	let doc = avatar(json!([hands_layer("GestureLeft", 80.), hands_layer("GestureRight", 40.)]));
	let (mut s, none) = (signs(&doc, start), Values::new());
	assert!(s.status().available);
	assert!(
		show(&mut s, [0, 0], start, &none).is_empty(),
		"a resting hand leaves the face alone"
	);
	show(&mut s, [1, 0], start, &none);
	let half = show(&mut s, [1, 0], start + ms(50), &none);
	assert!((half[&key("angry")] - 0.5).abs() < 0.02 && s.fading, "{half:?}");
	let full = show(&mut s, [1, 0], start + ms(120), &none);
	assert_eq!(full[&key("angry")], 1.);
	assert!(
		!s.fading && !full.contains_key(&key("mouth")),
		"a value equal to the bare face is left to the motion: {full:?}"
	);
	assert_eq!(full[&key("vrc.blink")], 0., "tracked blinks stop while a sign owns the eyes");
	// 右手の段は後ろにあるので、同じ形では右が勝つ。
	show(&mut s, [4, 4], start + ms(200), &none);
	let both = show(&mut s, [4, 4], start + ms(400), &none);
	assert!(
		(both[&key("smile")] - 0.4).abs() < 1e-5 && !both.contains_key(&key("angry")),
		"{both:?}"
	);
	show(&mut s, [0, 0], start + ms(500), &none);
	assert!(show(&mut s, [0, 0], start + ms(700), &none).is_empty());
}

#[test]
fn menu_values_gate_signs_and_a_chosen_face_wins() {
	let start = Instant::now();
	let doc = avatar(json!([hands_layer("GestureLeft", 80.)]));
	let mut s = signs(&doc, start);
	// 表情の固定が入ると、手を変えても今の顔のまま。
	let locked = Values::from([("Lock".to_string(), 1.)]);
	assert!(show(&mut s, [1, 0], start, &locked).is_empty());
	let other = Values::from([("Set".to_string(), 0.)]);
	assert!(show(&mut s, [1, 0], start, &other).is_empty());
	let none = Values::new();
	show(&mut s, [1, 0], start, &none);
	assert!(!show(&mut s, [1, 0], start + ms(200), &none).is_empty());
	let chosen = Values::from([("happy".to_string(), 1.)]);
	assert!(
		s.apply(start + ms(200), &none, Some(&chosen), None, &mut Default::default())
			.0
			.is_none()
	);
	// 小物を替えて読み直しても、出している表情は続く。
	s.load(&doc, &Arc::default(), start + ms(210));
	assert_eq!(show(&mut s, [1, 0], start + ms(211), &none)[&key("angry")], 1.);
	s.set_enabled(false);
	assert!(s.apply(start + ms(220), &none, None, None, &mut Default::default()).0.is_none());
}

#[test]
fn layers_without_a_face_are_left_alone_and_exits_return_through_the_entry() {
	let start = Instant::now();
	let mut pen = hands_layer("GestureRight", 0.);
	pen["states"] = json!([state("Idle", &[]), state("Fist", &[]), state("Peace", &[])]);
	assert!(!signs(&avatar(json!([pen])), start).status().available);

	let mut fist = state("Fist", &[("angry", 100.)]);
	fist["trackingEyes"] = json!("Tracking");
	fist["transitions"] = json!([{"isExit": true, "destinationState": "", "duration": 0, "conditions": [{"parameter": "GestureLeft", "mode": "NotEqual", "threshold": 1}]}]);
	let layer = json!({"name": "Face", "defaultWeight": 1, "defaultState": "Idle", "anyStateTransitions": [],
		"states": [{"name": "Idle", "motion": null, "transitions": [
			{"isExit": true, "destinationState": "", "duration": 0, "conditions": [{"parameter": "GestureLeft", "mode": "NotEqual", "threshold": 0}]}]}, fist],
		"entryTransitions": [go("Fist", &[("GestureLeft", "Equals", 1.)], 0.)]});
	let (mut s, none) = (signs(&avatar(json!([layer])), start), Values::new());
	let shown = show(&mut s, [1, 0], start, &none);
	assert_eq!(shown, Values::from([(key("angry"), 1.)]), "the state leaves the eyes to tracking");
	assert!(show(&mut s, [2, 0], start, &none).is_empty());
}

#[test]
fn a_sign_that_only_lights_particles_leaves_the_face_alone() {
	let start = Instant::now();
	let mut layer = hands_layer("GestureLeft", 0.);
	let lit = |name: &str, on: u8| {
		json!({"name": name, "transitions": [], "motion": {"motionType": "AnimationClip",
			"curveBindings": [{"path": "Face", "propertyName": "m_IsActive", "lastValue": on}]}})
	};
	layer["states"] = json!([lit("Idle", 0), lit("Fist", 1), lit("Peace", 0)]);
	layer["anyStateTransitions"][1] = go("Fist", &[("GestureLeft", "Equals", 1.)], 0.);
	let mut doc = avatar(json!([layer]));
	let lights = |doc: &UnaDocument, sign: u8| {
		let (mut s, mut out) = (signs(doc, start), BTreeMap::new());
		s.hands[0].shown = sign;
		let (face, shown) = s.apply(start, &Values::new(), None, None, &mut out);
		assert!(face.is_none_or(|f| f.is_empty()) && !shown);
		out
	};
	assert!(lights(&doc, 1).is_empty(), "a part without particles is not followed");
	doc.scene.as_mut().unwrap().nodes[1].source_node_id = Some("face".into());
	doc.unavatar.as_mut().unwrap().source["particles"] = json!([{"nodeId": "face"}]);
	assert_eq!(lights(&doc, 1), BTreeMap::from([(1, true)]));
	assert_eq!(lights(&doc, 4), BTreeMap::from([(1, false)]));
	assert!(lights(&doc, 0).is_empty(), "at rest, the outfit decides");
}

#[test]
fn a_moving_mouth_plays_in_a_loop_and_leaves_blinks_alone() {
	let start = Instant::now();
	let mut layer = hands_layer("GestureLeft", 80.);
	layer["states"][1] = state("Fist", &[("mouth", 30.)]);
	layer["states"][1]["playCurves"] = json!({"seconds": 1., "loop": true,
		"curves": [{"path": "Face", "propertyName": "blendShape.mouth", "samples": [30, 90, 30]}]});
	layer["anyStateTransitions"][1]["duration"] = json!(0);
	let (mut s, none) = (signs(&avatar(json!([layer])), start), Values::new());
	show(&mut s, [1, 0], start, &none);
	for at in [500, 1500, 9500] {
		let shown = show(&mut s, [1, 0], start + ms(at), &none);
		assert!(
			s.fading && shown.len() == 1 && (shown[&key("mouth")] - 0.9).abs() < 0.01,
			"{shown:?}"
		);
	}
	let quarter = show(&mut s, [1, 0], start + ms(10_250), &none);
	assert!((quarter[&key("mouth")] - 0.6).abs() < 0.01);
}

#[test]
fn a_fist_behind_nested_blends_shows_the_unlocked_face() {
	let start = Instant::now();
	let mut layer = hands_layer("GestureLeft", 80.);
	let face = |at: f32, values: &[(&str, f32)]| {
		let mut clip = state("", values)["motion"].clone();
		clip["threshold"] = json!(at);
		clip
	};
	let blend = |by: &str, at: f32, children: Vec<Value>| json!({"motionType": "BlendTree", "blendType": "Simple1D", "blendParameter": by, "threshold": at, "children": children});
	layer["states"][1]["motion"] = blend(
		"Lock",
		0.,
		vec![
			blend(
				"GestureLeftWeight",
				0.,
				vec![face(0., &[("mouth", 30.)]), face(1., &[("angry", 100.)])],
			),
			face(1., &[("smile", 100.)]),
		],
	);
	layer["anyStateTransitions"][1] = go("Fist", &[("GestureLeft", "Equals", 1.)], 0.);
	let mut s = signs(&avatar(json!([layer])), start);
	let shown = |s: &mut HandSigns, lock: f32| show(s, [1, 0], start, &Values::from([("Lock".to_string(), lock)]));
	assert_eq!(shown(&mut s, 0.)[&key("angry")], 1.);
	assert!(!shown(&mut s, 0.).contains_key(&key("smile")));
	let half = shown(&mut s, 0.5);
	assert!(
		(half[&key("angry")] - 0.5).abs() < 1e-5 && (half[&key("smile")] - 0.5).abs() < 1e-5,
		"{half:?}"
	);
	assert_eq!(shown(&mut s, 1.)[&key("smile")], 1.);
}

#[test]
fn a_new_bare_face_is_taken_up_without_reading_the_effects_again() {
	let (start, none, owner) = (Instant::now(), Values::new(), Arc::default());
	let mut doc = avatar(json!([hands_layer("GestureLeft", 80.)]));
	let mut s = HandSigns {
		enabled: true,
		..Default::default()
	};
	s.load(&doc, &owner, start);
	show(&mut s, [1, 0], start, &none);
	assert!(!show(&mut s, [1, 0], start + ms(200), &none).contains_key(&key("mouth")));
	doc.scene.as_mut().unwrap().meshes[0][0].default_morph_weights[2] = 0.;
	s.load(&doc, &owner, start + ms(210));
	assert_eq!(show(&mut s, [1, 0], start + ms(211), &none)[&key("mouth")], 0.3);
}

#[test]
fn the_makers_faces_can_be_chosen_without_hands() {
	let start = Instant::now();
	let mut layers = [hands_layer("GestureLeft", 80.), hands_layer("GestureRight", 80.)];
	for layer in &mut layers {
		for (i, name) in ["Mizu_idle", "Mizu_angry", "Mizu_smile1"].iter().enumerate() {
			layer["states"][i]["motion"]["name"] = json!(name);
		}
		let mut sleep = state("Sleep", &[("vrc.blink", 100.)]);
		sleep["motion"]["name"] = json!("Mizu_sleep");
		layer["states"].as_array_mut().unwrap().push(sleep);
	}
	let doc = avatar(json!(layers));
	let mut s = signs(&doc, start);
	assert_eq!(
		s.faces().collect::<Vec<_>>(),
		["angry", "smile1", "sleep"],
		"one of each, without the avatar's own name"
	);
	let none = Values::new();
	s.set_enabled(false);
	assert!(show(&mut s, [0, 0], start, &none).is_empty());
	assert!(!s.due(start));

	assert!(s.choose(Some("smile1")));
	assert!(s.due(start));
	show(&mut s, [0, 0], start, &none);
	assert!(show(&mut s, [0, 0], start + ms(75), &none)[&key("smile")] < 0.5);
	assert_eq!(show(&mut s, [0, 0], start + ms(200), &none)[&key("smile")], 0.8);
	assert!(!s.due(start + ms(210)), "a face that has settled costs nothing");
	// 合図を入れて手を変えても、選んだ顔のまま。
	s.set_enabled(true);
	assert_eq!(show(&mut s, [1, 0], start + ms(300), &none)[&key("smile")], 0.8);
	assert!(show(&mut s, [1, 0], start + ms(500), &none).get(&key("angry")).is_none());
	// 読み直しても続く。
	s.load(&doc, &Arc::default(), start + ms(510));
	assert_eq!(show(&mut s, [1, 0], start + ms(700), &none)[&key("smile")], 0.8);
	// やめれば、いまの手の顔になる。
	assert!(!s.choose(None));
	show(&mut s, [1, 0], start + ms(800), &none);
	assert!(s.due(start + ms(810)));
	show(&mut s, [1, 0], start + ms(810), &none);
	assert_eq!(show(&mut s, [1, 0], start + ms(1000), &none)[&key("angry")], 1.);

	assert!(!s.choose(Some("happy")), "another avatar's face");
	s.choose(Some("sleep"));
	show(&mut s, [0, 0], start + ms(1100), &none);
	s.set_enabled(false);
	s.choose(None);
	show(&mut s, [0, 0], start + ms(1300), &none);
	assert!(show(&mut s, [0, 0], start + ms(1500), &none).is_empty());
	assert!(!s.due(start + ms(1510)));
}

#[test]
fn hands_rest_while_both_make_one_sign() {
	let start = Instant::now();
	let doc = avatar(json!([hands_layer("GestureLeft", 80.)]));
	let (mut s, none) = (signs(&doc, start), Values::new());
	show(&mut s, [1, 0], start, &none);
	assert!(!show(&mut s, [1, 0], start + ms(200), &none).is_empty());
	assert!(
		s.rest(true) && !s.rest(true) && s.due(start + ms(200)),
		"the face is drawn once more, to return"
	);
	assert_eq!(s.status().hands, [0, 0]);
	let shown = s.status().hands;
	show(&mut s, shown, start + ms(200), &none);
	assert!(show(&mut s, shown, start + ms(500), &none).is_empty());
	assert!(!s.rest(false));
}
