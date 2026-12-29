use super::*;
use serde_json::json;

const HERE: Place = Place {
	position: Vec3::ZERO,
	rotation: Quat::IDENTITY,
	lossy: Vec3::ONE,
	local: Vec3::ONE,
};

/// 毎秒 `rate` 個、1 秒で消える粒に、設定を書き足した物。
fn system(rate: f32, main: Value, more: Value) -> System {
	let mut v = json!({
		"lengthInSec": 5, "looping": 1, "simulationSpeed": 1,
		"InitialModule": {"startLifetime": 1, "startSpeed": 1, "startSize": 1, "maxNumParticles": 100_000},
		"EmissionModule": {"rateOverTime": rate, "m_Bursts": []},
	});
	let join = |to: &mut Value, from: Value| to.as_object_mut().unwrap().extend(from.as_object().unwrap().clone());
	join(&mut v["InitialModule"], main);
	join(&mut v, more);
	System::read(&v).expect("system")
}

fn run(s: &mut System, seconds: f32, at: Place) {
	for _ in 0..(seconds * 50.).round() as usize {
		s.advance(0.02, at);
	}
}

fn spread(values: impl Iterator<Item = f32>) -> (f32, f32) {
	let all: Vec<f32> = values.collect();
	let mean = all.iter().sum::<f32>() / all.len() as f32;
	(
		mean,
		(all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32).sqrt(),
	)
}

fn near(a: Vec3, b: [f32; 3], slack: f32) {
	assert!((a - Vec3::from(b)).abs().max_element() < slack, "{a} should be {b:?}");
}

#[test]
fn particles_are_born_at_the_set_rate_and_die_in_time() {
	let mut s = system(200., json!({}), json!({}));
	run(&mut s, 0.5, HERE);
	assert!(s.particles.len().abs_diff(100) <= 2, "{}", s.particles.len());
	run(&mut s, 3., HERE);
	assert!(s.particles.len().abs_diff(200) <= 5, "{}", s.particles.len());
	assert!(
		s.shown().all(|p| (0. ..=1.).contains(&p.position.z)),
		"without a shape they fly forward at 1 m/s"
	);
	s.stop();
	assert!(s.is_empty());
	run(&mut s, 0.1, HERE);
	assert!(s.particles.len().abs_diff(20) <= 2, "shown again, it starts over");
}

#[test]
fn bursts_repeat_and_a_single_run_ends() {
	let bursts =
		json!({"rateOverTime": 0, "m_Bursts": [{"time": 0, "countCurve": 10, "cycleCount": 3, "repeatInterval": 0.2, "probability": 1}]});
	let mut s = system(0., json!({}), json!({"looping": 0, "lengthInSec": 1, "EmissionModule": bursts}));
	for (seconds, count) in [(0.1, 10), (0.2, 20), (0.2, 30), (3., 0)] {
		run(&mut s, seconds, HERE);
		assert_eq!(s.particles.len(), count);
	}
}

#[test]
fn values_are_fixed_or_follow_a_curve_or_differ_by_particle() {
	let size = |v: Value| {
		let mut s = system(2000., json!({"startSize": v}), json!({}));
		run(&mut s, 1., HERE);
		spread(s.shown().map(|p| p.size.x))
	};
	assert_eq!(size(json!(2)), (2., 0.));
	let (mean, wide) = size(json!({"between": [1, 3]}));
	assert!((mean - 2.).abs() < 0.05 && (wide - 0.577).abs() < 0.03, "{mean} {wide}");
	// 5 秒で 0 から 1 になる線の、始めの 1 秒。
	let (mean, _) = size(json!({"curve": [0, 1]}));
	assert!((mean - 0.1).abs() < 0.01, "{mean}");
	let mut s = system(100., json!({}), json!({"SizeModule": {"curve": {"curve": [0, 1]}}}));
	run(&mut s, 2., HERE);
	assert!(s.shown().all(|p| (p.size.x - p.age).abs() < 0.03), "the size grows with age");
}

#[test]
fn particles_in_world_space_stay_where_they_were_left() {
	for (world, left) in [(0, 10.), (1, 0.)] {
		let mut s = system(
			50.,
			json!({"startSpeed": 0, "startLifetime": 9}),
			json!({"moveWithTransform": world}),
		);
		run(&mut s, 0.2, HERE);
		s.advance(
			0.,
			Place {
				position: Vec3::X * 10.,
				..HERE
			},
		);
		assert!((s.shown().next().unwrap().position.x - left).abs() < 1e-4, "world {world}");
	}
}

#[test]
fn every_shape_stays_in_its_bounds_and_an_unknown_one_is_not_played() {
	let shape = |kind: i64| {
		json!({"ShapeModule": {"type": kind, "radius": {"value": 0.7}, "arc": {"value": 360}, "radiusThickness": 1, "angle": 25,
			"length": 3, "donutRadius": 0.2, "m_Scale": {"x": 1, "y": 1, "z": 1}}})
	};
	for (kind, most) in [
		(0, 0.7),
		(2, 0.7),
		(4, 0.7),
		(5, 0.87),
		(8, 3.8),
		(10, 0.7),
		(12, 0.7),
		(15, 0.87),
		(16, 0.87),
		(17, 0.9),
		(18, 0.71),
	] {
		let mut s = system(5000., json!({"startSpeed": 0}), shape(kind));
		run(&mut s, 0.4, HERE);
		let far = s.shown().map(|p| p.position.length()).fold(0., f32::max);
		assert!(far <= most + 0.01 && far > most * 0.85, "shape {kind}: {far} of {most}");
	}
	for kind in [6, 13, 14] {
		let v = json!({"InitialModule": {}, "ShapeModule": {"type": kind}});
		assert!(System::read(&v).is_none(), "shape {kind} needs a mesh that is not here");
	}
}

#[test]
fn noise_is_as_strong_as_in_unity() {
	let noise = json!({"strength": 1, "frequency": 0.5, "octaves": 1, "damping": 1, "scrollSpeed": 0});
	let shape = json!({"type": 5, "m_Scale": {"x": 20, "y": 20, "z": 20}});
	let mut s = system(5000., json!({"startSpeed": 0}), json!({"NoiseModule": noise, "ShapeModule": shape}));
	run(&mut s, 0.5, HERE);
	for axis in 0..3 {
		let (mean, wide) = spread(s.particles.iter().map(|p| (p.velocity + p.drift)[axis]));
		assert!(mean.abs() < 0.2 && (wide - 1.25).abs() < 0.2, "axis {axis}: {mean} {wide}");
	}
}

#[test]
fn a_trail_reaches_back_along_the_way_the_particle_came() {
	let trail = json!({"mode": 0, "ratio": 1, "lifetime": 0.5, "minVertexDistance": 0.1, "worldSpace": 0, "dieWithParticles": 1,
		"sizeAffectsWidth": 1, "widthOverTrail": 0.2});
	let mut s = system(
		0.,
		json!({"startSpeed": 2, "startLifetime": 9, "startSize": 0.5}),
		json!({"TrailModule": trail,
		"EmissionModule": {"rateOverTime": 0, "m_Bursts": [{"time": 0, "countCurve": 1, "cycleCount": 1, "probability": 1}]}}),
	);
	run(&mut s, 2., HERE);
	let ribbons = s.ribbons();
	let [ribbon] = &ribbons[..] else {
		panic!("{} trails", ribbons.len())
	};
	let (head, tail) = (ribbon.points[0], ribbon.points.last().unwrap());
	assert!((head.position.z - s.shown().next().unwrap().position.z).abs() < 1e-4);
	// 寿命 9 秒の半分だけ残るので、まだ出た所まで届いている。
	assert!(tail.position.z < 0.15 && ribbon.points.windows(2).all(|w| w[0].position.z >= w[1].position.z));
	assert!(ribbon.points.iter().all(|p| (p.width - 0.1).abs() < 1e-4));
}

/// 親の粒から、子の粒を出す。
fn feed(from: &mut System, to: &mut System, seconds: f32, at: [Place; 2]) {
	to.driven = true;
	for _ in 0..(seconds * 50.).round() as usize {
		from.advance(0.02, at[0]);
		to.advance(0.02, at[1]);
		let hosts = from.hosts();
		to.feed(0.02, &hosts, &from.subs()[0]);
	}
}

fn sub(kind: i64, inherits: u32) -> Value {
	json!({"SubModule": {"subEmitters": [{"emitter": "child", "type": kind, "properties": inherits, "emitProbability": 1}]}})
}

/// Unity 2022.3 で測った値。
#[test]
fn particles_from_a_particle_head_the_way_it_goes() {
	let turned = |x: f32, y: f32, z: f32| euler(Vec3::new(x, y, z) * std::f32::consts::PI / 180.);
	let parent = Place {
		rotation: turned(0., 30., 0.),
		..HERE
	};
	let child = Place {
		rotation: parent.rotation * turned(40., 20., 10.),
		..HERE
	};
	for (speed, want) in [(2., [0.413, -0.691, 0.593]), (0., [0.262, -0.643, 0.720])] {
		for world in [0, 1] {
			let mut from = system(100., json!({"startSpeed": speed}), sub(0, 0));
			let mut to = system(50., json!({}), json!({"moveWithTransform": world}));
			feed(&mut from, &mut to, 0.4, [parent, child]);
			assert!(to.particles.len() > 100);
			let v = to.particles[50].velocity;
			near(if world == 1 { v } else { child.rotation * v }, want, 0.002);
		}
	}
}

#[test]
fn a_dying_particle_leaves_others_that_take_after_it() {
	let mut from = system(
		100.,
		json!({"startLifetime": 0.3, "startSize": 0.5, "startColor": [1., 0.5, 0.25, 1.]}),
		sub(2, 3),
	);
	let burst = json!({"rateOverTime": 0, "m_Bursts": [{"time": 0, "countCurve": 5, "cycleCount": 1, "probability": 1}]});
	let mut to = system(
		0.,
		json!({"startSpeed": 0, "startLifetime": 9, "startSize": 0.4, "startColor": [0.5, 1., 1., 1.]}),
		json!({"EmissionModule": burst}),
	);
	feed(&mut from, &mut to, 0.26, [HERE; 2]);
	assert!(to.is_empty(), "nothing has died yet");
	feed(&mut from, &mut to, 0.54, [HERE; 2]);
	assert!(
		to.particles.len().abs_diff(250) <= 15 && to.particles.len() % 5 == 0,
		"{}",
		to.particles.len()
	);
	for p in to.shown() {
		assert_eq!((p.color, p.size.x), ([0.5, 0.5, 0.25, 1.], 0.2));
		assert!((p.position.z - 0.3).abs() < 0.03, "{}", p.position);
	}
}
