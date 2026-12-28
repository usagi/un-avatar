//! One instance per renderer actor. Binding IDs are local, independent of the topic.
pub mod input;
use un_motion_frame_link::{
	Inbox, Result,
	motion::{
		Subject, SubjectKind,
		live::Channel::{self, *},
	},
};
#[derive(Clone, Copy)]
pub enum Source {
	Tracking,
	Microphone,
}
pub fn owner(routes: &[(&str, Source)]) -> Result<Inbox> {
	let bindings: Vec<(&str, &[Channel])> = routes
		.iter()
		.map(|(key, source)| {
			let channels: &[Channel] = match source {
				Source::Tracking => &[Body, Head, Expressions, Eyes, LeftHand, RightHand, Voice],
				Source::Microphone => &[Voice],
			};
			(*key, channels)
		})
		.collect();
	Inbox::new(Subject::default(), &bindings)
}
pub fn companion(route: &str, subject_id: &str) -> Result<Inbox> {
	let key = route.trim_end_matches('/');
	if key == "un-motion/frame" || key.contains('*') {
		return Err(std::io::ErrorKind::InvalidInput.into());
	}
	Inbox::new(
		Subject {
			kind: SubjectKind::Companion,
			id: Some(subject_id.into()),
		},
		&[(key, &[Body, Head, Expressions, Eyes, LeftHand, RightHand, Speech])],
	)
}

use un_motion_frame_link::motion::{
	HumanoidBone, MouthMotion, TransformSample,
	live::{Item, Value},
};
/// Resolve every draw from the effective contributions, never from the last raw packet.
pub struct Pose<'a> {
	pub head: Option<&'a TransformSample>,
	pub wrists: [Option<&'a TransformSample>; 2],
	pub microphone: Option<&'a MouthMotion>,
	pub speech: Option<&'a MouthMotion>,
}
pub fn pose(input: &Inbox) -> Pose<'_> {
	let state = input.state();
	let value = |c, item| state.get(c, &item).map(|(_, o)| &o.value);
	let joint = |bone, c, item| match value(Body, Item::Bone(bone)).or_else(|| value(c, item)) {
		Some(Value::Bone(b)) => Some(&b.transform),
		Some(Value::Head(t) | Value::Wrist(t)) => Some(t),
		_ => None,
	};
	let mouth = |c| match value(c, Item::Mouth) {
		Some(Value::Mouth(m)) => Some(m),
		_ => None,
	};
	Pose {
		head: joint(HumanoidBone::Head, Head, Item::Head),
		wrists: [
			joint(HumanoidBone::LeftHand, LeftHand, Item::Wrist),
			joint(HumanoidBone::RightHand, RightHand, Item::Wrist),
		],
		microphone: mouth(Voice),
		speech: mouth(Speech),
	}
}

/// Bind only an explicitly enabled local actor in a migrated supervisor manifest.
pub fn from_companion(doc: &toml_edit::DocumentMut, topic: &str) -> Result<Option<Inbox>> {
	let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
	let Some(cfg) = doc.get("motion").and_then(|m| m.get("unmotion_zenoh")) else {
		return Ok(None);
	};
	if !cfg
		.get("enabled")
		.map(|v| v.as_bool().ok_or_else(bad))
		.transpose()?
		.unwrap_or(false)
	{
		return Ok(None);
	}
	let mut found = None;
	let mut bind = |item: &dyn toml_edit::TableLike, field: &str| -> Result<()> {
		if item.get(field).and_then(|v| v.as_str()).map(|s| s.trim_end_matches('/')) != Some(topic.trim_end_matches('/')) {
			return Ok(());
		}
		if found.is_some()
			|| item.get("lan_enabled").is_some_and(|v| v.as_bool() != Some(false))
			|| item
				.get("connect")
				.is_some_and(|v| !v.as_str().is_some_and(|s| s.trim().is_empty()))
		{
			return Err(bad());
		}
		let id = item.get("subject_id").and_then(|v| v.as_str()).ok_or_else(bad)?;
		found = Some(companion(topic, id)?);
		Ok(())
	};
	match cfg.get("subscriptions") {
		None => bind(cfg.as_table_like().ok_or_else(bad)?, "key")?,
		Some(a) if a.as_array().is_some_and(|a| a.is_empty()) => bind(cfg.as_table_like().ok_or_else(bad)?, "key")?,
		Some(a) if a.is_array_of_tables() => {
			for t in a.as_array_of_tables().unwrap() {
				bind(t, "id")?
			}
		}
		Some(a) => {
			for v in a.as_array().ok_or_else(bad)? {
				bind(v.as_inline_table().ok_or_else(bad)?, "id")?
			}
		}
	}
	Ok(found)
}
