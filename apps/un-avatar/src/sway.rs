//! 髪・耳・服などの揺れの調整。
//!
//! どの値も、アバターに作り込まれた設定（PhysBone など）への倍率で持つ。骨ごとの差は残り、
//! 1 に戻せば作者の設定そのものになる。保存先は `[[physics.dynamics.solver.overrides]]`。

use crate::i18n::Msg;
use crate::profiles::AvatarProfile;
use serde_json::{Value as Json, json};

/// レンダラーが分ける部位。
pub const PARTS: [(&str, Msg); 7] = [
	("hair", Msg::PartHair),
	("ears", Msg::PartEars),
	("tail", Msg::PartTail),
	("cloth", Msg::PartCloth),
	("accessory", Msg::PartAccessory),
	("soft_body", Msg::PartBody),
	("other", Msg::PartOther),
];

pub struct SwayKnob {
	pub key: &'static str,
	pub label: Msg,
	pub note: Msg,
	pub min: f64,
	pub max: f64,
}

const STEP: f64 = 0.05;

pub const SWAY_KNOBS: [SwayKnob; 4] = [
	SwayKnob {
		key: "swing_time_scale",
		label: Msg::SwayTime,
		note: Msg::SwayTimeNote,
		min: 0.2,
		max: 3.,
	},
	SwayKnob {
		key: "rest_response_scale",
		label: Msg::SwayPull,
		note: Msg::SwayPullNote,
		min: 0.2,
		max: 3.,
	},
	SwayKnob {
		key: "motion_coupling_scale",
		label: Msg::SwayFollow,
		note: Msg::SwayFollowNote,
		min: 0.,
		max: 2.,
	},
	SwayKnob {
		key: "gravity_scale",
		label: Msg::SwayWeight,
		note: Msg::SwayWeightNote,
		min: 0.,
		max: 3.,
	},
];

/// 揺れの感じ。`SWAY_KNOBS` と同じ順の倍率。先頭は、作者の設定のまま。
pub const FEELS: [(Msg, [f64; 4]); 4] = [
	(Msg::FeelOriginal, [1., 1., 1., 1.]),
	(Msg::FeelSoft, [1.5, 0.6, 0.8, 1.]),
	(Msg::FeelLively, [2., 1.3, 0.6, 1.]),
	(Msg::FeelFirm, [0.6, 1.7, 1.3, 1.]),
];

/// 2.x の画面が書いた値。計算の仕方が変わり、この版では使わない。
const RETIRED: [&str; 9] = [
	"rest_response",
	"stiffness_hz",
	"motion_coupling",
	"damping_half_life_ms",
	"shape_preservation",
	"solver",
	"xpbd_compliance",
	"constraint_iterations",
	"stretch_motion",
];

/// 選んでいる部位。`None` は全部。
pub type Part = Option<usize>;

fn ids(part: Part) -> impl Iterator<Item = &'static str> {
	PARTS
		.iter()
		.enumerate()
		.filter(move |(i, _)| part.is_none_or(|p| p == *i))
		.map(|(_, (id, _))| *id)
}

/// つまみの値。全部を選んでいて、部位ごとに違う時は `None`。
pub fn value(p: &AvatarProfile, part: Part, knob: usize) -> Option<f64> {
	let k = &SWAY_KNOBS[knob];
	let mut values = ids(part).map(|id| p.sway(id, k.key).unwrap_or(1.).clamp(k.min, k.max));
	let first = values.next()?;
	values.all(|v| (v - first).abs() < STEP * 0.5).then_some(first)
}

pub fn put(p: &mut AvatarProfile, part: Part, knob: usize, value: f64) {
	let k = &SWAY_KNOBS[knob];
	let value = ((value / STEP).round() * STEP * 1000.).round() / 1000.;
	for id in ids(part) {
		// 1 は書かない。何も変えていない設定に、余計な行を残さないため。
		p.set_sway(id, k.key, Some(value.clamp(k.min, k.max)).filter(|v| (v - 1.).abs() > 1e-6));
	}
}

pub fn nudge(p: &mut AvatarProfile, part: Part, knob: usize, steps: f64) {
	put(p, part, knob, value(p, part, knob).unwrap_or(1.) + STEP * steps);
}

pub fn feel(p: &AvatarProfile, part: Part) -> Option<usize> {
	let same = |scales: &[f64; 4]| (0..4).all(|k| value(p, part, k).is_some_and(|v| (v - scales[k]).abs() < STEP * 0.5));
	FEELS.iter().position(|(_, scales)| same(scales))
}

pub fn choose_feel(p: &mut AvatarProfile, part: Part, index: usize) {
	let Some((_, scales)) = FEELS.get(index) else { return };
	for id in ids(part) {
		p.clear_sway(id);
	}
	p.drop_sway_keys(&RETIRED);
	for (knob, scale) in scales.iter().enumerate() {
		put(p, part, knob, *scale);
	}
}

/// 使わなくなった値が残っているか。残っていれば、画面で知らせる。
pub fn has_retired(p: &AvatarProfile) -> bool {
	p.has_sway_keys(&RETIRED)
}

/// 動いているレンダラーに伝える命令。2.x の画面だけが書く項目も、そのまま渡す。
pub fn command(p: &AvatarProfile, enabled: bool) -> Json {
	let mut solver = p.json(&["physics", "dynamics", "solver"]);
	if solver.is_null() {
		solver = p.json(&["physics", "spring_bone"]);
	}
	if let Some(map) = solver.as_object_mut()
		&& let Some(Json::Object(surface)) = map.remove("surface_constraints")
	{
		for (key, value) in surface {
			let name = if key == "enabled" {
				"surface_constraints_enabled".to_string()
			} else {
				format!("surface_constraint_{key}")
			};
			map.insert(name, value);
		}
	}
	let colliders = p.json(&["physics", "bone_colliders"]);
	json!({
		"command": "set_dynamics",
		"enabled": enabled,
		"bone_colliders": if colliders.is_null() { json!({ "enabled": false }) } else { colliders },
		"physics_config": solver,
	})
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::path::PathBuf;

	fn profile(text: &str) -> AvatarProfile {
		AvatarProfile::parse(PathBuf::from("a.toml"), text).unwrap()
	}

	#[test]
	fn one_part_changes_without_touching_the_others() {
		let mut p = profile("title = \"a\"\n[physics.dynamics.solver]\noverrides = []\n");
		put(&mut p, Some(0), 1, 1.52);
		assert_eq!(
			(value(&p, Some(0), 1), value(&p, Some(1), 1), value(&p, None, 1)),
			(Some(1.5), Some(1.), None)
		);
		nudge(&mut p, Some(0), 1, 2.);
		assert_eq!(p.sway("hair", "rest_response_scale"), Some(1.6));
		let sent = command(&p, true);
		assert_eq!(
			sent["physics_config"]["overrides"],
			json!([{ "category": "hair", "rest_response_scale": 1.6 }])
		);
		put(&mut p, Some(0), 1, 1.);
		assert_eq!(p.sway("hair", "rest_response_scale"), None);
		assert!(
			command(&p, true)["physics_config"]["overrides"]
				.as_array()
				.is_none_or(Vec::is_empty)
		);
	}

	#[test]
	fn a_feel_covers_every_part_and_the_original_leaves_nothing_behind() {
		let mut p = profile("title = \"a\"\n");
		assert_eq!(feel(&p, None), Some(0));
		choose_feel(&mut p, None, 1);
		assert_eq!((feel(&p, None), feel(&p, Some(3))), (Some(1), Some(1)));
		put(&mut p, Some(3), 0, 0.5);
		assert_eq!((feel(&p, None), feel(&p, Some(3)), feel(&p, Some(0))), (None, None, Some(1)));
		choose_feel(&mut p, None, 0);
		assert_eq!(feel(&p, None), Some(0));
		assert!(p.json(&["physics", "dynamics", "solver", "overrides"]).is_null());
	}

	#[test]
	fn retired_values_are_told_apart_and_go_when_a_feel_is_chosen() {
		let old = "[[physics.dynamics.solver.overrides]] # memo\ncategory = \"ears\"\nsolver = \"xpbd\"\ndamping_half_life_ms = 90\n[[physics.dynamics.solver.match_overrides]]\nname = \"cape\"\nsource_id_contains = [\"cape\"]\nbounce_scale = 0.0\nrest_response = 0.2\n[physics.dynamics.solver.surface_constraints]\nenabled = true\nmin_edge_count = 4\n[physics.bone_colliders]\nenabled = true\n";
		let mut p = profile(old);
		assert!(has_retired(&p));
		// 効かない値なので、今の揺れは作者の設定のまま。
		assert_eq!((feel(&p, Some(1)), feel(&p, Some(0))), (Some(0), Some(0)));
		put(&mut p, Some(1), 0, 2.);
		let sent = command(&p, false);
		assert_eq!(sent["enabled"], json!(false));
		assert_eq!(sent["bone_colliders"]["enabled"], json!(true));
		let solver = &sent["physics_config"];
		assert_eq!(solver["overrides"][0]["swing_time_scale"], json!(2.0));
		assert_eq!(
			(&solver["surface_constraints_enabled"], &solver["surface_constraint_min_edge_count"]),
			(&json!(true), &json!(4))
		);
		choose_feel(&mut p, Some(1), 0);
		assert!(!has_retired(&p));
		assert!(p.json(&["physics", "dynamics", "solver", "overrides"]).is_null());
		let cape = &p.json(&["physics", "dynamics", "solver", "match_overrides"])[0];
		assert_eq!(
			(&cape["name"], &cape["bounce_scale"], &cape["rest_response"]),
			(&json!("cape"), &json!(0.0), &Json::Null)
		);
	}
}
