//! 衣装の見た目。文字ではなく、絵で選べるようにする。
//!
//! 初めは `.unavatar` に入っている見本を使い、一度着た衣装は、舞台で見た本人の姿に置き換えて覚える。

use crate::picture::Picture;
use serde::Deserialize;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use un_avatar_core::fidelity::{self, Fidelity};

/// 覚えておく絵の高さ。カードを 2 倍の倍率で描いても粗くならない大きさ。
const HEIGHT: u32 = 360;
const MAX_JSON: u32 = 64 << 20;
const MAX_IMAGE: u64 = 32 << 20;

/// 衣装1着の姿。
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
	pub id: String,
	pub picture: Picture,
	/// 見本ではなく、舞台で見た本人の姿か。
	pub worn: bool,
}

#[derive(Deserialize)]
struct Gltf {
	#[serde(default, rename = "bufferViews")]
	buffer_views: Vec<View>,
	extensions: Option<Extensions>,
}

#[derive(Deserialize)]
struct View {
	#[serde(default)]
	buffer: u32,
	#[serde(default, rename = "byteOffset")]
	offset: u64,
	#[serde(rename = "byteLength")]
	len: u64,
}

#[derive(Deserialize)]
struct Extensions {
	#[serde(rename = "UN_avatar")]
	avatar: Option<Avatar>,
}

#[derive(Deserialize)]
struct Avatar {
	wardrobe: Option<Wardrobe>,
}

#[derive(Deserialize)]
struct Wardrobe {
	#[serde(default)]
	sets: Vec<Set>,
}

#[derive(Deserialize)]
struct Set {
	id: String,
	#[serde(default, rename = "previewImages")]
	images: Vec<Image>,
}

#[derive(Deserialize)]
struct Image {
	#[serde(default)]
	view: String,
	#[serde(rename = "bufferView")]
	buffer_view: Option<usize>,
}

/// 衣装の絵のありか。
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
	/// 衣装を中に持つアバター。
	One(PathBuf),
	/// 衣装ごとのファイル。衣装の ID と場所。
	Each(Vec<(String, PathBuf)>),
}

impl Source {
	/// その衣装の姿を覚える時の、目印になるファイル。
	pub fn file(&self, outfit: &str) -> Option<&Path> {
		match self {
			Self::One(model) => Some(model),
			Self::Each(list) => list.iter().find(|(id, _)| id == outfit).map(|(_, path)| path.as_path()),
		}
	}
}

pub fn read_all(source: &Source, home: Option<&Path>) -> Result<Vec<Look>, String> {
	match source {
		Source::One(model) => read(model, home),
		Source::Each(list) => Ok(list
			.iter()
			.filter_map(|(id, path)| {
				let kept = home.and_then(|home| load(&home.join(file_name(&stamp(path), id))));
				let worn = kept.is_some();
				Some(Look {
					id: id.clone(),
					picture: kept.or_else(|| thumbnail(path))?,
					worn,
				})
			})
			.collect()),
	}
}

/// モデルのファイルから分かる、姿のほかのこと。
#[derive(Clone, Debug, Default)]
pub struct About {
	/// VRM の作者が決めた約束。
	pub terms: Option<crate::terms::Terms>,
	/// 何が元どおりに出るか。
	pub fidelity: Option<Fidelity>,
}

pub fn read_about(model: &Path) -> Result<About, String> {
	let (_, json, _) = open(model)?;
	let json: serde_json::Value = serde_json::from_slice(&json).map_err(|e| format!("{}: {e}", model.display()))?;
	Ok(About {
		terms: crate::terms::read(&json),
		fidelity: fidelity::read(&json),
	})
}

/// VRM が自分で持っている、見本の絵。まだ着ていない衣装を、棚で見分けるために使う。
fn thumbnail(vrm: &Path) -> Option<Picture> {
	let (mut file, json, data) = open(vrm).ok()?;
	let json: serde_json::Value = serde_json::from_slice(&json).ok()?;
	let vrm0 = || {
		let texture = json.pointer("/extensions/VRM/meta/texture")?.as_u64()?;
		json.get("textures")?.get(usize::try_from(texture).ok()?)?.get("source")?.as_u64()
	};
	let image = json
		.pointer("/extensions/VRMC_vrm/meta/thumbnailImage")
		.and_then(serde_json::Value::as_u64)
		.or_else(vrm0)?;
	let view = json.get("images")?.get(usize::try_from(image).ok()?)?.get("bufferView")?.as_u64()?;
	let view = View::deserialize(json.get("bufferViews")?.get(usize::try_from(view).ok()?)?).ok()?;
	cut(&mut file, data, &view).map(|picture| shrink(&picture))
}

/// 入れ物から、PNG を1枚取り出す。
fn cut(file: &mut File, data: u64, view: &View) -> Option<Picture> {
	if view.buffer != 0 || view.len > MAX_IMAGE {
		return None;
	}
	let mut png = vec![0; usize::try_from(view.len).ok()?];
	file.seek(SeekFrom::Start(data + view.offset))
		.and_then(|_| file.read_exact(&mut png))
		.ok()?;
	decode(&png)
}

/// ファイルと、その JSON と、続く中身の始まり。
fn open(model: &Path) -> Result<(File, Vec<u8>, u64), String> {
	let fail = |what: &str| format!("{}: {what}", model.display());
	let mut file = File::open(model).map_err(|e| fail(&e.to_string()))?;
	let mut head = [0u8; 20];
	file.read_exact(&mut head).map_err(|e| fail(&e.to_string()))?;
	let json_len = u32::from_le_bytes(head[12..16].try_into().expect("four bytes"));
	if &head[..4] != b"glTF" || &head[16..20] != b"JSON" || json_len > MAX_JSON {
		return Err(fail("not a binary glTF"));
	}
	let mut json = vec![0; json_len as usize];
	file.read_exact(&mut json).map_err(|e| fail(&e.to_string()))?;
	Ok((file, json, 20 + u64::from(json_len) + 8))
}

/// アバターの衣装の絵を集める。`home` は覚えた姿の置き場。
pub fn read(model: &Path, home: Option<&Path>) -> Result<Vec<Look>, String> {
	let (mut file, json, data) = open(model)?;
	let gltf: Gltf = serde_json::from_slice(&json).map_err(|e| format!("{}: {e}", model.display()))?;
	let sets = gltf
		.extensions
		.and_then(|e| e.avatar)
		.and_then(|a| a.wardrobe)
		.map(|w| w.sets)
		.unwrap_or_default();
	let stamp = stamp(model);
	let mut looks = Vec::new();
	for set in sets {
		if let Some(picture) = home.and_then(|home| load(&home.join(file_name(&stamp, &set.id)))) {
			looks.push(Look {
				id: set.id,
				picture,
				worn: true,
			});
			continue;
		}
		let Some(image) = set.images.iter().find(|i| i.view == "front").or(set.images.first()) else {
			continue;
		};
		let Some(view) = image.buffer_view.and_then(|i| gltf.buffer_views.get(i)) else {
			continue;
		};
		if let Some(picture) = cut(&mut file, data, view) {
			looks.push(Look {
				id: set.id,
				picture: shrink(&picture),
				worn: false,
			});
		}
	}
	Ok(looks)
}

/// 舞台で見た姿を、次に開いた時のために残す。
pub fn keep(model: &Path, home: &Path, look: &Look) -> Result<(), String> {
	let (w, h) = look.picture.size;
	let write = || -> Result<(), Box<dyn std::error::Error>> {
		std::fs::create_dir_all(home)?;
		let path = home.join(file_name(&stamp(model), &look.id));
		let part = path.with_extension("part");
		let mut encoder = png::Encoder::new(std::io::BufWriter::new(File::create(&part)?), w, h);
		encoder.set_color(png::ColorType::Rgba);
		encoder.set_depth(png::BitDepth::Eight);
		let mut writer = encoder.write_header()?;
		writer.write_image_data(&look.picture.rgba)?;
		writer.finish()?;
		std::fs::rename(&part, &path)?;
		Ok(())
	};
	write().map_err(|e| format!("keep look {}: {e}", look.id))
}

/// 覚えた姿の置き場。消しても、また着れば作り直される。
pub fn home() -> Option<PathBuf> {
	std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("UN Avatar").join("looks"))
}

/// 書き出し直したアバターに、前の姿を見せないための目印。
fn stamp(model: &Path) -> String {
	let at = model
		.metadata()
		.and_then(|m| m.modified())
		.ok()
		.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
	format!("{}\0{}", model.display(), at.map_or(0, |t| t.as_secs()))
}

fn file_name(stamp: &str, id: &str) -> String {
	let bytes = stamp.bytes().chain([0]).chain(id.bytes());
	let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
	format!("{hash:016x}.png")
}

fn load(path: &Path) -> Option<Picture> {
	decode(&std::fs::read(path).ok()?)
}

fn decode(bytes: &[u8]) -> Option<Picture> {
	let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
	decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
	let mut reader = decoder.read_info().ok()?;
	let (w, h) = (reader.info().width, reader.info().height);
	if w == 0 || h == 0 || w > 4096 || h > 4096 {
		return None;
	}
	let mut rgba = vec![0; reader.output_buffer_size()?];
	let frame = reader.next_frame(&mut rgba).ok()?;
	(frame.color_type == png::ColorType::Rgba).then_some(Picture {
		canvas: (w, h),
		origin: (0, 0),
		size: (w, h),
		rgba,
	})
}

/// 覚えておく大きさまで小さくする。
pub fn shrink(from: &Picture) -> Picture {
	let (w, h) = from.size;
	let to_h = h.min(HEIGHT);
	let to_w = (w * to_h / h).max(1);
	let size = |w: u32, h: u32| [w as usize, h as usize];
	let rgba = unuit_ui::software::shrink_rgba(&from.rgba, size(w, h), size(to_w, to_h)).expect("no larger than the picture");
	Picture {
		canvas: (to_w, to_h),
		origin: (0, 0),
		size: (to_w, to_h),
		rgba,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn picture(w: u32, h: u32, px: [u8; 4]) -> Picture {
		Picture {
			canvas: (w, h),
			origin: (0, 0),
			size: (w, h),
			rgba: px.repeat((w * h) as usize),
		}
	}

	#[test]
	fn a_vrm_outfit_shows_its_own_picture_until_it_is_worn() {
		let dir = std::env::temp_dir().join(format!("una-vrm-looks-{}", std::process::id()));
		let look = |id: &str, px| Look {
			id: id.into(),
			picture: picture(4, 8, px),
			worn: true,
		};
		keep(Path::new("none"), &dir, &look("x", [200, 10, 20, 255])).unwrap();
		let png = std::fs::read(dir.join(file_name(&stamp(Path::new("none")), "x"))).unwrap();
		let vrm0 = serde_json::json!({"VRM": {"meta": {"texture": 0}}});
		let vrm1 = serde_json::json!({"VRMC_vrm": {"meta": {"thumbnailImage": 0}}});
		for (id, extensions) in [("base", vrm0), ("vrm:b", vrm1)] {
			let mut json = serde_json::json!({
				"textures": [{"source": 0}], "images": [{"bufferView": 0}],
				"bufferViews": [{"buffer": 0, "byteLength": png.len()}], "extensions": extensions,
			})
			.to_string();
			while json.len() % 4 != 0 {
				json.push(' ');
			}
			let mut file = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
			file.extend((json.len() as u32).to_le_bytes());
			file.extend(b"JSON");
			file.extend(json.as_bytes());
			file.extend((png.len() as u32).to_le_bytes());
			file.extend(b"BIN\0");
			file.extend(&png);
			let path = dir.join("a.vrm");
			std::fs::write(&path, file).unwrap();
			let source = Source::Each(vec![(id.into(), path.clone()), ("gone".into(), dir.join("gone.vrm"))]);
			let seen = |home| {
				read_all(&source, home)
					.unwrap()
					.into_iter()
					.map(|l| (l.id, l.worn))
					.collect::<Vec<_>>()
			};
			assert_eq!(seen(Some(dir.as_path())), [(id.to_string(), false)]);
			keep(source.file(id).unwrap(), &dir, &look(id, [0, 0, 0, 255])).unwrap();
			assert_eq!(seen(Some(dir.as_path())), [(id.to_string(), true)]);
		}
		std::fs::remove_dir_all(dir).unwrap();
	}

	/// 見本入りの、小さな `.unavatar`。
	fn avatar(dir: &Path) -> PathBuf {
		let sample = Look {
			id: "x".into(),
			picture: picture(4, 8, [200, 10, 20, 255]),
			worn: false,
		};
		keep(Path::new("none"), dir, &sample).unwrap();
		let png = std::fs::read(dir.join(file_name(&stamp(Path::new("none")), "x"))).unwrap();
		let mut json = serde_json::json!({
			"bufferViews": [{"buffer": 0, "byteOffset": 4, "byteLength": png.len()}, {"buffer": 0, "byteLength": 99_999_999}],
			"extensions": {"UN_avatar": {"wardrobe": {"sets": [
				{"id": "base", "previewImages": [{"view": "back", "bufferView": 1}, {"view": "front", "bufferView": 0}]},
				{"id": "broken", "previewImages": [{"view": "front", "bufferView": 1}]},
				{"id": "bare"},
			]}}},
		})
		.to_string();
		while json.len() % 4 != 0 {
			json.push(' ');
		}
		let mut out = b"glTF\x02\0\0\0\0\0\0\0".to_vec();
		out.extend((json.len() as u32).to_le_bytes());
		out.extend(b"JSON");
		out.extend(json.bytes());
		out.extend((png.len() as u32 + 4).to_le_bytes());
		out.extend(b"BIN\0pad!");
		out.extend(png);
		let path = dir.join("a.unavatar");
		std::fs::write(&path, out).unwrap();
		path
	}

	#[test]
	fn samples_come_from_the_file_until_the_outfit_was_worn() {
		let dir = tempfile::tempdir().unwrap();
		let (model, home) = (avatar(dir.path()), dir.path().join("looks"));
		let looks = read(&model, Some(&home)).unwrap();
		assert_eq!(looks.iter().map(|l| (l.id.as_str(), l.worn)).collect::<Vec<_>>(), [("base", false)]);
		assert_eq!(looks[0].picture.rgba[..4], [200, 10, 20, 255]);
		let worn = Look {
			id: "base".into(),
			picture: picture(2, 3, [1, 2, 3, 255]),
			worn: true,
		};
		keep(&model, &home, &worn).unwrap();
		assert_eq!(read(&model, Some(&home)).unwrap(), [worn]);
	}

	#[test]
	fn files_that_are_not_avatars_are_refused() {
		let dir = tempfile::tempdir().unwrap();
		let path = dir.path().join("a.unavatar");
		std::fs::write(&path, b"PK\x03\x04 this is not a glTF file").unwrap();
		assert!(read(&path, None).is_err());
		assert!(read(&dir.path().join("none.unavatar"), None).is_err());
	}

	#[test]
	fn shrinking_keeps_colour_at_the_edge() {
		let mut big = picture(2, HEIGHT * 2, [100, 150, 200, 255]);
		for px in big.rgba.chunks_exact_mut(8) {
			px[4..8].copy_from_slice(&[0, 0, 0, 0]);
		}
		let small = shrink(&big);
		assert_eq!(small.size, (1, HEIGHT));
		assert_eq!(small.rgba[..4], [100, 150, 200, 128]);
	}
}
