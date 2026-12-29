//! Per-avatar wardrobe compositor. Never writes the live camera.
use wgpu::*;

use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
#[repr(u32)]
pub enum Style {
	Wipe,
	#[default]
	Dissolve,
	Fade,
	Pan,
	None,
	/// Earlier control clients set a world-space billboard anchor explicitly.
	Legacy,
}

pub type Sign = Option<Arc<un_avatar_sign::Clip>>;
type Still = Option<Arc<image::RgbaImage>>;

pub fn load_sign(path: &str, wait: bool, volume: Option<u8>) -> Result<Sign, String> {
	if path.is_empty() {
		return Ok(None);
	}
	un_avatar_sign::load(path.as_ref(), wait, volume.unwrap_or(100)).map(|clip| Some(Arc::new(clip)))
}
impl Style {
	pub fn duration_ms(self) -> u64 {
		match self {
			Self::None => 0,
			Self::Pan => 530,
			Self::Dissolve => 610,
			_ => 440,
		}
	}
	pub fn visibility(self, seconds: f32, entering: bool) -> f32 {
		if self == Self::None {
			return if entering { 1.0 } else { 0.0 };
		}
		let t = (seconds * 1000.0 / self.duration_ms() as f32).clamp(0., 1.);
		let x = if entering { t } else { 1. - t };
		x * x * (3. - 2. * x)
	}
}
pub(crate) struct Pass {
	pub dims: (u32, u32, TextureFormat),
	pub source: TextureView,
	pipeline: RenderPipeline,
	group: BindGroup,
	texture: Texture,
	uniform: Buffer,
	sign: Still,
}
impl Pass {
	pub fn new(device: &Device, queue: &Queue, w: u32, h: u32, format: TextureFormat) -> Self {
		let label = Some("wardrobe-fx");
		let source = device
			.create_texture(&TextureDescriptor {
				label,
				size: Extent3d {
					width: w,
					height: h,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: TextureDimension::D2,
				format,
				usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
				view_formats: &[],
			})
			.create_view(&Default::default());
		let module = device.create_shader_module(ShaderModuleDescriptor {
			label,
			source: ShaderSource::Wgsl(include_str!("../shaders/wardrobe_fx.wgsl").into()),
		});
		let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
			label,
			layout: None,
			vertex: VertexState {
				module: &module,
				entry_point: Some("vs"),
				buffers: &[],
				compilation_options: Default::default(),
			},
			primitive: Default::default(),
			depth_stencil: None,
			multisample: Default::default(),
			fragment: Some(FragmentState {
				module: &module,
				entry_point: Some("fs"),
				targets: &[Some(format.into())],
				compilation_options: Default::default(),
			}),
			multiview_mask: None,
			cache: None,
		});
		let uniform = device.create_buffer(&BufferDescriptor {
			label,
			size: 32,
			usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let (group, texture) = Self::bindings(device, queue, &pipeline, &source, &uniform, &None);
		Self {
			dims: (w, h, format),
			source,
			pipeline,
			group,
			texture,
			uniform,
			sign: None,
		}
	}
	pub fn set_sign(&mut self, device: &Device, queue: &Queue, sign: &Sign, elapsed: std::time::Duration) {
		let frame = sign.as_ref().map(|clip| clip.frame(elapsed).clone());
		let sign = &frame;
		if match (&self.sign, sign) {
			(Some(a), Some(b)) => Arc::ptr_eq(a, b),
			(None, None) => true,
			_ => false,
		} {
			return;
		}
		if let Some(img) = sign
			&& img.dimensions() == (self.texture.width(), self.texture.height())
		{
			queue.write_texture(
				self.texture.as_image_copy(),
				img.as_raw(),
				TexelCopyBufferLayout {
					offset: 0,
					bytes_per_row: Some(img.width() * 4),
					rows_per_image: None,
				},
				self.texture.size(),
			);
		} else {
			(self.group, self.texture) = Self::bindings(device, queue, &self.pipeline, &self.source, &self.uniform, sign);
		}
		self.sign = sign.clone();
	}
	fn bindings(
		device: &Device,
		queue: &Queue,
		pipeline: &RenderPipeline,
		source: &TextureView,
		uniform: &Buffer,
		sign: &Still,
	) -> (BindGroup, Texture) {
		use wgpu::util::DeviceExt;
		let label = Some("wardrobe-sign");
		let (w, h) = sign.as_ref().map_or((1, 1), |img| img.dimensions());
		let data: &[u8] = sign.as_ref().map_or(&[0u8; 4][..], |img| img.as_raw().as_slice());
		let texture = device.create_texture_with_data(
			queue,
			&TextureDescriptor {
				label,
				size: Extent3d {
					width: w,
					height: h,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: TextureDimension::D2,
				// PNG bytes already use the display transfer curve.
				format: if source.texture().format().is_srgb() {
					TextureFormat::Rgba8UnormSrgb
				} else {
					TextureFormat::Rgba8Unorm
				},
				usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
				view_formats: &[],
			},
			Default::default(),
			data,
		);
		let view = texture.create_view(&Default::default());
		let sampler = device.create_sampler(&SamplerDescriptor {
			mag_filter: FilterMode::Linear,
			min_filter: FilterMode::Linear,
			..Default::default()
		});
		let group = device.create_bind_group(&BindGroupDescriptor {
			label,
			layout: &pipeline.get_bind_group_layout(0),
			entries: &[
				BindGroupEntry {
					binding: 0,
					resource: BindingResource::TextureView(&source),
				},
				BindGroupEntry {
					binding: 1,
					resource: uniform.as_entire_binding(),
				},
				BindGroupEntry {
					binding: 2,
					resource: BindingResource::TextureView(&view),
				},
				BindGroupEntry {
					binding: 3,
					resource: BindingResource::Sampler(&sampler),
				},
			],
		});
		(group, texture)
	}
	pub fn encode(&self, q: &Queue, e: &mut CommandEncoder, out: &TextureView, params: [f32; 4]) {
		let mut data = [0f32; 8];
		data[..4].copy_from_slice(&params);
		data[4] = if self.sign.is_some() { 1.0 } else { 0.0 };
		q.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&data));
		let mut p = e.begin_render_pass(&RenderPassDescriptor {
			label: Some("wardrobe-fx"),
			color_attachments: &[Some(RenderPassColorAttachment {
				view: out,
				depth_slice: None,
				resolve_target: None,
				ops: Operations {
					load: LoadOp::Clear(Color::TRANSPARENT),
					store: StoreOp::Store,
				},
			})],
			depth_stencil_attachment: None,
			timestamp_writes: None,
			occlusion_query_set: None,
			multiview_mask: None,
		});
		p.set_pipeline(&self.pipeline);
		p.set_bind_group(0, &self.group, &[]);
		p.draw(0..3, 0..1);
	}
}
#[test]
fn transition_endpoints_and_symmetry() {
	for s in [Style::Wipe, Style::Dissolve, Style::Fade, Style::Pan] {
		assert_eq!(s.visibility(0., false), 1.);
		assert_eq!(s.visibility(0., true), 0.);
		assert_eq!(s.visibility(1., false), 0.);
		assert_eq!(s.visibility(1., true), 1.);
		for i in 0..100 {
			let t = i as f32 / 100.;
			assert!((s.visibility(t, true) + s.visibility(t, false) - 1.).abs() < 1e-6);
		}
	}
}
