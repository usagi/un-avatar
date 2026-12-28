//! Local, model-specific adjustments. Never serialize local paths into exported avatars.
use crate::UnaDocument;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
	collections::BTreeMap,
	fs, io,
	path::{Path, PathBuf},
};

pub type Values = BTreeMap<usize, BTreeMap<String, u8>>;
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuntimeFit {
	pub directory: Option<PathBuf>,
	original: Vec<(usize, usize, usize, f32)>,
}
#[derive(Serialize, Deserialize)]
pub struct Record {
	pub version: u32,
	pub outfit: String,
	pub values: Values,
}
pub fn root() -> Option<PathBuf> {
	#[cfg(windows)]
	let base = std::env::var_os("APPDATA").map(PathBuf::from);
	#[cfg(not(windows))]
	let base = std::env::var_os("XDG_CONFIG_HOME")
		.map(PathBuf::from)
		.or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
	base.filter(|b| b.is_absolute()).map(|b| b.join("UN Avatar/fitting/v1"))
}
pub fn folder(root: &Path, source: &[u8]) -> PathBuf {
	root.join(format!("{:x}", Sha256::digest(source)))
}
pub fn file(dir: &Path, id: &str) -> PathBuf {
	dir.join(format!("{:x}.json", Sha256::digest(id.as_bytes())))
}
pub fn read(dir: &Path, id: &str) -> io::Result<Values> {
	let path = file(dir, id);
	let meta = match fs::metadata(&path) {
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Values::new()),
		other => other?,
	};
	if meta.len() > 4 * 1024 * 1024 {
		return Err(io::Error::other("oversized fitting file"));
	}
	let r: Record = serde_json::from_slice(&fs::read(path)?)?;
	if r.version != 1 || r.outfit != id || r.values.values().flat_map(|m| m.values()).any(|v| *v > 100) {
		return Err(io::Error::other("invalid fitting record"));
	}
	Ok(r.values)
}
/// Bind the loaded model even before the first save in a new installation.
pub fn attach(doc: &mut UnaDocument, path: &Path) -> io::Result<()> {
	if doc.unavatar.is_none() {
		return Ok(());
	}
	let Some(root) = root() else { return Ok(()) };
	let mut hash = Sha256::new();
	io::copy(&mut fs::File::open(path)?, &mut hash)?;
	doc.runtime_state.fitting.directory = Some(root.join(format!("{:x}", hash.finalize())));
	Ok(())
}
pub fn restore(doc: &mut UnaDocument) {
	if let Some(s) = doc.scene.as_mut() {
		for (m, p, i, v) in doc.runtime_state.fitting.original.drain(..) {
			if let Some(w) = s
				.meshes
				.get_mut(m)
				.and_then(|g| g.get_mut(p))
				.and_then(|g| g.default_morph_weights.get_mut(i))
			{
				*w = v
			}
		}
	}
}
pub fn apply(doc: &mut UnaDocument, id: &str) -> io::Result<()> {
	let Some(dir) = doc.runtime_state.fitting.directory.as_ref() else {
		return Ok(());
	};
	let values = read(dir, id)?;
	restore(doc);
	apply_values(doc, values)
}
fn apply_values(doc: &mut UnaDocument, values: Values) -> io::Result<()> {
	let Some(s) = doc.scene.as_mut() else { return Ok(()) };
	for (node, keys) in values {
		let Some(m) = s.nodes.get(node).and_then(|n| n.mesh) else {
			continue;
		};
		if s.nodes.iter().filter(|n| n.mesh == Some(m)).count() != 1 {
			continue;
		}
		let Some(parts) = s.meshes.get_mut(m) else { continue };
		for (p, part) in parts.iter_mut().enumerate() {
			for (i, name) in part.morph_target_names.iter().enumerate().take(part.morph_targets.len()) {
				if let Some(&v) = keys.get(name) {
					if part.default_morph_weights.len() <= i {
						part.default_morph_weights.resize(i + 1, 0.)
					}
					let old = std::mem::replace(&mut part.default_morph_weights[i], v as f32 / 100.);
					doc.runtime_state.fitting.original.push((m, p, i, old));
				}
			}
		}
	}
	Ok(())
}
