//! VRM の作者が決めた、使い方の約束。

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Who {
	Author,
	Permitted,
	Everyone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Business {
	No,
	/// 個人の、もうけを目的にした使い方まで。
	Personal,
	Yes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
	No,
	/// 手を入れてよいが、配ってはいけない。
	Keep,
	Share,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Content {
	Violent,
	Sexual,
	Political,
	Hateful,
}

/// ファイルに書かれていない項目は `None` や空のまま。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Terms {
	pub author: String,
	pub contact: String,
	pub who: Option<Who>,
	pub business: Option<Business>,
	/// 作者の名前を出す必要があるか。
	pub credit: Option<bool>,
	pub change: Option<Change>,
	pub redistribute: Option<bool>,
	/// 作者が認めていない表現。
	pub refused: Vec<Content>,
	pub license: String,
	pub links: Vec<String>,
}

/// glTF の JSON から読む。VRM でなければ `None`。
pub fn read(json: &Value) -> Option<Terms> {
	let extensions = json.get("extensions")?;
	extensions
		.pointer("/VRMC_vrm/meta")
		.map(vrm1)
		.or_else(|| extensions.pointer("/VRM/meta").map(vrm0))
}

fn text(meta: &Value, key: &str) -> String {
	// 改行や長すぎる文で、画面を崩させない。
	let text = meta.get(key).and_then(Value::as_str).unwrap_or_default();
	text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect()
}

fn links(meta: &Value, keys: &[&str]) -> Vec<String> {
	let mut links: Vec<String> = keys.iter().map(|key| text(meta, key)).filter(|link| !link.is_empty()).collect();
	links.dedup();
	links
}

fn vrm0(meta: &Value) -> Terms {
	let allowed = |key: &str| match text(meta, key).to_ascii_lowercase().as_str() {
		"allow" => Some(true),
		"disallow" => Some(false),
		_ => None,
	};
	let license = text(meta, "licenseName");
	let open = license.starts_with("CC");
	let change = match license.as_str() {
		// 手を入れた物は配れないが、元のままなら配れる。
		"CC_BY_ND" | "CC_BY_NC_ND" => Some(Change::Keep),
		_ => open.then_some(Change::Share),
	};
	Terms {
		author: text(meta, "author"),
		contact: text(meta, "contactInformation"),
		who: match text(meta, "allowedUserName").as_str() {
			"OnlyAuthor" => Some(Who::Author),
			"ExplicitlyLicensedPerson" => Some(Who::Permitted),
			"Everyone" => Some(Who::Everyone),
			_ => None,
		},
		business: allowed("commercialUssageName").map(|yes| if yes { Business::Yes } else { Business::No }),
		credit: open.then_some(license != "CC0"),
		change,
		redistribute: if license == "Redistribution_Prohibited" {
			Some(false)
		} else {
			open.then_some(true)
		},
		refused: [("violentUssageName", Content::Violent), ("sexualUssageName", Content::Sexual)]
			.into_iter()
			.filter(|(key, _)| allowed(key) == Some(false))
			.map(|(_, content)| content)
			.collect(),
		license: if open {
			license.replace("CC_BY", "CC BY").replace('_', "-")
		} else {
			String::new()
		},
		links: links(meta, &["otherPermissionUrl", "otherLicenseUrl"]),
	}
}

/// VRM 1.0 は、書かれていない許可を「認めない」と読む決まり。
fn vrm1(meta: &Value) -> Terms {
	let allowed = |key: &str| meta.get(key).and_then(Value::as_bool).unwrap_or(false);
	let authors = meta.get("authors").and_then(Value::as_array).into_iter().flatten();
	Terms {
		author: authors
			.filter_map(Value::as_str)
			.collect::<Vec<_>>()
			.join(", ")
			.chars()
			.take(300)
			.collect(),
		contact: text(meta, "contactInformation"),
		who: Some(match text(meta, "avatarPermission").as_str() {
			"everyone" => Who::Everyone,
			"onlySeparatelyLicensedPerson" => Who::Permitted,
			_ => Who::Author,
		}),
		business: Some(match text(meta, "commercialUsage").as_str() {
			"corporation" => Business::Yes,
			"personalProfit" => Business::Personal,
			_ => Business::No,
		}),
		credit: Some(text(meta, "creditNotation") != "unnecessary"),
		change: Some(match text(meta, "modification").as_str() {
			"allowModificationRedistribution" => Change::Share,
			"allowModification" => Change::Keep,
			_ => Change::No,
		}),
		redistribute: Some(allowed("allowRedistribution")),
		refused: [
			("allowExcessivelyViolentUsage", Content::Violent),
			("allowExcessivelySexualUsage", Content::Sexual),
			("allowPoliticalOrReligiousUsage", Content::Political),
			("allowAntisocialOrHateUsage", Content::Hateful),
		]
		.into_iter()
		.filter(|(key, _)| !allowed(key))
		.map(|(_, content)| content)
		.collect(),
		license: String::new(),
		links: links(meta, &["licenseUrl", "otherLicenseUrl"]),
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	#[test]
	fn the_terms_of_both_vrm_versions_are_read() {
		let old = read(&json!({"extensions": {"VRM": {"meta": {
			"author": "A\n B", "allowedUserName": "ExplicitlyLicensedPerson", "violentUssageName": "Disallow", "sexualUssageName": "Allow",
			"commercialUssageName": "Allow", "licenseName": "CC_BY_NC_ND", "otherLicenseUrl": "https://example.com/a",
		}}}}))
		.unwrap();
		assert_eq!(
			(old.author.as_str(), old.who, old.business),
			("A B", Some(Who::Permitted), Some(Business::Yes))
		);
		assert_eq!(
			(old.license.as_str(), old.credit, old.change),
			("CC BY-NC-ND", Some(true), Some(Change::Keep))
		);
		assert_eq!(
			(old.refused, old.links),
			(vec![Content::Violent], vec!["https://example.com/a".to_string()])
		);
		let kept = read(&json!({"extensions": {"VRM": {"meta": {"licenseName": "Redistribution_Prohibited"}}}})).unwrap();
		assert_eq!((kept.redistribute, kept.credit, kept.who), (Some(false), None, None));

		let new = read(&json!({"extensions": {"VRMC_vrm": {"meta": {
			"authors": ["A", "B"], "commercialUsage": "personalProfit", "modification": "allowModification", "allowPoliticalOrReligiousUsage": true,
		}}}}))
		.unwrap();
		assert_eq!(
			(new.author.as_str(), new.who, new.business),
			("A, B", Some(Who::Author), Some(Business::Personal))
		);
		assert_eq!(
			(new.credit, new.change, new.redistribute),
			(Some(true), Some(Change::Keep), Some(false))
		);
		assert_eq!(new.refused, [Content::Violent, Content::Sexual, Content::Hateful]);
		assert_eq!(read(&json!({"asset": {"version": "2.0"}})), None);
	}
}
