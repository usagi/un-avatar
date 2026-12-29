//! Reads the YAML that Unity writes. Unity uses a small, regular part of YAML, so this covers that part only.

#[derive(Clone, Debug, PartialEq)]
pub enum Yaml {
	Null,
	Text(String),
	List(Vec<Yaml>),
	Map(Vec<(String, Yaml)>),
}

static NULL: Yaml = Yaml::Null;

impl Yaml {
	/// The value of `key`, or `Null` when it is absent.
	pub fn get(&self, key: &str) -> &Yaml {
		match self {
			Yaml::Map(m) => m.iter().find(|(k, _)| k == key).map_or(&NULL, |(_, v)| v),
			_ => &NULL,
		}
	}
	pub fn has(&self, key: &str) -> bool {
		matches!(self, Yaml::Map(m) if m.iter().any(|(k, _)| k == key))
	}
	pub fn text(&self) -> &str {
		if let Yaml::Text(s) = self { s } else { "" }
	}
	pub fn items(&self) -> &[Yaml] {
		if let Yaml::List(l) = self { l } else { &[] }
	}
	pub fn entries(&self) -> &[(String, Yaml)] {
		if let Yaml::Map(m) = self { m } else { &[] }
	}
	pub fn f32(&self) -> Option<f32> {
		self.text().parse().ok()
	}
	pub fn i64(&self) -> Option<i64> {
		self.text().parse().ok()
	}
	pub fn flag(&self) -> bool {
		self.i64().unwrap_or(0) != 0
	}
	/// Sets what a Unity property path such as `m_Materials.Array.data[1]` stands for.
	/// A place that the list does not have is ignored, as Unity does.
	pub fn put(&mut self, path: &str, value: &Yaml) {
		/// More than any real list. A broken file must not eat the memory.
		const LONGEST: usize = 1 << 20;
		if path.is_empty() {
			// An empty reference is written as an empty value.
			*self = match (&*self, value) {
				(Yaml::Map(m), Yaml::Null | Yaml::Text(_)) if m.iter().any(|(k, _)| k == "fileID") => {
					Yaml::Map(vec![("fileID".into(), Yaml::Text("0".into()))])
				}
				_ => value.clone(),
			};
			return;
		}
		if let Some(rest) = path.strip_prefix("Array.") {
			if !matches!(self, Yaml::List(_)) {
				*self = Yaml::List(Vec::new());
			}
			let Yaml::List(l) = self else { return };
			if rest == "size" {
				if let Some(n) = value.i64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n <= LONGEST) {
					// Unity fills new places with a copy of the last one.
					l.resize(n, l.last().cloned().unwrap_or(Yaml::Null));
				}
			} else if let Some((i, rest)) = rest.strip_prefix("data[").and_then(|r| r.split_once(']'))
				&& let Some(place) = i.parse::<usize>().ok().and_then(|i| l.get_mut(i))
			{
				place.put(rest.trim_start_matches('.'), value);
			}
			return;
		}
		let (key, rest) = path.split_once('.').unwrap_or((path, ""));
		if !matches!(self, Yaml::Map(_)) {
			*self = Yaml::Map(Vec::new());
		}
		let Yaml::Map(m) = self else { return };
		let at = m.iter().position(|(k, _)| k == key).unwrap_or_else(|| {
			m.push((key.to_string(), Yaml::Null));
			m.len() - 1
		});
		// Weights are left out when they are all zero, so this list alone makes room.
		if key == "m_BlendShapeWeights"
			&& let Some(i) = rest
				.strip_prefix("Array.data[")
				.and_then(|r| r.strip_suffix(']')?.parse::<usize>().ok())
			&& i < LONGEST
			&& m[at].1.items().len() <= i
		{
			let mut all = m[at].1.items().to_vec();
			all.resize(i + 1, Yaml::Text("0".into()));
			m[at].1 = Yaml::List(all);
		}
		m[at].1.put(rest, value);
	}
	/// Reads `{x: 0, y: 0, ...}` by key.
	pub fn floats<const N: usize>(&self, keys: [&str; N]) -> Option<[f32; N]> {
		let mut out = [0.0; N];
		for (o, k) in out.iter_mut().zip(keys) {
			*o = self.get(k).f32()?;
		}
		Some(out)
	}
}

/// One `--- !u!<class> &<file id>` document.
#[derive(Clone, Debug)]
pub struct Document {
	pub class: u32,
	pub id: i64,
	/// The type name Unity writes above the fields, such as `Transform`.
	pub kind: String,
	pub body: Yaml,
	/// It only stands for an object of a nested prefab.
	pub stripped: bool,
}

impl Document {
	pub fn is_transform(&self) -> bool {
		matches!(self.class, 4 | 224)
	}
	/// The transform that has nothing above it.
	pub fn is_root(&self) -> bool {
		self.is_transform() && self.body.get("m_Father").get("fileID").i64().unwrap_or(0) == 0
	}
}

pub fn documents(source: &str) -> Vec<Document> {
	let mut out = Vec::new();
	for part in source.split("\n--- !u!").skip(1) {
		let (head, body) = part.split_once('\n').unwrap_or((part, ""));
		let mut words = head.split_whitespace();
		let class = words.next().and_then(|w| w.parse().ok());
		let id = words.next().and_then(|w| w.strip_prefix('&')).and_then(|w| w.parse().ok());
		let (Some(class), Some(id)) = (class, id) else { continue };
		if let Yaml::Map(mut m) = parse(body)
			&& let Some((kind, body)) = m.pop()
		{
			out.push(Document {
				class,
				id,
				kind,
				body,
				stripped: words.next() == Some("stripped"),
			});
		}
	}
	out
}

pub fn parse(source: &str) -> Yaml {
	let (mut lines, mut gaps, mut gap) = (Vec::new(), Vec::new(), 0);
	for l in source.lines().filter(|l| !l.starts_with('%') && !l.starts_with("---")) {
		if l.trim().is_empty() {
			gap += 1;
			continue;
		}
		lines.push((l.len() - l.trim_start_matches(' ').len(), l.trim_start_matches(' ')));
		gaps.push(std::mem::take(&mut gap));
	}
	let mut p = Parser { lines, gaps, at: 0 };
	p.lines.first().map(|l| l.0).map_or(Yaml::Null, |indent| p.block(indent))
}

struct Parser<'a> {
	/// Indent and the rest of each line. Entering a list item rewrites its line to the part after `- `.
	lines: Vec<(usize, &'a str)>,
	/// How many empty lines come before each line. Inside text, they are its line breaks.
	gaps: Vec<usize>,
	at: usize,
}

fn is_item(line: &str) -> bool {
	line == "-" || line.starts_with("- ")
}

/// Splits `key: value`. A key is quoted only when it needs to be.
fn key(line: &str) -> Option<(String, &str)> {
	if line.starts_with('"') || line.starts_with('\'') {
		let end = quote_end(line)?;
		let rest = line[end..].strip_prefix(':')?;
		return Some((unquote(&line[..end]), rest.trim_start()));
	}
	if let Some(k) = line.strip_suffix(':')
		&& !k.contains(": ")
	{
		return Some((k.to_string(), ""));
	}
	line.split_once(": ").map(|(k, v)| (k.to_string(), v.trim_start()))
}

impl<'a> Parser<'a> {
	fn block(&mut self, indent: usize) -> Yaml {
		if is_item(self.lines[self.at].1) {
			self.list(indent)
		} else {
			self.map(indent)
		}
	}

	fn list(&mut self, indent: usize) -> Yaml {
		let mut out = Vec::new();
		while let Some(&(i, line)) = self.lines.get(self.at).filter(|l| l.0 == indent && is_item(l.1)) {
			let rest = line[1..].trim_start();
			if rest.is_empty() {
				self.at += 1;
				out.push(self.nested(i, false));
			} else if is_item(rest) || (!rest.starts_with(['{', '[']) && key(rest).is_some()) {
				let inner = i + line.len() - rest.len();
				self.lines[self.at] = (inner, rest);
				out.push(self.block(inner));
			} else {
				self.at += 1;
				out.push(self.value(rest, i));
			}
		}
		Yaml::List(out)
	}

	fn map(&mut self, indent: usize) -> Yaml {
		let mut out = Vec::new();
		while let Some(&(i, line)) = self.lines.get(self.at).filter(|l| l.0 == indent && !is_item(l.1)) {
			self.at += 1;
			let Some((k, v)) = key(line) else { continue };
			let v = if v.is_empty() { self.nested(i, true) } else { self.value(v, i) };
			out.push((k, v));
		}
		Yaml::Map(out)
	}

	fn nested(&mut self, indent: usize, in_map: bool) -> Yaml {
		match self.lines.get(self.at) {
			Some(&(i, _)) if i > indent => self.block(i),
			// A list may sit at the same indent as its key.
			Some(&(i, l)) if in_map && i == indent && is_item(l) => self.list(i),
			_ => Yaml::Null,
		}
	}

	/// A value that starts on the line of its key and may run over the next lines.
	fn value(&mut self, first: &str, indent: usize) -> Yaml {
		let mut s = first.trim_end().to_string();
		let open = |s: &str| match s.as_bytes()[0] {
			b'{' | b'[' => flow_open(s),
			b'"' | b'\'' => quote_end(s).is_none(),
			_ => true,
		};
		let plain = !s.starts_with(['{', '[', '"', '\'']);
		while open(&s)
			&& let Some(&(i, l)) = self.lines.get(self.at)
			&& (!plain || i > indent)
		{
			if s.starts_with('"') && s.ends_with('\\') {
				s.pop();
			} else if self.gaps[self.at] > 0 {
				s.extend(std::iter::repeat_n('\n', self.gaps[self.at]));
			} else {
				s.push(' ');
			}
			s.push_str(l.trim_end());
			self.at += 1;
		}
		flow(&mut s.as_str(), 0)
	}
}

fn flow_open(s: &str) -> bool {
	let (mut depth, mut rest) = (0i32, s);
	while let Some(c) = rest.chars().next() {
		if c == '"'
			&& let Some(n) = quote_end(rest)
		{
			rest = &rest[n..];
			continue;
		}
		depth += match c {
			'{' | '[' => 1,
			'}' | ']' => -1,
			_ => 0,
		};
		rest = &rest[c.len_utf8()..];
	}
	depth > 0
}

/// Where the quoted text that starts `s` ends, just past the closing quote.
fn quote_end(s: &str) -> Option<usize> {
	let b = s.as_bytes();
	let mut i = 1;
	while i < b.len() {
		match (b[0], b[i]) {
			(b'"', b'\\') => i += 1,
			(b'\'', b'\'') if b.get(i + 1) == Some(&b'\'') => i += 1,
			(q, c) if q == c => return Some(i + 1),
			_ => {}
		}
		i += 1;
	}
	None
}

fn unquote(s: &str) -> String {
	let inner = &s[1..s.len() - 1];
	if s.starts_with('\'') {
		return inner.replace("''", "'");
	}
	// Unity writes text outside ASCII as UTF-16 code units.
	let mut units = Vec::new();
	let mut chars = inner.chars();
	while let Some(c) = chars.next() {
		if c != '\\' {
			units.extend(c.encode_utf16(&mut [0; 2]).iter());
			continue;
		}
		let hex = |n: usize, chars: &mut std::str::Chars| {
			let digits = chars.by_ref().take(n).collect::<String>();
			u32::from_str_radix(&digits, 16).unwrap_or(0xFFFD)
		};
		match chars.next() {
			Some('u') => units.push(hex(4, &mut chars) as u16),
			Some('x') => units.push(hex(2, &mut chars) as u16),
			Some('U') => {
				let c = char::from_u32(hex(8, &mut chars)).unwrap_or('\u{FFFD}');
				units.extend(c.encode_utf16(&mut [0; 2]).iter());
			}
			Some(c) => {
				let c = match c {
					'n' => '\n',
					't' => '\t',
					'r' => '\r',
					'0' => '\0',
					'e' => '\x1B',
					c => c,
				};
				units.extend(c.encode_utf16(&mut [0; 2]).iter());
			}
			None => {}
		}
	}
	String::from_utf16_lossy(&units)
}

/// Unity nests a few levels. Files that go deeper are broken, and the rest is read as text.
const DEEPEST_FLOW: usize = 32;

fn flow(s: &mut &str, depth: usize) -> Yaml {
	*s = s.trim_start();
	match s.as_bytes().first().filter(|_| depth < DEEPEST_FLOW) {
		Some(b'{') => {
			let mut out = Vec::new();
			*s = s[1..].trim_start();
			while !s.is_empty() && !s.starts_with('}') {
				let Some(n) = s.find(':') else { break };
				let k = s[..n].trim().to_string();
				*s = s[n + 1..].trim_start();
				out.push((k, flow_item(s, depth + 1)));
				*s = s.trim_start().trim_start_matches(',').trim_start();
			}
			*s = s.get(1..).unwrap_or("");
			Yaml::Map(out)
		}
		Some(b'[') => {
			let mut out = Vec::new();
			*s = s[1..].trim_start();
			while !s.is_empty() && !s.starts_with(']') {
				let before = s.len();
				out.push(flow_item(s, depth + 1));
				*s = s.trim_start().trim_start_matches(',').trim_start();
				if s.len() == before {
					break;
				}
			}
			*s = s.get(1..).unwrap_or("");
			Yaml::List(out)
		}
		_ => scalar(s, false),
	}
}

fn flow_item(s: &mut &str, depth: usize) -> Yaml {
	if s.starts_with(['{', '[']) && depth < DEEPEST_FLOW {
		flow(s, depth)
	} else {
		scalar(s, true)
	}
}

fn scalar(s: &mut &str, inside: bool) -> Yaml {
	if s.starts_with(['"', '\''])
		&& let Some(n) = quote_end(s)
	{
		let t = unquote(&s[..n]);
		*s = &s[n..];
		return Yaml::Text(t);
	}
	let n = if inside {
		s.find([',', ']', '}']).unwrap_or(s.len())
	} else {
		s.len()
	};
	let t = s[..n].trim();
	*s = &s[n..];
	if t.is_empty() { Yaml::Null } else { Yaml::Text(t.to_string()) }
}

#[cfg(test)]
mod tests {
	use super::*;

	/// 壊れた書類や悪意のある書類でも、止まらず、落ちない。
	#[test]
	fn broken_text_never_hangs_or_overflows() {
		for text in [
			"a:\n- - - \n -\n",
			"a: [[[",
			"- {a: {b",
			"a:\n  - b\n - c\n",
			"\t- :\n:\n",
			"a:   x",
		] {
			for cut in 0..=text.len() {
				parse(&text[..cut]);
			}
		}
		parse(&format!("a: {}", "[".repeat(200_000)));
		parse(&format!("a: {}", "{a: ".repeat(100_000)));
	}

	#[test]
	fn empty_lines_inside_text_are_line_breaks() {
		let v = parse("a:\n  - name: 'Outer\n\n      OFF'\n    b: one\n      two\n\n  c: 3\n");
		let first = &v.get("a").items()[0];
		assert_eq!((first.get("name").text(), first.get("b").text()), ("Outer\nOFF", "one two"));
	}

	#[test]
	fn reads_what_unity_writes() {
		let docs = documents(
			"%YAML 1.1\n%TAG !u! tag:unity3d.com,2011:\n--- !u!1 &12\nGameObject:\n  m_Component:\n  - component: {fileID: 3}\n  - component: {fileID: -4, guid: ab,\n      type: 3}\n  m_Name: \"\\u80F8 a\\\n    b\"\n  m_Empty: \n  m_Long: one\n    two\n  m_List: []\n--- !u!4 &5 stripped\nTransform:\n  m_Bindings:\n  - Mesh:\n      path: Body: b\n    Name: x\n  - Mesh:\n      path: \n    Name: y\n",
		);
		let go = &docs[0];
		assert_eq!((go.class, go.id, go.kind.as_str()), (1, 12, "GameObject"));
		let parts = go.body.get("m_Component").items();
		assert_eq!(parts[0].get("component").get("fileID").i64(), Some(3));
		assert_eq!(parts[1].get("component").get("type").i64(), Some(3));
		assert_eq!(go.body.get("m_Name").text(), "胸 ab");
		assert_eq!(go.body.get("m_Empty"), &Yaml::Null);
		assert_eq!(go.body.get("m_Long").text(), "one two");
		assert_eq!(go.body.get("m_List"), &Yaml::List(vec![]));
		let list = docs[1].body.get("m_Bindings").items();
		assert_eq!(list[0].get("Mesh").get("path").text(), "Body: b");
		assert_eq!(list[1].get("Name").text(), "y");
	}

	#[test]
	fn a_change_to_a_place_that_is_not_there_is_ignored() {
		let mut v = parse("m_Materials:\n- 1\nm_BlendShapeWeights: []\n");
		v.put("m_Materials.Array.data[1]", &Yaml::Text("2".into()));
		v.put("m_BlendShapeWeights.Array.data[1]", &Yaml::Text("3".into()));
		let list = |k: &str| v.get(k).items().iter().map(Yaml::text).collect::<Vec<_>>();
		assert_eq!((list("m_Materials"), list("m_BlendShapeWeights")), (vec!["1"], vec!["0", "3"]));
	}
}
