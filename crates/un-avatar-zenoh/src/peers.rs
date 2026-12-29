//! 動きを受け取る、別の PC の控え。
//!
//! 合言葉は秘密なので、人に渡すこともあるアバターの設定には書かず、このファイルだけに置く。
//! 窓が書き、レンダラーが読む。命令や環境変数では渡さない。

use std::{
	net::{SocketAddr, ToSocketAddrs as _},
	path::Path,
	time::Duration,
};

use un_motion_frame_zenoh::{
	Error,
	lan::{self, Code, Pass, Trouble},
	local::Lan,
};

pub const FILE: &str = "motion-peers.json";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
	/// 相手が名乗った名前。住所を打ち込んだ時は空。
	pub name: String,
	/// `192.168.1.20:47447` の形。
	pub address: String,
	/// 同じ PC の、ほかの送り手の住所。U.N. Motion は入力ごとに別の番号で待ち、互いの動きを中継しない。
	pub more: Vec<String>,
	pub code: Code,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Peers(Vec<Peer>);

impl Peers {
	/// ファイルが無ければ空。
	pub fn load(path: &Path) -> Result<Self, String> {
		let text = match std::fs::read_to_string(path) {
			Ok(text) => text,
			Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
			Err(e) => return Err(format!("{}: {e}", path.display())),
		};
		// 読めない理由には中身が混ざりうるので、出さない。
		let broken = || format!("{} is not readable as a list of PCs", path.display());
		let list: Vec<serde_json::Value> = serde_json::from_str(&text).map_err(|_| broken())?;
		let peers = list.iter().map(|peer| {
			let text = |key: &str| peer.get(key).and_then(serde_json::Value::as_str);
			Some(Peer {
				name: text("name").unwrap_or_default().to_owned(),
				address: text("address")?.to_owned(),
				more: peer
					.get("more")
					.and_then(serde_json::Value::as_array)
					.into_iter()
					.flatten()
					.filter_map(|a| a.as_str().map(str::to_owned))
					.collect(),
				code: Code::parse(text("code")?)?,
			})
		});
		peers.collect::<Option<_>>().map(Self).ok_or_else(broken)
	}

	pub fn save(&self, path: &Path) -> Result<(), String> {
		let list: Vec<_> = self
			.0
			.iter()
			.map(|p| serde_json::json!({ "name": p.name, "address": p.address, "more": p.more, "code": p.code.reveal() }))
			.collect();
		let new = path.with_extension("json.tmp");
		let write = || {
			if let Some(dir) = path.parent() {
				std::fs::create_dir_all(dir)?;
			}
			let mut open = std::fs::OpenOptions::new();
			open.write(true).create(true).truncate(true);
			#[cfg(unix)]
			std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
			std::io::Write::write_all(&mut open.open(&new)?, format!("{:#}\n", serde_json::Value::from(list)).as_bytes())?;
			std::fs::rename(&new, path)
		};
		write().map_err(|e| {
			let _ = std::fs::remove_file(&new);
			format!("{}: {e}", path.display())
		})
	}

	pub fn at(&self, address: &str) -> Option<&Peer> {
		self.0.iter().find(|p| p.address == address)
	}

	/// 探して見つけた相手の控え。住所が変わっていれば、同じ名前の物を使う。
	pub fn known(&self, name: &str, addresses: &[String]) -> Option<&Peer> {
		addresses
			.iter()
			.find_map(|a| self.at(a))
			.or_else(|| self.0.iter().find(|p| !name.is_empty() && p.name == name))
	}

	/// 同じ住所か、同じ名前の古い控えを置き換える。
	pub fn keep(&mut self, peer: Peer) {
		self.0
			.retain(|p| p.address != peer.address && (peer.name.is_empty() || p.name != peer.name));
		self.0.push(peer);
	}

	pub fn forget(&mut self, address: &str) {
		self.0.retain(|p| p.address != address);
	}

	/// 旧設定の相手も、合言葉を確認してから接続する。
	pub fn lan(&self, addresses: impl IntoIterator<Item = String>) -> Result<Lan, Error> {
		let mut lan = Lan::default();
		let mut code: Option<&Code> = None;
		for address in addresses {
			let Some(peer) = self.at(&address) else {
				return Err(Error::transport("Pair this PC again in Motion settings with its UNLink code"));
			};
			if code.is_some_and(|c| *c != peer.code) {
				return Err(Error::transport("one avatar cannot follow PCs with different codes"));
			}
			code = Some(&peer.code);
			for address in std::iter::once(&peer.address).chain(&peer.more) {
				lan.connect.push(lan::connect_to(resolve(address)?));
			}
		}
		lan.pass = code.map(Pass::new).transpose()?;
		Ok(lan)
	}
}

/// Only explicit loopback literals in old profiles can safely become local IPC.
pub fn local_endpoint(address: &str) -> bool {
	address
		.trim()
		.parse::<SocketAddr>()
		.is_ok_and(|a| a.ip().is_loopback() && a.port() != 0)
}

fn resolve(address: &str) -> Result<SocketAddr, Error> {
	let all: Vec<_> = address.to_socket_addrs().map_err(Error::transport)?.collect();
	let first = all.iter().find(|a| a.is_ipv4()).or(all.first());
	first.copied().ok_or_else(|| Error::transport(format!("{address} was not found")))
}

/// 送り手ごとに、この合言葉でつながる住所を1つずつ返す。`senders` は、送り手ごとの住所の並び。
///
/// 1つもつながらなければ、いちばん手がかりになる理由。一部だけなら、返事の無い送り手も残す。後から始まればつながる。
pub fn check(senders: &[Vec<String>], code: &Code, wait: Duration) -> Result<Vec<String>, Trouble> {
	let answers: Vec<_> = std::thread::scope(|scope| {
		let asked: Vec<_> = senders.iter().map(|sender| scope.spawn(|| check_one(sender, code, wait))).collect();
		asked
			.into_iter()
			.map(|a| {
				a.join()
					.unwrap_or_else(|_| Err(Trouble::Other(std::io::Error::other("the check stopped"))))
			})
			.collect()
	});
	if !answers.iter().any(Result::is_ok) {
		return Err(answers
			.into_iter()
			.filter_map(Result::err)
			.min_by_key(told)
			.unwrap_or(Trouble::NoAnswer));
	}
	let (joined, silent): (Vec<_>, Vec<_>) = answers.into_iter().zip(senders).partition(|(answer, _)| answer.is_ok());
	let mut addresses: Vec<String> = joined.into_iter().filter_map(|(answer, _)| answer.ok()).collect();
	let ip = |address: &str| address.rsplit_once(':').map(|(ip, _)| ip.to_owned());
	let near = ip(&addresses[0]);
	addresses.extend(
		silent
			.into_iter()
			.filter_map(|(_, sender)| sender.iter().find(|a| ip(a) == near).or(sender.first()).cloned()),
	);
	Ok(addresses)
}

fn told(trouble: &Trouble) -> u8 {
	match trouble {
		Trouble::Moved => 1,
		Trouble::Refused => 2,
		Trouble::Other(_) => 3,
		Trouble::NoAnswer => 4,
	}
}

fn check_one(addresses: &[String], code: &Code, wait: Duration) -> Result<String, Trouble> {
	let pass = Pass::new(code)?;
	let answers: Vec<_> = std::thread::scope(|scope| {
		let asked: Vec<_> = addresses
			.iter()
			.map(|address| {
				scope.spawn(|| lan::check(&pass, resolve(address).map_err(|_| Trouble::NoAnswer)?, wait).map(|()| address.clone()))
			})
			.collect();
		asked
			.into_iter()
			.map(|a| {
				a.join()
					.unwrap_or_else(|_| Err(Trouble::Other(std::io::Error::other("the check stopped"))))
			})
			.collect()
	});
	answers
		.into_iter()
		.min_by_key(|answer| answer.as_ref().err().map_or(0, told))
		.unwrap_or(Err(Trouble::NoAnswer))
}

#[cfg(test)]
mod tests {
	use super::*;

	fn peer(name: &str, address: &str, code: &str) -> Peer {
		Peer {
			name: name.into(),
			address: address.into(),
			more: Vec::new(),
			code: Code::parse(code).unwrap(),
		}
	}

	#[test]
	fn codes_stay_in_the_file_and_follow_a_pc_that_moved() {
		let path = std::env::temp_dir().join(format!("un-avatar-peers-{}.json", std::process::id()));
		assert_eq!(Peers::load(&path), Ok(Peers::default()));
		let mut peers = Peers::default();
		peers.keep(Peer {
			more: vec!["192.0.2.10:47448".into()],
			..peer("STUDIO", "192.0.2.10:47447", "ABCD-EFGH-JKMN")
		});
		peers.keep(peer("", "192.0.2.11:47447", "0000-1111-2222"));
		peers.save(&path).unwrap();
		assert_eq!(Peers::load(&path).as_ref(), Ok(&peers));
		assert!(!format!("{peers:?}").contains("ABCD"));

		let moved = ["192.0.2.99:47447".to_owned()];
		assert_eq!(peers.known("STUDIO", &moved).unwrap().code.reveal(), "ABCD-EFGH-JKMN");
		assert_eq!(peers.known("", &moved), None);
		peers.keep(peer("STUDIO", &moved[0], "ABCD-EFGH-JKMN"));
		assert_eq!((peers.0.len(), peers.at("192.0.2.10:47447")), (2, None));

		std::fs::write(&path, r#"[{"address":"a:1","code":"SECRET"}]"#).unwrap();
		assert!(!Peers::load(&path).unwrap_err().contains("SECRET"));
		std::fs::remove_file(&path).unwrap();
	}

	#[test]
	fn only_a_known_pc_is_joined_with_its_code() {
		let mut peers = Peers::default();
		peers.keep(peer("", "127.0.0.1:47450", "ABCD-EFGH-JKMN"));
		assert!(peers.lan(["127.0.0.1:47447".to_owned()]).is_err());
		let new = peers.lan(["127.0.0.1:47450".to_owned()]).unwrap();
		assert!(new.connect[0].starts_with("quic/127.0.0.1:47450") && new.pass.is_some());
		peers.keep(peer("", "127.0.0.1:47451", "0000-1111-2222"));
		assert!(peers.lan(["127.0.0.1:47450".to_owned(), "127.0.0.1:47451".to_owned()]).is_err());
	}

	/// 合言葉が合えば、同じ PC の送り手すべてから届き、違えば理由が分かる。この PC の中だけで試す。
	#[test]
	fn motion_arrives_from_every_sender_only_with_the_right_code() {
		use un_motion_frame_zenoh::{Publisher, ZenohSessionBackend, ZenohTopicStrategy, local};
		let code = Code::generate().unwrap();
		let strategy = ZenohTopicStrategy {
			base_key_expr: "test/code".into(),
			..Default::default()
		};
		let mut senders = Vec::new();
		let mut motion = Vec::new();
		for _ in 0..2 {
			let here = lan::free_address("127.0.0.1".parse().unwrap()).unwrap();
			let session = local::open_lan(&Lan {
				pass: Some(Pass::new(&code).unwrap()),
				listen: vec![lan::listen_at(here, "STUDIO")],
				..Default::default()
			})
			.unwrap();
			senders.push(vec![here.to_string()]);
			motion.push(Publisher::new(ZenohSessionBackend::from_session(session)).with_strategy(strategy.clone()));
		}
		let wait = Duration::from_secs(2);
		let wrong = Code::generate().unwrap();
		assert!(matches!(check(&senders, &wrong, wait), Err(Trouble::Refused)));
		// 返事の無い送り手が混じっても、居る相手とはつながる。
		let mut asked = vec![vec!["127.0.0.1:9".to_owned()]];
		asked.extend(senders.clone());
		let all = check(&asked, &code, wait).unwrap();
		assert_eq!(all, [senders.concat(), asked[0].clone()].concat());

		let mut peers = Peers::default();
		peers.keep(Peer {
			name: "STUDIO".into(),
			address: all[0].clone(),
			more: all[1..].to_vec(),
			code,
		});
		let receiver = crate::UnAvatarZenohReceiver::declare_zenoh_many(&peers.lan([all[0].clone()]).unwrap(), [strategy])
			.unwrap()
			.remove(0);
		let mut seen = [false; 2];
		for _ in 0..100 {
			for (i, motion) in motion.iter_mut().enumerate() {
				motion.send(&crate::tests::make_frame(i as u64)).unwrap();
			}
			for frame in receiver.recv_batch_timeout(8, Duration::from_millis(100)) {
				seen[frame.header.sequence as usize] = true;
			}
			if seen == [true; 2] {
				return;
			}
		}
		panic!("both senders must be received: {seen:?}");
	}
}
