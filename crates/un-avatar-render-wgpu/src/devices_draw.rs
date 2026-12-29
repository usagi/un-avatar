//! 仮の機器を、半透明の1つの物として描く。

use super::input_devices::Vertex;
use std::borrow::Cow;

struct Made {
	target: (wgpu::TextureFormat, u32),
	/// 奥行きだけを先に描く物と、いちばん手前の面だけに色を付ける物。
	pipelines: [wgpu::RenderPipeline; 2],
	buffer: wgpu::Buffer,
}

#[derive(Default)]
pub(super) struct Pass {
	pub vertices: Vec<Vertex>,
	made: Option<Made>,
}

impl Pass {
	pub fn upload(
		&mut self,
		device: &wgpu::Device,
		queue: &wgpu::Queue,
		globals: &wgpu::BindGroupLayout,
		format: wgpu::TextureFormat,
		samples: u32,
	) {
		if self.vertices.is_empty() {
			return;
		}
		let data: &[u8] = bytemuck::cast_slice(&self.vertices);
		let size = data.len() as u64;
		if self
			.made
			.as_ref()
			.is_none_or(|m| m.target != (format, samples) || m.buffer.size() < size)
		{
			self.made = Some(Made {
				target: (format, samples),
				pipelines: pipelines(device, globals, format, samples),
				buffer: device.create_buffer(&wgpu::BufferDescriptor {
					label: Some("input devices"),
					size: size.next_power_of_two(),
					usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
					mapped_at_creation: false,
				}),
			});
		}
		queue.write_buffer(&self.made.as_ref().expect("made above").buffer, 0, data);
	}

	pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, globals: &'a wgpu::BindGroup) {
		let Some(made) = self.made.as_ref().filter(|_| !self.vertices.is_empty()) else {
			return;
		};
		pass.set_bind_group(0, globals, &[]);
		pass.set_vertex_buffer(0, made.buffer.slice(..));
		for pipeline in &made.pipelines {
			pass.set_pipeline(pipeline);
			pass.draw(0..self.vertices.len() as u32, 0..1);
		}
	}
}

fn pipelines(
	device: &wgpu::Device,
	globals: &wgpu::BindGroupLayout,
	format: wgpu::TextureFormat,
	samples: u32,
) -> [wgpu::RenderPipeline; 2] {
	let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some("input devices"),
		source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("../shaders/input_devices.wgsl"))),
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("input devices"),
		bind_group_layouts: &[Some(globals)],
		immediate_size: 0,
	});
	[false, true].map(|colored| {
		device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
			label: Some("input devices"),
			layout: Some(&layout),
			cache: None,
			vertex: wgpu::VertexState {
				module: &shader,
				entry_point: Some("vs_main"),
				compilation_options: Default::default(),
				buffers: &[wgpu::VertexBufferLayout {
					array_stride: std::mem::size_of::<Vertex>() as u64,
					step_mode: wgpu::VertexStepMode::Vertex,
					attributes: &wgpu::vertex_attr_array![0=>Float32x3,1=>Float32x3,2=>Float32x4],
				}],
			},
			fragment: Some(wgpu::FragmentState {
				module: &shader,
				entry_point: Some("fs_main"),
				compilation_options: Default::default(),
				targets: &[Some(wgpu::ColorTargetState {
					format,
					blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
					write_mask: if colored {
						wgpu::ColorWrites::ALL
					} else {
						wgpu::ColorWrites::empty()
					},
				})],
			}),
			primitive: wgpu::PrimitiveState::default(),
			depth_stencil: Some(wgpu::DepthStencilState {
				format: wgpu::TextureFormat::Depth24PlusStencil8,
				depth_write_enabled: Some(!colored),
				depth_compare: Some(if colored {
					wgpu::CompareFunction::Equal
				} else {
					wgpu::CompareFunction::Less
				}),
				stencil: wgpu::StencilState::default(),
				bias: wgpu::DepthBiasState::default(),
			}),
			multisample: wgpu::MultisampleState {
				count: samples,
				..Default::default()
			},
			multiview_mask: None,
		})
	})
}
