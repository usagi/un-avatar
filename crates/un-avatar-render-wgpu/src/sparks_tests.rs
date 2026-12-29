use super::*;
use serde_json::json;
use un_avatar_core::{UnaSceneNode, UnaUnavatarExtension};

fn view() -> View {
	View::new(Vec3::new(0., 1., -3.), Vec3::new(0., 1., 0.), 0.7, 1.)
}

fn particle(turn: f32) -> Shown {
	Shown {
		position: Vec3::Y,
		velocity: Vec3::X,
		size: Vec3::splat(0.2),
		scale: Vec3::ONE,
		turn: Vec3::new(0., 0., turn),
		color: [1.; 4],
		part: [0., 0., 1., 1.],
		mirror: Vec2::ONE,
		age: 0.,
	}
}

/// 描く時の座標で、面の4つの角。
fn corners(renderer: Value, p: &Shown) -> Vec<Vec3> {
	let mut out = Vec::new();
	Drawn::read(&renderer, "Quad")
		.unwrap()
		.points(p, &view(), Quat::IDENTITY, |at, _| out.push(mirrored(at)));
	out
}

#[test]
fn a_billboard_faces_the_viewer_with_its_front() {
	for turn in [0., 1., 2.5] {
		let c = corners(json!({"m_RenderMode": 0}), &particle(turn));
		assert!(
			c.iter()
				.all(|c| c.z.abs() < 1e-5 && ((*c - Vec3::Y).length() - 0.02f32.sqrt()).abs() < 1e-5),
			"{c:?}"
		);
		// 右回りを表として描く。右回りの面の法線は、見る側から遠ざかる。
		let away = (c[1] - c[0]).cross(c[2] - c[0]).dot(Vec3::Y - Vec3::new(0., 1., -3.));
		assert!(away > 0., "turn {turn}");
	}
}

#[test]
fn a_stretched_particle_trails_behind_its_motion() {
	let c = corners(
		json!({"m_RenderMode": 1, "m_LengthScale": 2, "m_VelocityScale": 0.5}),
		&particle(0.),
	);
	let (least, most) = c.iter().fold((f32::MAX, f32::MIN), |(a, b), c| (a.min(-c.x), b.max(-c.x)));
	assert!(
		most.abs() < 1e-5 && (least + 0.9).abs() < 1e-5,
		"2 × 0.2 m + 0.5 × 1 m/s, behind the particle: {least} {most}"
	);
}

#[test]
fn a_particle_never_covers_more_of_the_screen_than_allowed() {
	let wide = |most: f32| {
		let c = corners(
			json!({"m_MaxParticleSize": most}),
			&Shown {
				size: Vec3::splat(50.),
				..particle(0.)
			},
		);
		(c[0] - c[1]).length()
	};
	let whole = 2. * 3. * 0.35f32.tan();
	assert!((wide(0.5) - whole * 0.5).abs() < 1e-3 && (wide(0.1) - whole * 0.1).abs() < 1e-3);
}

#[test]
fn materials_choose_how_colors_are_mixed() {
	let look = |v: Value| Look::read(&v);
	let blend = |shader: &str, source: i64, target: i64| {
		look(json!({"material": 0, "shader": shader, "_SrcBlend": source, "_DstBlend": target})).map(|l| l.kind.blend)
	};
	for (shader, source, target, want) in [
		("Particles/Standard Unlit", 5, 10, Blend::Over),
		("Particles/Standard Unlit", 5, 1, Blend::Add),
		("Particles/Standard Unlit", 1, 10, Blend::Ready),
		("Particles/Standard Unlit", 1, 0, Blend::Solid),
		("Legacy Shaders/Particles/Additive", 1, 0, Blend::Add),
		("Legacy Shaders/Particles/Alpha Blended", 1, 0, Blend::Over),
		("Mobile/Particles/Additive", 1, 0, Blend::Add),
	] {
		assert!(blend(shader, source, target) == Some(want), "{shader} {source} {target}");
	}
	assert!(blend("Legacy Shaders/Particles/Multiply", 1, 0).is_none());
	assert!(look(json!({"material": 0, "shader": "Particles/Standard Unlit", "_DistortionEnabled": 1})).is_none());
	assert!(
		look(json!({"shader": "Particles/Standard Unlit"})).is_none(),
		"no material, nothing to draw"
	);
}

/// 通知簿が「出ない」と言う粒は出ず、ほかの粒は出る。
#[test]
fn the_report_agrees_with_what_is_drawn() {
	use un_avatar_core::fidelity::{Grade, particle};
	let mut lost = 0;
	for shape in 0..20 {
		for (mode, mesh) in [(0, ""), (4, "Quad"), (4, "Plane"), (4, "Sphere"), (4, "Cube"), (4, "")] {
			for (shader, distorts) in [
				("Particles/Standard Unlit", 0),
				("Particles/Standard Unlit", 1),
				("Legacy Shaders/Particles/Multiply", 0),
				("Mobile/Particles/Multiply", 0),
				("Legacy Shaders/Particles/~Additive-Multiply", 0),
				("UI/Unlit/Transparent", 0),
			] {
				let v = json!({"enabled": true, "mesh": mesh, "renderer": {"m_RenderMode": mode},
					"system": {"InitialModule": {}, "ShapeModule": {"type": shape}},
					"materials": [{"material": 0, "shader": shader, "_DistortionEnabled": distorts}]});
				let drawn = System::read(&v["system"]).is_some()
					&& Drawn::read(&v["renderer"], mesh).is_some()
					&& Look::read(&v["materials"][0]).is_some();
				let told = particle(&v).is_some_and(|(grade, ..)| grade == Grade::Lost);
				assert_ne!(drawn, told, "shape {shape}, mode {mode} {mesh}, {shader} {distorts}");
				lost += usize::from(told);
			}
		}
	}
	assert!(lost > 0);
}

fn document() -> UnaDocument {
	let node = |id: &str, children: &[usize]| -> UnaSceneNode {
		let transform = Mat4::IDENTITY.to_cols_array();
		serde_json::from_value(
			json!({"name": id, "source_node_id": id, "children": children, "visible": id != "hidden", "transform": transform}),
		)
		.unwrap()
	};
	let emitter = |id: &str, rate: f32, subs: Value| {
		json!({"nodeId": id, "path": id, "enabled": true, "renderer": {"m_RenderMode": 0}, "mesh": "",
			"materials": [{"material": 0, "shader": "Particles/Standard Unlit", "_SrcBlend": 5, "_DstBlend": 10}, null],
			"system": {"looping": 1, "lengthInSec": 5, "SubModule": {"subEmitters": subs}, "EmissionModule": {"rateOverTime": rate},
				"InitialModule": {"startLifetime": 1, "startSpeed": 1, "startSize": 0.1}}})
	};
	let feeds = json!([{"emitter": "child", "type": 0, "properties": 0, "emitProbability": 1}]);
	UnaDocument {
		scene: Some(UnaSceneSnapshot {
			nodes: vec![node("root", &[1]), node("hidden", &[2]), node("parent", &[3]), node("child", &[])],
			roots: vec![0],
			..Default::default()
		}),
		unavatar: Some(UnaUnavatarExtension {
			source: json!({"particles": [emitter("child", 20., json!([])), emitter("parent", 50., feeds), emitter("gone", 50., json!([]))]}),
			spec_version: String::new(),
		}),
		..Default::default()
	}
}

#[test]
fn a_sign_lights_hidden_particles_and_puts_them_out() {
	let (doc, owner, world) = (document(), Arc::default(), [Mat4::IDENTITY; 4]);
	let scene = doc.scene.as_ref().unwrap();
	let mut s = Sparks::default();
	s.load(&doc, &owner);
	assert_eq!(
		(s.emitters.len(), s.feeds.len(), s.waits()),
		(2, 1, true),
		"a part that is not in the scene is left out"
	);
	let play = |s: &mut Sparks| {
		(0..30).for_each(|_| s.step(1. / 60., &world));
		(s.vertices.clear(), s.indices.clear(), s.draws.clear());
		s.build(&world, &view());
		s.emitters.iter().map(|e| e.system.shown().count()).collect::<Vec<_>>()
	};
	s.see(scene);
	assert_eq!(play(&mut s), [0, 0]);
	assert!(!s.waits() && s.draws.is_empty());
	s.signs.insert(1, true);
	assert!(s.waits());
	s.see(scene);
	let counts = play(&mut s);
	// 子は自分では出さず、親の粒からだけ出る。
	assert!(counts[1].abs_diff(25) <= 1 && counts[0] > 60, "{counts:?}");
	assert_eq!(
		(s.draws.len(), s.vertices.len(), s.indices.len()),
		(2, (counts[0] + counts[1]) * 4, (counts[0] + counts[1]) * 6)
	);
	s.signs.clear();
	s.see(scene);
	assert_eq!(play(&mut s), [0, 0]);
	assert!(s.draws.is_empty());
}

#[test]
fn particle_atlas_uses_the_attachment_limit_and_never_exceeds_the_device() {
	let image = || un_avatar_core::UnaImageRgba {
		width: 6144,
		height: 8,
		pixel_format: un_avatar_core::UnaImagePixelFormat::R8G8B8A8,
		pixels: vec![255; 6144 * 8 * 4],
	};
	let mut sparks = Sparks::default();
	for (requested, device, expected) in [
		(None, 8192, (6144, 8)),
		(Some(8192), 4096, (3072, 4)),
		(Some(4096), 8192, (3072, 4)),
		(Some(2048), 8192, (1536, 2)),
		(Some(1024), 8192, (768, 1)),
		(None, 2048, (1536, 2)),
	] {
		sparks.set_texture_limit(requested, device);
		let levels = crate::texture_pipeline::particle_mips(image(), sparks.picture_limit.unwrap());
		assert_eq!((levels[0].0, levels[0].1), expected);
		assert_eq!(levels.last().unwrap().2.len(), 4);
	}
}

#[test]
fn changing_limit_discards_pending_particle_decodes() {
	let mut sparks = Sparks::default();
	sparks.set_texture_limit(None, 8192);
	let (_, rx) = std::sync::mpsc::channel();
	sparks.opening.insert(0, rx);
	sparks.set_texture_limit(Some(8192), 8192);
	assert_eq!(sparks.opening.len(), 1);
	sparks.fresh = false;
	sparks.set_texture_limit(Some(2048), 8192);
	assert!(sparks.opening.is_empty() && sparks.waits());
}
