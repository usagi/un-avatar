use super::*;
use std::time::Duration;

fn devices(change: impl FnOnce(&mut Config)) -> Devices {
	let mut config = Config {
		keyboard: true,
		..Default::default()
	};
	change(&mut config);
	let mut devices = Devices::default();
	devices.configure(config);
	devices
}

fn run(devices: &mut Devices, seconds: f32) {
	let from = devices.start + Duration::from_secs_f32(devices.clock);
	for i in 1..=(seconds * 60.) as u32 {
		devices.step(from + Duration::from_secs_f32(i as f32 / 60.));
	}
}

fn lit(devices: &Devices) -> Vec<KeyCode> {
	(0..KEYS)
		.filter(|i| devices.press[*i] > 0.5)
		.map(|i| devices.keys[i].code)
		.collect()
}

#[test]
fn nothing_is_read_until_a_device_is_chosen() {
	assert!(!Devices::default().listens() && !Devices::default().active());
	assert!(!devices(|c| (c.keyboard, c.gamepad) = (false, true)).listens());
	let mut d = devices(|c| (c.keyboard, c.mouse) = (false, true));
	d.key(KeyCode::KeyA, true);
	assert!(d.held.is_empty());
}

#[test]
fn shuffled_keys_say_nothing_about_the_real_ones() {
	let mut d = devices(|_| {});
	let mut seen = [0; KEYS];
	for _ in 0..20_000 {
		d.key(KeyCode::KeyA, true);
		seen[d.held[0].1] += 1;
		d.key(KeyCode::KeyA, false);
		assert!(d.held.is_empty());
	}
	for (key, n) in d.keys.iter().zip(seen) {
		// 40 個のキーに同じくらいずつ。
		assert!(if key.plain { (380..620).contains(&n) } else { n == 0 }, "{:?} {n}", key.code);
	}
	assert_eq!(d.keys.iter().filter(|k| k.plain).count(), 40);
}

#[test]
fn plain_keys_light_where_they_are_and_go_out() {
	let mut d = devices(|c| c.shuffle = false);
	for (real, shown) in [
		(KeyCode::KeyW, KeyCode::KeyW),
		(KeyCode::Numpad5, KeyCode::Digit5),
		(KeyCode::IntlRo, KeyCode::ShiftRight),
	] {
		d.key(real, true);
		run(&mut d, 0.1);
		assert_eq!(lit(&d), [shown]);
		// 押し続けても1つのまま。
		d.key(real, true);
		assert_eq!(d.held.len(), 1);
		d.key(real, false);
		run(&mut d, 0.4);
		assert!(lit(&d).is_empty());
	}
	d.key(KeyCode::KeyW, true);
	run(&mut d, FORGET + 0.5);
	assert!(d.held.is_empty(), "a release that never came");
}

#[test]
fn a_pause_forgets_what_is_held_and_hears_nothing() {
	let mut d = devices(|c| (c.mouse, c.shuffle) = (true, false));
	d.key(KeyCode::KeyA, true);
	assert!(d.pause() && d.held.is_empty() && !d.listens() && d.active());
	d.key(KeyCode::KeyB, true);
	d.mouse_moved((50., 50.));
	d.mouse_button(1, true);
	assert!(d.held.is_empty() && d.mouse.goal == Vec2::ZERO && !d.mouse.held[0]);
	assert!(!d.pause() && d.listens());
}

#[test]
fn the_right_hand_goes_where_it_was_used_last() {
	let mut d = devices(|c| (c.mouse, c.shuffle) = (true, false));
	run(&mut d, 0.1);
	assert_eq!(d.reach().map(|r| r.unwrap().grip), [Grip::Tip(0), Grip::Palm]);
	d.key(KeyCode::KeyO, true);
	assert_eq!(d.reach()[1].unwrap().grip, Grip::Tip(2));
	run(&mut d, 0.1);
	d.mouse_moved((9., 0.));
	assert_eq!(d.reach()[1].unwrap().grip, Grip::Palm);
	// マウスを持つ間の混ぜた打鍵は、左手だけ。
	d.config.shuffle = true;
	for code in [KeyCode::KeyP, KeyCode::KeyL, KeyCode::KeyK, KeyCode::KeyM, KeyCode::KeyI] {
		d.key(code, true);
	}
	assert!(d.held.iter().skip(1).all(|(_, i, _)| d.keys[*i].hand == 0));
	// 机で動かす向きは、本人の右が -X。
	let near = |d: &Devices| d.reach()[1].unwrap().at.x;
	let before = near(&d);
	d.mouse_moved((300., 0.));
	run(&mut d, 0.2);
	assert!(near(&d) < before);
	d.mouse_moved((f64::NAN, 1.));
	d.mouse_moved((1e9, -1e9));
	assert!(d.mouse.goal.abs().max_element() <= 0.045);
}

#[test]
fn the_gamepad_takes_over_while_it_is_used() {
	let mut d = devices(|c| c.gamepad = true);
	d.key(KeyCode::KeyA, true);
	assert!(!d.reach()[0].unwrap().pad);
	run(&mut d, 0.1);
	let mut pad = Pad::default();
	pad.sticks[0] = Vec2::X;
	d.take_pad(pad);
	assert!(d.reach().iter().all(|r| r.is_some_and(|r| r.pad && r.thumb.is_some())));
	run(&mut d, 0.1);
	d.key(KeyCode::KeyB, true);
	assert!(!d.reach()[0].unwrap().pad);
}

#[test]
fn a_trial_shows_every_chosen_device_and_ends_clean() {
	let mut d = devices(|c| (c.mouse, c.gamepad) = (true, true));
	d.try_out();
	let (mut typed, mut moved, mut played) = (false, false, false);
	for _ in 0..(TRIAL as usize + 1) * 4 {
		run(&mut d, 0.25);
		typed |= !d.held.is_empty();
		moved |= d.mouse.at.length() > 0.02;
		played |= d.reach()[0].unwrap().pad;
	}
	assert!(typed && moved && played && d.trial.is_none());
	assert!(d.held.is_empty() && d.pad == Pad::default() && d.mouse.held == [false; 3]);
}

#[test]
fn the_ball_rolls_the_way_the_pointer_goes() {
	let mut d = devices(|c| (c.mouse, c.pointer) = (true, PointerShape::Trackball));
	let place = d.mouse_place();
	d.mouse_moved((100., 0.));
	run(&mut d, 1.);
	// 右へ動かすと、玉の上の面は本人の右 (-X) へ進む。台は動かない。
	assert!((d.mouse.ball * Vec3::Y).x < -0.1 && d.mouse_place() == place && d.mouse.goal == Vec2::ZERO);
	d.mouse.ball = Quat::IDENTITY;
	d.mouse_moved((0., 100.));
	run(&mut d, 1.);
	assert!((d.mouse.ball * Vec3::Y).z < -0.1 && d.mouse.ball.is_normalized());
	let hand = |d: &Devices| d.reach()[1].unwrap();
	assert_eq!(hand(&d).grip, Grip::Tip(0));
	let ball = d.mouse_place().transform_point3(BALL_AT);
	assert!((hand(&d).at.distance(ball) - BALL).abs() < 0.004);
	// 右のボタンで、親指が手前へ移る。
	let before = hand(&d).thumb.unwrap();
	d.mouse_button(3, true);
	run(&mut d, 0.3);
	assert!(hand(&d).thumb.unwrap().z < before.z - 0.02);
	let mut out = Vec::new();
	d.draw(Mat4::IDENTITY, &mut out);
	assert!(
		out.len() < 30_000 && out.iter().all(|v| v.position.iter().chain(&v.normal).all(|n| n.is_finite())),
		"{}",
		out.len()
	);
}

#[test]
fn drawn_devices_face_outwards_and_carry_the_opacity() {
	let mut d = devices(|c| (c.mouse, c.opacity) = (true, 0.4));
	run(&mut d, 0.5);
	let mut out = Vec::new();
	d.draw(Mat4::IDENTITY, &mut out);
	assert!(!out.is_empty() && out.len() % 3 == 0 && out.len() < 20_000, "{}", out.len());
	assert!(
		out.iter()
			.all(|v| (v.color[3] - 0.4).abs() < 1e-5 && v.position.iter().chain(&v.normal).all(|n| n.is_finite()))
	);
	let mut boxed = Vec::new();
	block(&mut boxed, Mat4::IDENTITY, Vec3::ZERO, Vec3::ONE, 0.1, [1.; 4]);
	assert!(boxed.iter().all(|v| Vec3::from(v.position).dot(Vec3::from(v.normal)) > 0.));
}
