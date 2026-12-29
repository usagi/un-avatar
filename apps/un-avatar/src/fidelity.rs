//! 読み込みの通知簿の言葉。画面と、報告用の写しで同じ文を使う。

use crate::i18n::Msg;
use crate::state::AppState;
use un_avatar_core::fidelity::{Fidelity, Grade, Note, Part, Row, Why};

pub fn part(part: Part) -> Msg {
	match part {
		Part::Materials => Msg::FidelityMaterials,
		Part::Sway => Msg::FidelitySway,
		Part::Constraints => Msg::FidelityConstraints,
		Part::Expressions => Msg::FidelityExpressions,
		Part::Particles => Msg::FidelityParticles,
		Part::Menu => Msg::FidelityMenu,
		Part::Contacts => Msg::FidelityContacts,
		Part::ModularAvatar => Msg::FidelityModular,
		Part::Other => Msg::FidelityOther,
	}
}

fn why(why: Why) -> Msg {
	match why {
		Why::OtherShader => Msg::WhyOtherShader,
		Why::Realistic => Msg::WhyRealistic,
		Why::ParticleShader => Msg::WhyParticleShader,
		Why::ParticleCollides => Msg::WhyParticleCollides,
		Why::ParticleSoft => Msg::WhyParticleSoft,
		Why::ParticleLights => Msg::WhyParticleLights,
		Why::ParticleFromMesh => Msg::WhyParticleFromMesh,
		Why::ParticleSolid => Msg::WhyParticleSolid,
		Why::ParticleDistorts => Msg::WhyParticleDistorts,
		Why::ParticleMultiplies => Msg::WhyParticleMultiplies,
		Why::Kind => Msg::WhyKind,
		Why::Still => Msg::WhyStill,
		Why::Touch => Msg::WhyTouch,
		Why::TwoAxes => Msg::WhyTwoAxes,
	}
}

/// 「再現 14、一部再現 1」。
pub fn counts(s: &AppState, row: &Row) -> String {
	let all = [
		(Msg::FidelityGood, row.good),
		(Msg::FidelityNear, row.count(Grade::Near)),
		(Msg::FidelityLost, row.count(Grade::Lost)),
	];
	let shown = all
		.into_iter()
		.filter(|(_, n)| *n > 0)
		.map(|(msg, n)| s.i18n.format(msg, &[("count", &n.to_string())]));
	shown.collect::<Vec<_>>().join(s.tr(Msg::TermsListMark))
}

pub fn reason(s: &AppState, note: &Note) -> String {
	let text = s.tr(why(note.why));
	if note.names.is_empty() {
		return text.to_string();
	}
	s.i18n.format(
		Msg::FidelityNamed,
		&[("why", text), ("names", &note.names.join(s.tr(Msg::TermsListMark)))],
	)
}

/// 不具合の報告に貼る文。アバターの名前やファイルの場所は入れない。
pub fn plain(s: &AppState, found: &Fidelity) -> String {
	let mut lines = vec![format!("U.N. Avatar {} / {}", s.version, found.made_by)];
	if found.old_export {
		lines.push(s.tr(Msg::FidelityOldExport).to_string());
	}
	for row in &found.rows {
		lines.push(format!("- {}: {}", s.tr(part(row.part)), counts(s, row)));
		lines.extend(row.notes.iter().map(|note| format!("  - {} ×{}", reason(s, note), note.count)));
	}
	lines.push(String::new());
	lines.join("\n")
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::state::{Action, Tab};
	use crate::theme::ThemePreference;
	use crate::wardrobe::About;

	#[test]
	fn the_copy_says_what_is_wrong_but_not_whose_avatar_it_is() {
		let mut s = AppState::preview_sample(Tab::Avatars, ThemePreference::MidnightSun, "ja-JP");
		s.apply(Action::CopyFidelity);
		assert_eq!(s.to_copy, None, "nothing to copy yet");
		let model = serde_json::json!({
			"materials": [{"name": "Rin_secret", "extras": {"UN_avatar_material": {"sourceShader": "Bought/From/Shop/Neon"}}}],
			"extensions": {"UN_avatar": {"generator": "Test 1", "manifest": {"name": "Rin"}, "particles": [], "dynamics": [{}]}},
		});
		s.about.insert(
			s.profiles[0].id.clone(),
			About {
				terms: None,
				fidelity: un_avatar_core::fidelity::read(&model),
			},
		);
		s.apply(Action::CopyFidelity);
		let text = s.to_copy.take().unwrap();
		let want = format!(
			"U.N. Avatar {} / Test 1\n- 材質: 一部再現 1\n  - 一部再現：対応していないシェーダーの材質は、形と基本の色で描きます（Neon） ×1\n- 揺れ: 再現 1\n",
			s.version
		);
		assert_eq!(text, want);
	}
}
