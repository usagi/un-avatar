//! U.N. Motion が見分けた、両手や腕の合図。決まりは U.N. Motion の `docs/architecture.md`「合図」。
//!
//! 動きに添えて毎回届く通し番号が増えた時に、1回だけ拾う。初めて見た番号と、減った番号では動かない。

use serde::Deserialize;
use un_motion_frame::UNMotionFrame;

const NAMESPACE: &str = "network.usagi.unmotion";
const NAME: &str = "sign";
pub(crate) const SIGNS: [&str; 5] = ["heart", "wave", "clap", "maru", "batsu"];

const SECOND: u64 = 1_000_000_000;
/// これより長く途切れたら、続けていないとみなす。
const HOLD: u64 = SECOND;
/// 同じ人を2台で映すと、同じ合図が2回届く。この間に来た同じ名前は1回とみなす。
const TWIN: u64 = SECOND * 3 / 2;
const FORGET: u64 = SECOND * 60;

#[derive(Deserialize)]
struct Sign {
	#[serde(default)]
	name: String,
	count: u64,
	#[serde(default)]
	held: bool,
}

struct Sender {
	id: Option<String>,
	stream: Option<String>,
	sign: Sign,
	at: u64,
}

#[derive(Default)]
pub(super) struct MotionSigns {
	senders: Vec<Sender>,
	/// 最後に拾った合図と、その送り手。
	last: Option<(String, u64, (Option<String>, Option<String>))>,
	fresh: Vec<&'static str>,
}

fn known(name: &str) -> Option<&'static str> {
	SIGNS.into_iter().find(|n| *n == name)
}

impl MotionSigns {
	pub fn observe(&mut self, frame: &UNMotionFrame, now: u64) {
		let of = (&frame.sender_id, &frame.header.stream_id);
		let at = self.senders.iter().position(|s| (&s.id, &s.stream) == of);
		let told = frame
			.metadata
			.extensions
			.iter()
			.find(|e| e.namespace == NAMESPACE && e.name == NAME);
		let Some(sign) = told.and_then(|e| serde_json::from_str::<Sign>(&e.value).ok()) else {
			// 送り手が合図を切った。
			if let Some(at) = at {
				self.senders.swap_remove(at);
			}
			return;
		};
		let Some(at) = at else {
			self.senders.retain(|s| now.saturating_sub(s.at) < FORGET);
			self.senders.push(Sender {
				id: of.0.clone(),
				stream: of.1.clone(),
				sign,
				at: now,
			});
			return;
		};
		let sender = &mut self.senders[at];
		let made = sign.count > sender.sign.count;
		(sender.sign, sender.at) = (sign, now);
		let Some(name) = known(&sender.sign.name).filter(|_| made) else {
			return;
		};
		let of = (sender.id.clone(), sender.stream.clone());
		let twin = self
			.last
			.as_ref()
			.is_some_and(|(n, t, by)| n == name && *by != of && now.saturating_sub(*t) < TWIN);
		if !twin {
			self.last = Some((name.to_string(), now, of));
			self.fresh.push(name);
		}
	}

	/// 前に聞いた後で成り立った合図。
	pub fn take(&mut self) -> Vec<&'static str> {
		std::mem::take(&mut self.fresh)
	}

	/// いま続けている合図。
	pub fn held(&self, now: u64) -> impl Iterator<Item = &'static str> {
		self.senders
			.iter()
			.filter(move |s| s.sign.held && now.saturating_sub(s.at) < HOLD)
			.filter_map(|s| known(&s.sign.name))
	}

	/// 合図を見分ける送り手から届いているか。
	pub fn arriving(&self, now: u64) -> bool {
		self.senders.iter().any(|s| now.saturating_sub(s.at) < 2 * SECOND)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use un_motion_frame::MotionExtension;

	const MS: u64 = 1_000_000;

	fn frame(sender: &str, value: Option<&str>) -> UNMotionFrame {
		let mut f = UNMotionFrame::new(0);
		f.sender_id = Some(sender.into());
		f.metadata.extensions.extend(value.map(|value| MotionExtension {
			namespace: NAMESPACE.into(),
			name: NAME.into(),
			value: value.into(),
		}));
		f
	}

	fn sign(name: &str, count: u64, held: bool) -> String {
		format!(r#"{{"name":"{name}","count":{count},"held":{held}}}"#)
	}

	#[test]
	fn a_sign_counts_once_when_its_number_grows() {
		let mut s = MotionSigns::default();
		let mut show = |now: u64, value: String| {
			s.observe(&frame("a", Some(&value)), now * MS);
			(s.take(), s.held(now * MS).collect::<Vec<_>>())
		};
		assert_eq!(show(0, sign("", 0, false)), (vec![], vec![]));
		assert_eq!(show(30, sign("heart", 1, true)), (vec!["heart"], vec!["heart"]));
		assert_eq!(show(60, sign("heart", 1, true)), (vec![], vec!["heart"]));
		assert_eq!(show(90, sign("heart", 1, false)), (vec![], vec![]));
		// 取りこぼしても、最新の名前で1回。
		assert_eq!(show(120, sign("clap", 4, true)).0, ["clap"]);
		// 送り手が始め直した。
		assert_eq!(show(150, sign("wave", 1, true)).0, [""; 0]);
		assert_eq!(show(180, sign("wave", 2, true)).0, ["wave"]);
		assert_eq!(show(210, sign("dance", 3, true)), (vec![], vec![]));
	}

	#[test]
	fn what_was_made_before_joining_or_while_off_is_not_replayed() {
		let mut s = MotionSigns::default();
		s.observe(&frame("a", Some(&sign("heart", 7, true))), 0);
		assert!(s.take().is_empty() && s.arriving(0));
		s.observe(&frame("a", None), MS);
		assert!(!s.arriving(MS));
		s.observe(&frame("a", Some(&sign("clap", 9, false))), 2 * MS);
		s.observe(&frame("a", Some("broken")), 3 * MS);
		assert!(s.take().is_empty());
	}

	#[test]
	fn two_cameras_on_one_person_count_as_one() {
		let mut s = MotionSigns::default();
		for sender in ["a", "b"] {
			s.observe(&frame(sender, Some(&sign("", 0, false))), 0);
		}
		s.observe(&frame("a", Some(&sign("heart", 1, true))), 100 * MS);
		s.observe(&frame("b", Some(&sign("heart", 1, true))), 400 * MS);
		assert_eq!(s.take(), ["heart"]);
		// 同じ送り手が続けて作った物は、2回。
		s.observe(&frame("a", Some(&sign("heart", 2, true))), 600 * MS);
		s.observe(&frame("b", Some(&sign("clap", 2, true))), 700 * MS);
		assert_eq!(s.take(), ["heart", "clap"]);
	}

	#[test]
	fn a_sign_ends_when_its_sender_goes_silent() {
		let mut s = MotionSigns::default();
		s.observe(&frame("a", Some(&sign("maru", 1, true))), 0);
		assert_eq!(s.held(999 * MS).collect::<Vec<_>>(), ["maru"]);
		assert_eq!(s.held(1000 * MS).count(), 0);
	}
}
