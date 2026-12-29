//! 別の PC の U.N. Motion を探し、合言葉でつなぐ画面の中身。

use un_avatar_zenoh::lan::Found;

/// 書きかけのつなぎ先。つながるまで、アバターの設定は変えない。
#[derive(Clone, Debug, Default)]
pub struct Link {
	/// どのアバターの分か。
	pub owner: String,
	/// 選んだ相手の名前。住所を打ち込んだ時は空。
	pub name: String,
	/// 相手の送り手ごとの住所。U.N. Motion は入力ごとに別の番号で待つ。先頭が欄に出る。
	pub senders: Vec<Vec<String>>,
	pub code: Secret,
	pub step: Step,
	pub found: Option<Vec<Pc>>,
}

/// 打ちかけの合言葉。記録に混ざらないよう、中身を出さない。
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.write_str("***")
	}
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
	#[default]
	Idle,
	Looking,
	/// 探せなかった。
	NoSearch,
	Checking,
	/// 相手は居るが、合言葉が違う。
	Refused,
	/// 相手の住所が、待ち始めた後で変わった。
	Moved,
	NoAnswer,
}

impl Link {
	pub fn address(&self) -> &str {
		self.senders.iter().flatten().next().map_or("", String::as_str)
	}

	pub fn busy(&self) -> bool {
		matches!(self.step, Step::Looking | Step::Checking)
	}
}

/// 見つけた PC。同じ名前の送り手は、1台にまとめる。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pc {
	pub name: String,
	/// 空なら、古い版の U.N. アプリの PC。
	pub senders: Vec<Vec<String>>,
}

impl Pc {
	/// 選ぶ部品に出す名前。
	pub fn label(&self) -> Option<String> {
		let first = self.senders.iter().flatten().next()?;
		let ip = first.rsplit_once(':').map_or(first.as_str(), |(ip, _)| ip);
		Some(if self.name.is_empty() {
			first.clone()
		} else {
			format!("{} ({ip})", self.name)
		})
	}
}

/// IPv4 の住所だけを使う。
pub fn gather(found: Vec<Found>) -> Vec<Pc> {
	let mut pcs: Vec<Pc> = Vec::new();
	for sender in found {
		let addresses: Vec<String> = sender.addresses.iter().filter(|a| a.is_ipv4()).map(ToString::to_string).collect();
		let name = sender.name.unwrap_or_default();
		let senders = if addresses.is_empty() { Vec::new() } else { vec![addresses] };
		match pcs.iter_mut().find(|pc| !name.is_empty() && pc.name == name) {
			Some(pc) => pc.senders.extend(senders),
			None => pcs.push(Pc { name, senders }),
		}
	}
	// 見つけた順は毎回変わる。同じ PC がいつも同じ住所で出るように。
	pcs.iter_mut().for_each(|pc| pc.senders.sort());
	pcs
}
