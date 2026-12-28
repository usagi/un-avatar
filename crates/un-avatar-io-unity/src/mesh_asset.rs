//! Meshes that were saved as Unity assets, which editing tools do.

use glam::{Mat4, Vec2, Vec3, Vec4};

use crate::fbx::{Mesh, Shape};
use crate::yaml::{self, Yaml};

fn bytes(v: &Yaml) -> Option<Vec<u8>> {
	let digit = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
	v.text()
		.as_bytes()
		.as_chunks::<2>()
		.0
		.iter()
		.map(|[a, b]| Some(digit(*a)? << 4 | digit(*b)?))
		.collect()
}

fn half(v: u16) -> f32 {
	let (sign, e, m) = (
		if v >> 15 == 1 { -1.0 } else { 1.0 },
		i32::from(v >> 10 & 31),
		f32::from(v & 1023) / 1024.0,
	);
	sign * match e {
		0 => m * 2f32.powi(-14),
		31 => f32::INFINITY,
		_ => (1.0 + m) * 2f32.powi(e - 15),
	}
}

type Read = fn(&[u8]) -> f32;

/// The size of one number and how to read it.
fn format(id: i64) -> Option<(usize, Read)> {
	fn short(b: &[u8]) -> u16 {
		u16::from_le_bytes([b[0], b[1]])
	}
	fn long(b: &[u8]) -> u32 {
		u32::from_le_bytes([b[0], b[1], b[2], b[3]])
	}
	Some(match id {
		0 => (4, |b| f32::from_bits(long(b))),
		1 => (2, |b| half(short(b))),
		2 => (1, |b| f32::from(b[0]) / 255.0),
		3 => (1, |b| (f32::from(b[0] as i8) / 127.0).max(-1.0)),
		4 => (2, |b| f32::from(short(b)) / 65535.0),
		5 => (2, |b| (f32::from(short(b) as i16) / 32767.0).max(-1.0)),
		6 => (1, |b| f32::from(b[0])),
		7 => (1, |b| f32::from(b[0] as i8)),
		8 => (2, |b| f32::from(short(b))),
		9 => (2, |b| f32::from(short(b) as i16)),
		10 => (4, |b| long(b) as f32),
		11 => (4, |b| long(b) as i32 as f32),
		_ => return None,
	})
}

/// Reads the mesh with the file ID `id`.
pub fn read(text: &str, id: i64) -> Result<Mesh, String> {
	let doc = yaml::documents(text)
		.into_iter()
		.find(|d| d.class == 43 && d.id == id)
		.ok_or("it holds no such mesh")?;
	let m = &doc.body;
	if m.get("m_MeshCompression").flag() {
		return Err("compressed meshes are not supported yet".into());
	}
	let broken = || "this mesh is broken".to_string();
	let number = |v: &Yaml| v.i64().and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
	let data = m.get("m_VertexData");
	let count = number(data.get("m_VertexCount"));
	let raw = bytes(data.get("_typelessdata")).ok_or_else(broken)?;
	let channels = data
		.get("m_Channels")
		.items()
		.iter()
		.map(|c| {
			// The upper bits say that a shader reads the values as whole numbers.
			let size = number(c.get("dimension")) & 15;
			let (width, read) = format(number(c.get("format")) as i64).ok_or_else(broken)?;
			Ok((number(c.get("stream")), number(c.get("offset")), size, width, read))
		})
		.collect::<Result<Vec<_>, String>>()?;
	let streams = channels.iter().map(|c| c.0 + 1).max().unwrap_or(0).min(8);
	let mut starts = Vec::new();
	let mut at = 0usize;
	for s in 0..streams {
		let ends = channels.iter().filter(|c| c.0 == s && c.2 > 0).map(|c| c.1 + c.2 * c.3);
		let stride = ends.max().unwrap_or(0).next_multiple_of(4);
		starts.push((at, stride));
		at = (at + stride * count).next_multiple_of(16);
	}
	// All numbers of one channel, `N` for each vertex. Empty when the mesh does not have it.
	let read = |channel: usize| -> Result<Vec<[f32; 4]>, String> {
		let Some((stream, offset, size, width, read)) = channels.get(channel).filter(|c| c.2 > 0) else {
			return Ok(Vec::new());
		};
		let (start, stride) = *starts.get(*stream).ok_or_else(broken)?;
		(0..count)
			.map(|v| {
				let mut out = [0.0; 4];
				for (i, o) in out.iter_mut().enumerate().take(*size) {
					let at = start + v * stride + offset + i * width;
					*o = read(raw.get(at..at + width).ok_or_else(broken)?);
				}
				Ok(out)
			})
			.collect()
	};
	let three = |v: [f32; 4]| Vec3::new(v[0], v[1], v[2]);
	let mut out = Mesh {
		name: m.get("m_Name").text().to_string(),
		positions: read(0)?.into_iter().map(three).collect(),
		normals: read(1)?.into_iter().map(three).collect(),
		tangents: read(2)?.into_iter().map(Vec4::from).collect(),
		colors: read(3)?.into_iter().map(Vec4::from).collect(),
		uvs: read(4)?.into_iter().map(|v| Vec2::new(v[0], v[1])).collect(),
		more_uvs: [
			read(5)?.into_iter().map(|v| Vec2::new(v[0], v[1])).collect(),
			read(6)?.into_iter().map(|v| Vec2::new(v[0], v[1])).collect(),
			read(7)?.into_iter().map(|v| Vec2::new(v[0], v[1])).collect(),
		],
		weights: read(12)?,
		joints: read(13)?.into_iter().map(|v| v.map(|v| v as u16)).collect(),
		..Default::default()
	};
	if out.positions.is_empty() {
		return Err(broken());
	}
	out.normals.resize(count, Vec3::Y);
	if !out.uvs.is_empty() {
		out.tangents.resize(count, Vec4::new(1.0, 0.0, 0.0, 1.0));
	}
	if out.weights.is_empty() && !out.joints.is_empty() {
		// With one bone for each vertex, there is no weight to write.
		out.weights = vec![[1.0, 0.0, 0.0, 0.0]; count];
	}
	for p in m.get("m_BindPose").items() {
		let mut rows = [0.0; 16];
		for (i, v) in rows.iter_mut().enumerate() {
			*v = p.get(&format!("e{}{}", i / 4, i % 4)).f32().ok_or_else(broken)?;
		}
		out.bindposes.push(Mat4::from_cols_array(&rows).transpose());
	}
	if out.joints.iter().flatten().any(|j| usize::from(*j) >= out.bindposes.len()) {
		(out.joints, out.weights) = (Vec::new(), Vec::new());
	}

	let raw = bytes(m.get("m_IndexBuffer")).ok_or_else(broken)?;
	let wide = m.get("m_IndexFormat").flag();
	for s in m.get("m_SubMeshes").items() {
		if number(s.get("topology")) != 0 {
			return Err("it is not made of triangles".into());
		}
		let (first, n) = (number(s.get("firstByte")), number(s.get("indexCount")));
		let base = number(s.get("baseVertex")) as u32;
		let part = raw.get(first..first + n * if wide { 4 } else { 2 }).ok_or_else(broken)?;
		let list: Vec<u32> = if wide {
			part.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) + base).collect()
		} else {
			part.as_chunks::<2>()
				.0
				.iter()
				.map(|b| u32::from(u16::from_le_bytes(*b)) + base)
				.collect()
		};
		if list.iter().any(|i| *i as usize >= count) {
			return Err(broken());
		}
		out.submeshes.push(list);
	}

	let shapes = m.get("m_Shapes");
	let moves = shapes.get("vertices").items();
	for c in shapes.get("channels").items() {
		let last = (number(c.get("frameIndex")) + number(c.get("frameCount"))).checked_sub(1);
		let Some(s) = last.and_then(|i| shapes.get("shapes").items().get(i)) else {
			continue;
		};
		let mut positions = vec![Vec3::ZERO; count];
		let mut normals = if s.get("hasNormals").flag() {
			positions.clone()
		} else {
			Vec::new()
		};
		let first = number(s.get("firstVertex"));
		for v in moves.iter().skip(first).take(number(s.get("vertexCount"))) {
			if let (Some(p), Some(to)) = (positions.get_mut(number(v.get("index"))), v.get("vertex").floats(["x", "y", "z"])) {
				*p = Vec3::from(to);
			}
			if let (Some(n), Some(to)) = (normals.get_mut(number(v.get("index"))), v.get("normal").floats(["x", "y", "z"])) {
				*n = Vec3::from(to);
			}
		}
		out.shapes.push(Shape {
			name: c.get("name").text().to_string(),
			positions,
			normals,
		});
	}
	Ok(out)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_a_saved_mesh() {
		let hex = |v: &[f32]| {
			v.iter()
				.flat_map(|v| v.to_le_bytes())
				.map(|b| format!("{b:02x}"))
				.collect::<String>()
		};
		// Two streams: positions, then UVs. The first one is padded to 16 bytes.
		let first = hex(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0]) + &"00".repeat(12);
		let text = format!(
			"%YAML 1.1
--- !u!43 &4300000
Mesh:
  m_Name: Face
  m_SubMeshes:
  - firstByte: 0
    indexCount: 3
    topology: 0
    baseVertex: 0
  m_Shapes:
    vertices:
    - vertex: {{x: 0, y: 0.5, z: 0}}
      index: 2
    shapes:
    - firstVertex: 0
      vertexCount: 1
    channels:
    - name: smile
      frameIndex: 0
      frameCount: 1
  m_BindPose: []
  m_MeshCompression: 0
  m_IndexFormat: 0
  m_IndexBuffer: 000001000200
  m_VertexData:
    m_VertexCount: 3
    m_Channels:
    - {{stream: 0, offset: 0, format: 0, dimension: 3}}
    - {{stream: 0, offset: 0, format: 0, dimension: 0}}
    - {{stream: 0, offset: 0, format: 0, dimension: 0}}
    - {{stream: 0, offset: 0, format: 0, dimension: 0}}
    - {{stream: 1, offset: 0, format: 0, dimension: 2}}
    m_DataSize: 72
    _typelessdata: {first}{}
",
			hex(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0])
		);
		let m = read(&text, 4300000).unwrap();
		assert_eq!(m.positions[2], Vec3::new(0.0, 2.0, 0.0));
		assert_eq!(m.uvs, [Vec2::ZERO, Vec2::X, Vec2::Y]);
		assert_eq!(m.submeshes, [[0, 1, 2]]);
		assert_eq!((m.shapes[0].name.as_str(), m.shapes[0].positions[2].y), ("smile", 0.5));
		assert!(read(&text, 1).is_err());
		assert_eq!((half(0x3C00), half(0xC000)), (1.0, -2.0));
	}
}
