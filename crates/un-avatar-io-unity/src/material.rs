//! Unity materials, with lilToon's own defaults for whatever a material leaves out.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use serde_json::{Map, Value, json};

use crate::{
	package::Library,
	yaml::{self, Yaml},
};

/// Made from lilToon's shader files. See `source` inside for its version and license.
static LILTOON: &str = include_str!("../data/liltoon.json");

/// `(guid, name, PNG, whether it is a color, wrap mode)`.
type Bundled = (&'static str, &'static str, &'static [u8], bool, i64);

/// Textures that lilToon puts into materials by itself, which outfits therefore never carry.
#[rustfmt::skip]
const LILTOON_TEXTURES: &[Bundled] = &[
	(
		"dddb8b9e8cea6b745b98704db1437c88",
		"lil_emission_rainbow",
		include_bytes!("../data/liltoon/lil_emission_rainbow.png"),
		true,
		-1,
	),
	(
		"5e5f849189d66b1448d63883a5f9195a",
		"lil_noise_1d",
		include_bytes!("../data/liltoon/lil_noise_1d.png"),
		false,
		-1,
	),
	(
		"3d421fc7bc8924f4985df741bf8d70ed",
		"lil_noise_fur",
		include_bytes!("../data/liltoon/lil_noise_fur.png"),
		false,
		0,
	),
	(
		"8a7dbcb2f4a32ec4297486403aee5f74",
		"lil_noise_fur_2",
		include_bytes!("../data/liltoon/lil_noise_fur_2.png"),
		false,
		0,
	),
	(
		"cbd6b66929773a2418b39e21703893b0",
		"lil_shape_hex",
		include_bytes!("../data/liltoon/lil_shape_hex.png"),
		true,
		0,
	),
	(
		"7d5796044ffe6f84a89374673b9dfd78",
		"lil_shape_snowflakes",
		include_bytes!("../data/liltoon/lil_shape_snowflakes.png"),
		true,
		0,
	),
	(
		"66e9f2f309eba6543886cbfc714d5276",
		"lil_shape_star",
		include_bytes!("../data/liltoon/lil_shape_star.png"),
		true,
		0,
	),
	(
		"8704ec8533a146d4daf20c45658e92ab",
		"lil_tangent",
		include_bytes!("../data/liltoon/lil_tangent.png"),
		false,
		0,
	),
	(
		"aa232ebfdb3318845b4de050c61dc2c6",
		"lil_tangent_circular",
		include_bytes!("../data/liltoon/lil_tangent_circular.png"),
		false,
		0,
	),
];

/// Adds what lilToon would bring along, unless a package already has it.
pub fn add_bundled(library: &mut Library) {
	for (guid, name, data, color, wrap) in LILTOON_TEXTURES {
		let meta = format!(
			"TextureImporter:\n  textureType: {}\n  mipmaps:\n    sRGBTexture: {}\n  textureSettings:\n    wrapU: {wrap}\n    wrapV: {wrap}\n",
			u8::from(name.starts_with("lil_tangent")),
			u8::from(*color)
		);
		library.bundle(guid, format!("Packages/jp.lilxyzw.liltoon/Texture/{name}.png"), meta, data);
	}
}

fn liltoon() -> &'static Value {
	static TABLE: OnceLock<Value> = OnceLock::new();
	TABLE.get_or_init(|| serde_json::from_str(LILTOON).expect("the lilToon table is valid JSON"))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
	Float,
	Color,
	Vector,
	Texture,
}

#[derive(Clone, Default)]
pub struct Slot {
	pub texture: Option<String>,
	pub scale: [f32; 2],
	pub offset: [f32; 2],
}

#[derive(Default)]
pub struct Material {
	pub name: String,
	pub shader: String,
	/// Whether the shader is one that lilToon ships.
	pub known: bool,
	queue: i64,
	keywords: Vec<String>,
	floats: HashMap<String, f32>,
	colors: HashMap<String, [f32; 4]>,
	vectors: HashMap<String, [f32; 4]>,
	slots: HashMap<String, Slot>,
}

const TEXTURES: &[&str] = &[
	"_MainTex",
	"_BaseMap",
	"_Main2ndTex",
	"_Main2ndBlendMask",
	"_Main2ndDissolveMask",
	"_Main2ndDissolveNoiseMask",
	"_Main3rdTex",
	"_Main3rdBlendMask",
	"_Main3rdDissolveMask",
	"_Main3rdDissolveNoiseMask",
	"_BumpMap",
	"_BumpMap2nd",
	"_NormalMap2nd",
	"_Bump2ndMap",
	"_Bump2ndScaleMask",
	"_ShadowColorTex",
	"_Shadow2ndColorTex",
	"_Shadow3rdColorTex",
	"_ShadowStrengthMask",
	"_ShadowBorderMask",
	"_ShadowBlurMask",
	"_ShadeTex",
	"_1st_ShadeMap",
	"_MatCapTex",
	"_MatcapTex",
	"_MatCapBlendMask",
	"_MatCapBumpMap",
	"_MatCap2ndTex",
	"_MatCap2ndBlendMask",
	"_MatCap2ndBumpMap",
	"_RimColorTex",
	"_RimShadeMask",
	"_BacklightColorTex",
	"_EmissionMap",
	"_EmissionTex",
	"_EmissionBlendMask",
	"_EmissionGradTex",
	"_Emission2ndMap",
	"_Emission2ndBlendMask",
	"_Emission2ndGradTex",
	"_GlitterColorTex",
	"_GlitterShapeTex",
	"_DissolveMask",
	"_DissolveNoiseMask",
	"_ParallaxMap",
	"_ReflectionColorTex",
	"_SmoothnessTex",
	"_MetallicGlossMap",
	"_ReflectionCubeTex",
	"_OutlineTex",
	"_OutlineWidthMask",
	"_AlphaMask",
	"_MainGradationTex",
	"_GradationMap",
	"_UvAnimMaskTexture",
	"_AnisotropyTangentMap",
	"_AnisotropyScaleMask",
	"_AnisotropyShiftNoiseMask",
	"_FurVectorTex",
	"_FurLengthMask",
	"_FurNoiseMask",
	"_FurMask",
];

impl Material {
	pub fn read(library: &Library, guid: &str) -> Result<Self, String> {
		Self::read_variant(library, guid, 0)
	}

	fn read_variant(library: &Library, guid: &str, depth: usize) -> Result<Self, String> {
		// A broken variant may name itself as its parent.
		if depth > 16 {
			return Err("its parents go round in a circle".into());
		}
		let text = library
			.text(guid)
			.ok_or_else(|| format!("material {guid} is not in the packages"))?;
		let doc = yaml::documents(&text).into_iter().find(|d| d.class == 21).ok_or("not a material")?;
		let m = &doc.body;
		let mut out = match m.get("m_Parent").get("guid").text() {
			"" => Self::default(),
			parent => Self::read_variant(library, parent, depth + 1)?,
		};
		out.name = m.get("m_Name").text().to_string();
		let shader = m.get("m_Shader").get("guid").text();
		if out.shader.is_empty() {
			out.use_shader(shader);
		}
		for key in ["m_ValidKeywords", "m_InvalidKeywords"] {
			out.keywords.extend(m.get(key).items().iter().map(|k| k.text().to_string()));
		}
		out.keywords
			.extend(m.get("m_ShaderKeywords").text().split_whitespace().map(str::to_string));
		out.keywords.sort();
		out.keywords.dedup();
		if let Some(q) = m.get("m_CustomRenderQueue").i64().filter(|q| *q >= 0) {
			out.queue = q;
		}
		let saved = m.get("m_SavedProperties");
		// Values that this shader does not declare are leftovers from another shader.
		let each = |key: &str| saved.get(key).items().iter().flat_map(Yaml::entries).collect::<Vec<_>>();
		for (k, v) in each("m_Floats").into_iter().chain(each("m_Ints")) {
			if let (Some(slot), Some(v)) = (out.floats.get_mut(k), v.f32()) {
				*slot = v;
			}
		}
		for (k, v) in each("m_Colors") {
			let Some(v) = v.floats(["r", "g", "b", "a"]) else { continue };
			if let Some(slot) = out.colors.get_mut(k) {
				*slot = v;
			}
			if let Some(slot) = out.vectors.get_mut(k) {
				*slot = v;
			}
		}
		for (k, v) in each("m_TexEnvs") {
			let Some(slot) = out.slots.get_mut(k) else { continue };
			let texture = v.get("m_Texture").get("guid").text();
			slot.texture = (!texture.is_empty()).then(|| texture.to_string());
			slot.scale = v.get("m_Scale").floats(["x", "y"]).unwrap_or([1.0; 2]);
			slot.offset = v.get("m_Offset").floats(["x", "y"]).unwrap_or_default();
		}
		Ok(out)
	}

	fn use_shader(&mut self, guid: &str) {
		let table = liltoon();
		let shader = &table["shaders"][guid];
		self.known = shader.is_object();
		self.shader = shader["name"].as_str().unwrap_or("").to_string();
		self.queue = shader["queue"].as_i64().unwrap_or(2000);
		if !self.known {
			// Close enough to show something: the shape of the standard shader.
			self.colors.insert("_Color".into(), [1.0; 4]);
			for t in ["_MainTex", "_BumpMap"] {
				self.slots.insert(
					t.into(),
					Slot {
						texture: None,
						scale: [1.0; 2],
						offset: [0.0; 2],
					},
				);
			}
			return;
		}
		let lacks = shader["lacks"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(Value::as_str)
			.collect::<HashSet<_>>();
		for (name, p) in table["props"]
			.as_object()
			.into_iter()
			.flatten()
			.filter(|(n, _)| !lacks.contains(n.as_str()))
		{
			let kind = match p[0].as_str() {
				Some("f") => Kind::Float,
				Some("c") => Kind::Color,
				Some("v") => Kind::Vector,
				_ => Kind::Texture,
			};
			let value = shader["over"].get(name).unwrap_or(&p[1]);
			let four = || {
				let mut out = [0.0; 4];
				for (o, v) in out.iter_mut().zip(value.as_array().into_iter().flatten()) {
					*o = v.as_f64().unwrap_or(0.0) as f32;
				}
				out
			};
			match kind {
				Kind::Float => drop(self.floats.insert(name.clone(), value.as_f64().unwrap_or(0.0) as f32)),
				Kind::Color => drop(self.colors.insert(name.clone(), four())),
				Kind::Vector => drop(self.vectors.insert(name.clone(), four())),
				Kind::Texture => drop(self.slots.insert(
					name.clone(),
					Slot {
						texture: None,
						scale: [1.0; 2],
						offset: [0.0; 2],
					},
				)),
			}
		}
	}

	fn float(&self, name: &str, or: f32) -> f32 {
		self.floats.get(name).copied().unwrap_or(or)
	}
	fn on(&self, name: &str) -> bool {
		self.float(name, 0.0) > 0.5
	}
	fn color(&self, name: &str, or: [f32; 4]) -> [f32; 4] {
		self.colors.get(name).copied().unwrap_or(or)
	}
	fn vector(&self, name: &str) -> [f32; 4] {
		self.vectors.get(name).copied().unwrap_or_default()
	}
	fn texture(&self, name: &str) -> Option<&str> {
		self.slots.get(name)?.texture.as_deref()
	}
	pub fn textures(&self) -> impl Iterator<Item = &str> {
		self.slots.values().filter_map(|s| s.texture.as_deref())
	}

	/// Writes the material the way the Unity exporter does. `texture` adds an image and tells where it went.
	pub fn to_gltf(&self, texture: &mut dyn FnMut(&str) -> Option<Placed>) -> Value {
		let has = |part: &str| self.shader.contains(part);
		let color = self.color("_Color", [1.0; 4]);
		let main = self.slots.get("_MainTex").cloned().unwrap_or_default();
		let transform = |s: &Slot| [s.offset[0], 1.0 - s.scale[1] - s.offset[1], s.scale[0], s.scale[1]];
		let moved = |s: &Slot| s.scale != [1.0; 2] || s.offset != [0.0; 2];

		let mut pbr = json!({
			"baseColorFactor": color,
			"metallicFactor": self.float("_Metallic", 0.0),
			"roughnessFactor": 1.0 - self.float("_Glossiness", 0.5),
		});
		if let Some(Placed::Image(i)) = main.texture.as_deref().and_then(&mut *texture) {
			let mut info = json!({ "index": i });
			if moved(&main) {
				let t = transform(&main);
				info["extensions"] = json!({ "KHR_texture_transform": { "offset": [t[0], t[1]], "scale": [t[2], t[3]] } });
			}
			pbr["baseColorTexture"] = info;
		}
		let cull = self.float("_Cull", -1.0);
		let mut out = json!({ "name": self.name, "pbrMetallicRoughness": pbr, "doubleSided": cull < 1.5 });
		if let Some(Placed::Image(i)) = self.texture("_BumpMap").and_then(&mut *texture) {
			out["normalTexture"] = json!({ "index": i, "scale": self.float("_BumpScale", 1.0) });
		}
		let cutout = self.float("_Cutoff", 0.5);
		let blend = has("Gem") || has("Transparent") || (has("Fur") && !has("Cutout"));
		if has("Cutout") {
			out["alphaMode"] = json!("MASK");
			out["alphaCutoff"] = json!(cutout);
		} else if !has("Refraction") && (blend || color[3] < 0.999 || self.queue >= 3000) {
			out["alphaMode"] = json!("BLEND");
		} else if !has("Refraction") && (2450..3000).contains(&self.queue) {
			out["alphaMode"] = json!("MASK");
			out["alphaCutoff"] = json!(cutout);
		} else if self.known {
			out["alphaCutoff"] = json!(cutout);
		}
		if self.known {
			self.emission(&mut out, texture);
			out["extras"] = json!({ "UN_avatar_material": self.toon(texture, &transform(&main)) });
		}
		out
	}

	fn emission(&self, out: &mut Value, texture: &mut dyn FnMut(&str) -> Option<Placed>) {
		if !self.on("_UseEmission") {
			return;
		}
		if let Some(Placed::Image(i)) = self.texture("_EmissionMap").and_then(texture) {
			out["emissiveTexture"] = json!({ "index": i });
		}
		let k = self.float("_EmissionMainStrength", 1.0);
		let e = self.color("_EmissionColor", [0.0; 4]).map(|c| c * k);
		if e[..3].iter().any(|c| *c > 0.0) {
			out["emissiveFactor"] = json!(e[..3]);
		}
	}

	fn toon(&self, texture: &mut dyn FnMut(&str) -> Option<Placed>, main: &[f32; 4]) -> Value {
		let mut u = Map::new();
		let rgb = |c: [f32; 4]| json!([c[0], c[1], c[2]]);
		{
			let mut put = |key: &str, slot: &str, used: bool| {
				let Some(guid) = self.texture(slot).filter(|_| used) else { return };
				match texture(guid) {
					Some(Placed::Image(i)) => drop(u.insert(key.into(), json!(i))),
					Some(Placed::Asset(id)) => drop(u.insert(format!("{key}Asset"), json!(id))),
					None => {}
				}
			};
			let shadow = self.on("_UseShadow");
			for (key, slot) in [
				("shadowColorTextureIndex", "_ShadowColorTex"),
				("shadow2ndColorTextureIndex", "_Shadow2ndColorTex"),
				("shadow3rdColorTextureIndex", "_Shadow3rdColorTex"),
				("shadowStrengthMaskTextureIndex", "_ShadowStrengthMask"),
				("shadowBorderMaskTextureIndex", "_ShadowBorderMask"),
				("shadowBlurMaskTextureIndex", "_ShadowBlurMask"),
				("shadeMultiplyTextureIndex", "_ShadowColorTex"),
			] {
				put(key, slot, shadow);
			}
			let groups: &[(bool, &[(&str, &str)])] = &[
				(
					self.on("_UseMain2ndTex"),
					&[
						("main2ndTextureIndex", "_Main2ndTex"),
						("main2ndBlendMaskTextureIndex", "_Main2ndBlendMask"),
						("main2ndDissolveMaskTextureIndex", "_Main2ndDissolveMask"),
						("main2ndDissolveNoiseMaskTextureIndex", "_Main2ndDissolveNoiseMask"),
					],
				),
				(
					self.on("_UseMain3rdTex"),
					&[
						("main3rdTextureIndex", "_Main3rdTex"),
						("main3rdBlendMaskTextureIndex", "_Main3rdBlendMask"),
						("main3rdDissolveMaskTextureIndex", "_Main3rdDissolveMask"),
						("main3rdDissolveNoiseMaskTextureIndex", "_Main3rdDissolveNoiseMask"),
					],
				),
				(
					self.on("_UseMatCap"),
					&[
						("matcapTextureIndex", "_MatCapTex"),
						("matcapBlendMaskTextureIndex", "_MatCapBlendMask"),
						("matcapBumpTextureIndex", "_MatCapBumpMap"),
					],
				),
				(
					self.on("_UseMatCap2nd"),
					&[
						("matcap2ndTextureIndex", "_MatCap2ndTex"),
						("matcap2ndBlendMaskTextureIndex", "_MatCap2ndBlendMask"),
						("matcap2ndBumpTextureIndex", "_MatCap2ndBumpMap"),
					],
				),
				(self.on("_UseRim"), &[("rimMultiplyTextureIndex", "_RimColorTex")]),
				(self.on("_UseRimShade"), &[("rimShadeMaskTextureIndex", "_RimShadeMask")]),
				(self.on("_UseBacklight"), &[("backlightColorTextureIndex", "_BacklightColorTex")]),
				(
					self.on("_UseGlitter"),
					&[
						("glitterColorTextureIndex", "_GlitterColorTex"),
						("glitterShapeTextureIndex", "_GlitterShapeTex"),
					],
				),
				(
					self.vector("_DissolveParams")[0] != 0.0,
					&[
						("dissolveMaskTextureIndex", "_DissolveMask"),
						("dissolveNoiseMaskTextureIndex", "_DissolveNoiseMask"),
					],
				),
				(self.on("_UseParallax"), &[("parallaxTextureIndex", "_ParallaxMap")]),
				(
					self.on("_UseEmission"),
					&[
						("emissionTextureIndex", "_EmissionMap"),
						("emissionBlendMaskTextureIndex", "_EmissionBlendMask"),
					],
				),
				(
					self.on("_UseEmission") && self.on("_EmissionUseGrad"),
					&[("emissionGradationTextureIndex", "_EmissionGradTex")],
				),
				(
					self.on("_UseEmission2nd"),
					&[
						("emission2ndTextureIndex", "_Emission2ndMap"),
						("emission2ndBlendMaskTextureIndex", "_Emission2ndBlendMask"),
					],
				),
				(
					self.on("_UseEmission2nd") && self.on("_Emission2ndUseGrad"),
					&[("emission2ndGradationTextureIndex", "_Emission2ndGradTex")],
				),
				(
					self.on("_UseAnisotropy"),
					&[
						("anisotropyTangentTextureIndex", "_AnisotropyTangentMap"),
						("anisotropyScaleMaskTextureIndex", "_AnisotropyScaleMask"),
						("anisotropyShiftNoiseMaskTextureIndex", "_AnisotropyShiftNoiseMask"),
					],
				),
				(
					self.outlined(),
					&[
						("outlineTextureIndex", "_OutlineTex"),
						("outlineWidthMultiplyTextureIndex", "_OutlineWidthMask"),
					],
				),
				(
					self.float("_MainGradationStrength", 0.0) > 0.0,
					&[("gradationMapTextureIndex", "_MainGradationTex")],
				),
				(
					self.texture("_Bump2ndMap").is_some(),
					&[
						("normal2ndTextureIndex", "_Bump2ndMap"),
						("normal2ndScaleMaskTextureIndex", "_Bump2ndScaleMask"),
					],
				),
				(
					true,
					&[
						("reflectionColorTextureIndex", "_ReflectionColorTex"),
						("smoothnessTextureIndex", "_SmoothnessTex"),
						("metallicGlossTextureIndex", "_MetallicGlossMap"),
						("reflectionCubeTextureIndex", "_ReflectionCubeTex"),
						("alphaMaskTextureIndex", "_AlphaMask"),
						("furVectorTextureIndex", "_FurVectorTex"),
						("furLengthMaskTextureIndex", "_FurLengthMask"),
						("furNoiseMaskTextureIndex", "_FurNoiseMask"),
						("furMaskTextureIndex", "_FurMask"),
					],
				),
			];
			for (used, slots) in groups {
				for (key, slot) in *slots {
					put(key, slot, *used);
				}
			}
		}
		let white = [1.0; 4];
		let shadow = self.on("_UseShadow");
		let matcap = self.on("_UseMatCap");
		let rim = self.on("_UseRim");
		let pick = |on: bool, v: f32| if on { v } else { 0.0 };
		let width = pick(self.outlined(), self.float("_OutlineWidth", 0.0)) * 0.01;
		let scroll = self.vector("_MainTex_ScrollRotate");
		let mc = if matcap { self.color("_MatCapColor", white) } else { white };
		for (k, v) in [
			(
				"runtimeVariant",
				json!(if self.shader.contains("lilToonGem") {
					"gem"
				} else if self.shader.contains("lilToonRef") || self.shader.contains("lilToonMultiRefraction") {
					"refraction"
				} else {
					"untoon"
				}),
			),
			(
				"shadeColorFactor",
				rgb(if shadow {
					self.color("_ShadowColor", white)
				} else {
					self.color("_Color", white)
				}),
			),
			(
				"shadingShiftFactor",
				json!(if shadow { self.float("_ShadowBorder", 0.0) } else { 1.0 }),
			),
			(
				"shadingToonyFactor",
				json!(if shadow {
					1.0 - self.float("_ShadowBlur", 0.0).clamp(0.0, 1.0)
				} else {
					1.0
				}),
			),
			("matcapEnabledFactor", json!(pick(matcap, 1.0))),
			("matcapFactor", rgb(mc)),
			("matcapColorAlphaFactor", json!(mc[3])),
			(
				"matcapMainStrengthFactor",
				json!(pick(matcap, self.float("_MatCapMainStrength", 1.0))),
			),
			("rimEnabledFactor", json!(pick(rim, 1.0))),
			(
				"parametricRimColorFactor",
				rgb(if rim { self.color("_RimColor", white) } else { white }),
			),
			("rimMainStrengthFactor", json!(pick(rim, self.float("_RimMainStrength", 1.0)))),
			("parametricRimFresnelPowerFactor", json!(self.float("_RimFresnelPower", 5.0))),
			("rimLightingMixFactor", json!(pick(rim, self.float("_RimEnableLighting", 1.0)))),
			("rimBlendMode", json!(self.float("_RimBlendMode", 1.0))),
			("outlineWidthMode", json!(if width > 0.0 { "world_coordinates" } else { "none" })),
			("outlineWidthFactor", json!(width)),
			("outlineWidthFactorUnit", json!("meters")),
			("outlineColorFactor", rgb(self.color("_OutlineColor", [0.0; 4]))),
			("outlineLightingMixFactor", json!(self.float("_OutlineEnableLighting", 1.0))),
			("lightMinLimitFactor", json!(self.float("_LightMinLimit", 0.05))),
			("lightMaxLimitFactor", json!(self.float("_LightMaxLimit", 1.0))),
			("monochromeLightingFactor", json!(self.float("_MonochromeLighting", 0.0))),
			("asUnlitFactor", json!(self.float("_AsUnlit", 0.0))),
			("vertexLightStrengthFactor", json!(self.float("_VertexLightStrength", 0.0))),
			("aaStrengthFactor", json!(self.float("_AAStrength", 1.0))),
			("gsaaStrengthFactor", json!(self.float("_GSAAStrength", 0.0))),
			(
				"mainTexHsvgFactor",
				json!(self.vectors.get("_MainTexHSVG").unwrap_or(&[0.0, 1.0, 1.0, 1.0])),
			),
			("uvOffsetScale", json!(main)),
			("uvAnimationScrollXSpeedFactor", json!(scroll[0])),
			("uvAnimationScrollYSpeedFactor", json!(scroll[1])),
			("uvAnimationRotationSpeedFactor", json!(scroll[2])),
			("normal2ndScaleFactor", json!(1.0)),
			("transparentWithZWrite", json!(self.on("_ZWrite"))),
		] {
			u.insert(k.into(), v);
		}
		let mut params = Map::new();
		let mut transforms = Map::new();
		let mut modes = Map::new();
		for name in TEXTURES {
			if let Some(mode) = self.floats.get(&format!("{name}_UVMode")) {
				modes.insert((*name).into(), json!(mode));
			}
			let Some(slot) = self.slots.get(*name) else { continue };
			let Some(guid) = &slot.texture else { continue };
			match texture(guid) {
				Some(Placed::Image(i)) => drop(params.insert((*name).into(), json!(i))),
				Some(Placed::Asset(id)) => drop(params.insert(format!("{name}Asset"), json!(id))),
				None => {}
			}
			if slot.scale != [1.0; 2] || slot.offset != [0.0; 2] {
				let t = [slot.offset[0], 1.0 - slot.scale[1] - slot.offset[1], slot.scale[0], slot.scale[1]];
				transforms.insert((*name).into(), json!(t));
			}
		}
		json!({
			"sourceShader": self.shader,
			"family": "liltoon",
			"unMaterialModel": "UNToon",
			"colorFactorColorSpace": "srgb",
			"renderQueue": self.queue,
			"enabledKeywords": self.keywords,
			"floatParams": self.floats,
			"colorParams": self.colors,
			"vectorParams": self.vectors,
			"textureParams": params,
			"textureUvOffsetScales": transforms,
			"textureUvModeFactors": modes,
			"untoon": u,
		})
	}

	fn outlined(&self) -> bool {
		self.shader.contains("Outline") || self.on("_UseOutline")
	}
}

/// Where an image went in the file.
#[derive(Clone)]
pub enum Placed {
	Image(usize),
	/// Images that glTF has no room for, such as HDR.
	Asset(String),
}
