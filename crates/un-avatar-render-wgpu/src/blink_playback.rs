//! Timed eyelid clips exported from a reversible FX idle/check/play cycle.
use serde::Deserialize;
use std::{collections::BTreeMap, time::Instant};
use un_avatar_core::{UnaDocument, UnaExpressionWeights};

type Params = BTreeMap<String, f32>;

#[derive(Deserialize)]
enum Mode {
	If,
	IfNot,
	Greater,
	Less,
	Equals,
	NotEqual,
}
#[derive(Deserialize)]
struct Condition {
	parameter: String,
	mode: Mode,
	threshold: f32,
}
#[derive(Deserialize)]
struct Edge {
	conditions: Vec<Condition>,
}
impl Edge {
	fn matches(&self, values: &Params, defaults: &Params) -> bool {
		self.conditions.iter().all(|c| {
			let Some(&v) = values.get(&c.parameter).or_else(|| defaults.get(&c.parameter)) else {
				return false;
			};
			v.is_finite()
				&& match c.mode {
					Mode::If => v > 0.5,
					Mode::IfNot => v <= 0.5,
					Mode::Greater => v > c.threshold,
					Mode::Less => v < c.threshold,
					Mode::Equals => v == c.threshold,
					Mode::NotEqual => v != c.threshold,
				}
		})
	}
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Curve {
	path: String,
	property_name: String,
	samples: Vec<f32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cycle {
	wait: f32,
	window: f32,
	defaults: Params,
	wait_edge: Edge,
	retry_edge: Edge,
	back_edge: Edge,
	gates: Vec<Edge>,
	blockers: Vec<Edge>,
	eyelids: Vec<String>,
	curves: Vec<Curve>,
}

#[derive(Clone, Copy)]
enum Phase {
	Waiting,
	Checking,
	Playing,
	Blocked,
}

pub(super) struct Playback {
	cycle: Cycle,
	phase: Phase,
	started: Instant,
	overlay: Params,
}

impl Playback {
	pub(super) fn load(doc: &UnaDocument, now: Instant) -> Option<Self> {
		let controllers = doc.unavatar.as_ref()?.source["animator"]["controllers"].as_array()?;
		let mut candidates = controllers
			.iter()
			.filter(|c| c["source"] == "vrcDescriptor" && c["vrcLayerType"] == "FX")
			.flat_map(|c| {
				c["layers"]
					.as_array()
					.into_iter()
					.flatten()
					.filter_map(move |l| l["blinkCycle"].as_object().map(|_| (c, &l["blinkCycle"])))
			});
		let (controller, raw) = candidates.next()?;
		if candidates.next().is_some() {
			return None;
		}
		let mut cycle = Cycle::deserialize(raw).ok()?;
		if !(0.0..=3600.).contains(&cycle.wait)
			|| cycle.wait == 0.
			|| !(0.0..=3600.).contains(&cycle.window)
			|| cycle.window == 0.
			|| cycle.gates.is_empty()
			|| cycle.eyelids.is_empty()
			|| cycle.curves.len() > 64
		{
			return None;
		}
		let len = cycle.curves.first()?.samples.len();
		if !(2..=601).contains(&len) {
			return None;
		}
		for curve in &mut cycle.curves {
			let name = curve.property_name.strip_prefix("blendShape.")?;
			if curve.path.is_empty() || name.is_empty() || curve.samples.len() != len || curve.samples.iter().any(|v| !v.is_finite()) {
				return None;
			}
			curve.path.push('\0');
			curve.path.push_str(name);
		}
		for p in controller["parameters"].as_array()? {
			let Some(name) = p["name"].as_str() else { continue };
			let val = match p["type"].as_str() {
				Some("Bool") => p["defaultBool"].as_bool().map(|b| u8::from(b) as f32),
				Some("Float") => p["defaultFloat"].as_f64().map(|v| v as f32),
				Some("Int") => p["defaultInt"].as_f64().map(|v| v as f32),
				_ => None,
			};
			if let Some(value) = val {
				cycle.defaults.entry(name.into()).or_insert(value);
			}
		}
		Some(Self {
			cycle,
			phase: Phase::Waiting,
			started: now,
			overlay: Params::new(),
		})
	}

	pub(super) fn due(&self, now: Instant) -> bool {
		match self.phase {
			Phase::Waiting => now.saturating_duration_since(self.started).as_secs_f32() >= self.cycle.wait,
			Phase::Blocked => false,
			_ => true,
		}
	}

	fn occupied(&self, tracked: Option<&UnaExpressionWeights>, manual: Option<&Params>, owners: &BTreeMap<String, String>) -> bool {
		// A tracked zero is a deliberate open eye. An FX clip can own a zero
		// reset on the lids while closing the eyes with another shape (a smile).
		let external = |name: &str| tracked.is_some_and(|t| t.preset_weights.contains_key(name));
		if [
			"Blink",
			"vrc.Blink",
			"Blink_L",
			"Blink_R",
			"eyeBlinkLeft",
			"eyeBlinkRight",
			"EyeBlinkLeft",
			"EyeBlinkRight",
		]
		.iter()
		.any(|n| external(n) || manual.is_some_and(|m| m.get(*n).is_some_and(|v| *v > 0.0)))
		{
			return true;
		}
		self.cycle.eyelids.iter().any(|key| {
			if external(key) {
				return true;
			}
			let Some(weights) = manual else { return false };
			let Some(v) = weights.get(key) else { return false };
			if *v > 0.0 {
				return true;
			}
			owners
				.get(key)
				.is_some_and(|id| weights.iter().any(|(n, v)| *v > 0.0 && owners.get(n) == Some(id)))
		})
	}

	fn step(&mut self, now: Instant, params: &Params, occupied: bool) -> Option<f32> {
		let c = &self.cycle;
		let matches = |edge: &Edge| edge.matches(params, &c.defaults);
		let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
		if c.blockers.iter().any(matches) {
			self.phase = Phase::Blocked;
			return None;
		}
		match self.phase {
			Phase::Blocked => {
				self.phase = Phase::Waiting;
				self.started = now;
				None
			}
			Phase::Waiting => {
				if elapsed >= c.wait && matches(&c.wait_edge) {
					self.phase = Phase::Checking;
					self.started = now;
				}
				None
			}
			Phase::Checking => {
				if elapsed >= c.window && matches(&c.retry_edge) {
					self.phase = Phase::Waiting;
					self.started = now;
					return None;
				}
				if occupied || !c.gates.iter().any(matches) {
					return None;
				}
				self.phase = Phase::Playing;
				self.started = now;
				Some(0.)
			}
			Phase::Playing => {
				let end = (c.curves[0].samples.len() - 1) as f32 / 60.;
				if occupied || (elapsed >= end && matches(&c.back_edge)) {
					self.phase = Phase::Waiting;
					self.started = now;
					return None;
				}
				Some(elapsed.min(end))
			}
		}
	}

	pub(super) fn apply<'a>(
		&'a mut self,
		now: Instant,
		params: &Params,
		tracked: Option<&UnaExpressionWeights>,
		manual: Option<&Params>,
		owners: &BTreeMap<String, String>,
		base: Option<&'a Params>,
	) -> Option<&'a Params> {
		let occupied = matches!(self.phase, Phase::Checking | Phase::Playing) && self.occupied(tracked, manual, owners);
		let Some(time) = self.step(now, params, occupied) else {
			return base;
		};
		self.overlay
			.retain(|k, _| self.cycle.curves.iter().any(|c| c.path == *k) || base.is_some_and(|b| b.contains_key(k)));
		if let Some(values) = base {
			for (key, value) in values {
				if let Some(v) = self.overlay.get_mut(key) {
					*v = *value;
				} else {
					self.overlay.insert(key.clone(), *value);
				}
			}
		}
		for curve in &self.cycle.curves {
			let value = super::sample_60hz(&curve.samples, time).unwrap_or_default();
			if let Some(v) = self.overlay.get_mut(&curve.path) {
				*v = value;
			} else {
				self.overlay.insert(curve.path.clone(), value);
			}
		}
		Some(&self.overlay)
	}
}
#[cfg(test)]
mod tests {
	use super::*;
	use std::time::Duration;
	fn fixture() -> UnaDocument {
		let mut doc = UnaDocument::default();
		let always = serde_json::json!({"conditions":[{"parameter":"Enabled","mode":"If","threshold":0}]});
		let cycle = serde_json::json!({
 "wait":2,"window":1,"defaults":{"style":1},"waitEdge":always,"retryEdge":always,"backEdge":always,
 "gates":[{"conditions":[{"parameter":"style","mode":"Greater","threshold":0.5},{"parameter":"hand","mode":"Equals","threshold":0}]}],
 "blockers":[{"conditions":[{"parameter":"away","mode":"If","threshold":0}]}],
 "eyelids":["lid"],"curves":[{"path":"Face","propertyName":"blendShape.lid","samples":[0,1,0]}]});
		doc.unavatar = Some(un_avatar_core::UnaUnavatarExtension {
			spec_version: "0.1-preview".into(),
			source: serde_json::json!({
 "animator":{"controllers":[{"source":"vrcDescriptor","vrcLayerType":"FX","parameters":[
 {"name":"Enabled","type":"Bool","defaultBool":true},{"name":"style","type":"Float","defaultFloat":0},
 {"name":"hand","type":"Int","defaultInt":0},{"name":"away","type":"Bool","defaultBool":false}],
 "layers":[{"blinkCycle":cycle}]}]}}),
		});
		doc
	}
	#[test]
	fn timing_gate_interrupt_and_retry() {
		let t = Instant::now();
		let at = |ms| t + Duration::from_millis(ms);
		let mut b = Playback::load(&fixture(), t).unwrap();
		let mut p = Params::from([("hand".into(), 1.)]);
		assert!(!b.due(at(1999)));
		assert!(b.due(at(2000)));
		assert_eq!(b.step(at(2000), &p, false), None);
		assert_eq!(b.step(at(2030), &p, false), None);
		p.clear();
		assert_eq!(b.step(at(2050), &p, false), Some(0.));
		p.insert("hand".into(), 1.);
		assert!(b.step(at(2060), &p, false).is_some());
		p.insert("away".into(), 1.);
		assert_eq!(b.step(at(2061), &p, false), None);
		p.clear();
		assert_eq!(b.step(at(4000), &p, false), None);
		assert!(!b.due(at(5999)));
		b.step(at(6000), &p, false);
		assert_eq!(b.step(at(6010), &p, true), None);
		assert_eq!(b.step(at(7010), &p, false), None);
		assert!(!b.due(at(7050)));
	}
	#[test]
	fn scoped_override_and_return_to_current_pose() {
		let t = Instant::now();
		let mut b = Playback::load(&fixture(), t).unwrap();
		let p = Params::new();
		let owners = BTreeMap::new();
		let mut base = Params::from([("Other\0lid".into(), 0.4)]);
		let t = t + Duration::from_secs(2);
		b.step(t, &p, false);
		b.step(t, &p, false);
		let m = b
			.apply(t + Duration::from_secs_f64(1. / 60.), &p, None, None, &owners, Some(&base))
			.unwrap();
		assert!((m["Face\0lid"] - 1.).abs() < 0.00001);
		assert_eq!(m["Other\0lid"], 0.4);
		base.insert("Face\0lid".into(), 0.2);
		assert_eq!(
			b.apply(t + Duration::from_millis(50), &p, None, None, &owners, Some(&base)),
			Some(&base)
		);
	}
	#[test]
	fn tracking_and_expression_ownership() {
		let t = Instant::now();
		let mut b = Playback::load(&fixture(), t).unwrap();
		let owners = BTreeMap::from([("lid".into(), "pose".into()), ("joy".into(), "pose".into())]);
		let mut manual = Params::from([("lid".into(), 0.), ("joy".into(), 1.)]);
		assert!(b.occupied(None, Some(&manual), &owners));
		manual.insert("joy".into(), 0.);
		assert!(!b.occupied(None, Some(&manual), &owners));
		let mut tracked = UnaExpressionWeights::default();
		tracked.preset_weights.insert("jawOpen".into(), 1.);
		assert!(!b.occupied(Some(&tracked), None, &owners));
		tracked.preset_weights.insert("eyeBlinkLeft".into(), 0.);
		assert!(b.occupied(Some(&tracked), None, &owners));
		b.phase = Phase::Playing;
		assert_eq!(b.step(t, &manual, true), None);
		assert!(!b.due(t));
	}
	#[test]
	fn no_ambiguous_or_incomplete_cycle() {
		let mut doc = fixture();
		let layers = doc.unavatar.as_mut().unwrap().source["animator"]["controllers"][0]["layers"]
			.as_array_mut()
			.unwrap();
		layers.push(layers[0].clone());
		assert!(Playback::load(&doc, Instant::now()).is_none());
		let ext = &mut doc.unavatar.as_mut().unwrap().source;
		ext["animator"]["controllers"][0]["layers"] = serde_json::json!([{"blinkCycle":{}}]);
		assert!(Playback::load(&doc, Instant::now()).is_none());
		assert!(Playback::load(&UnaDocument::default(), Instant::now()).is_none());
	}
}
