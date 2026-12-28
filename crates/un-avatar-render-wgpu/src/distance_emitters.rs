use super::*;
use un_avatar_core::UnaDistanceEmitter;

struct Particle {
	born: f32,
	origin: Vec3,
	velocity: Vec3,
}

pub(super) struct Trail {
	mask: Option<wgpu::BindGroup>,
	pub(super) range: std::ops::Range<u32>,
	spec: UnaDistanceEmitter,
	previous: Option<Vec3>,
	remainder: f64,
	particles: Vec<Particle>,
	seed: u32,
	next: usize,
	last_sources: Vec<Vec3>,
	last_time: f32,
	scale: f32,
}

impl Trail {
	pub(super) fn new(spec: UnaDistanceEmitter) -> Self {
		Self {
			mask: None,
			range: 0..0,
			spec,
			previous: None,
			remainder: 0.,
			particles: Vec::new(),
			seed: 42,
			next: 0,
			last_sources: Vec::new(),
			last_time: 0.,
			scale: 0.,
		}
	}

	// A direct transition between two active clips keeps existing world-space particles.
	pub(super) fn inherit(&mut self, previous: &mut [Self], elapsed: f32) {
		if !self.spec.frames.first().and_then(|f| f.first()).is_some_and(|&v| v >= 0.5) {
			return;
		}
		if let Some(old) = previous.iter_mut().find(|t| {
			t.spec.parent == self.spec.parent
				&& t.spec.sources == self.spec.sources
				&& t.previous.is_some()
				&& elapsed < t.spec.frames.len() as f32 / 60.
		}) {
			self.particles = std::mem::take(&mut old.particles);
			for p in &mut self.particles {
				p.born -= elapsed;
			}
			self.seed = old.seed;
			self.remainder = old.remainder;
		}
	}

	fn random(&mut self) -> f32 {
		self.seed ^= self.seed << 13;
		self.seed ^= self.seed >> 17;
		self.seed ^= self.seed << 5;
		(self.seed >> 8) as f32 / 16777216.
	}

	fn step(&mut self, now: f32, center: Option<Vec3>, rate: f32, scale: f32) {
		self.scale = scale;
		let previous = self.previous;
		self.previous = center;
		let Some(center) = center else {
			self.particles.clear();
			self.remainder = 0.;
			return;
		};
		self.particles.retain(|p| now - p.born < self.spec.lifetime);
		let Some(previous) = previous else { return };
		// Keep sub-particle distances in double precision so repeated short
		// straight segments emit the same count as a single segment.
		let travel = previous.as_dvec3().distance(center.as_dvec3()) * f64::from(rate);
		let first = 1.0 - self.remainder;
		let count = self.remainder + travel;
		self.remainder = count.fract();
		let n = count as usize;
		for i in 0..n.min(self.spec.limit.min(4096).saturating_sub(self.particles.len())) {
			let z = self.random() * 2. - 1.;
			let (s, c) = (self.random() * std::f32::consts::TAU).sin_cos();
			let r = (1. - z * z).sqrt();
			let dir = Vec3::new(c * r, s * r, z);
			let offset = dir * self.random().cbrt() * self.spec.radius * scale;
			self.particles.push(Particle {
				born: now,
				origin: previous.lerp(center, ((first + i as f64) / travel) as f32) + offset,
				velocity: dir * self.spec.speed * scale,
			});
		}
	}

	// Resolve the animated blend against moving sources before measuring travel.
	// Emitted particles stay in world space, including when the wearer turns.
	pub(super) fn sample(&mut self, elapsed: f32, world: &[Mat4], out: &mut Vec<[f32; 11]>) {
		let Some(current) = self
			.spec
			.sources
			.iter()
			.map(|&i| world.get(i).map(|m| m.w_axis.truncate()))
			.collect::<Option<Vec<_>>>()
		else {
			return;
		};
		if self.spec.mask.len() != 65 * 65 || self.spec.frames.len() > 601 {
			return;
		}
		if self.last_sources.is_empty() {
			self.last_sources.clone_from(&current);
		}
		while self.next < self.spec.frames.len() && self.next as f32 <= elapsed * 60. {
			let time = self.next as f32 / 60.;
			let f = &self.spec.frames[self.next];
			self.next += 1;
			if f.len() != 3 + current.len() {
				return;
			}
			let weight: f32 = f[3..].iter().sum();
			// Movement while disabled must not leak into the first active step.
			if self.previous.is_none() && f[0] >= 0.5 && weight > 1e-6 {
				self.last_sources.clone_from(&current);
			}
			let k = ((time - self.last_time) / (elapsed - self.last_time).max(1e-6)).clamp(0., 1.);
			let center = (f[0] >= 0.5 && weight > 1e-6).then(|| {
				self.last_sources
					.iter()
					.zip(&current)
					.zip(&f[3..])
					.map(|((&a, &b), &w)| a.lerp(b, k) * (w / weight))
					.sum::<Vec3>()
			});
			self.step(time, center, f[1], f[2]);
		}
		self.last_time = elapsed;
		self.last_sources = current;
		for p in &self.particles {
			let age = elapsed - p.born;
			let t = age / self.spec.lifetime * 60.;
			if !(0.0..60.0).contains(&t) || out.len() >= 16384 {
				continue;
			}
			let i = t as usize;
			let Some([a, b]) = self.spec.sizes.get(i..=i + 1) else {
				continue;
			};
			let size = a + (b - a) * t.fract();
			let pos = p.origin + p.velocity * age;
			let [r, g, b, alpha] = self.spec.color;
			let [er, eg, eb] = self.spec.emission;
			out.push([pos.x, pos.y, pos.z, size * self.scale, r, g, b, alpha, er, eg, eb]);
		}
	}

	pub(super) fn duration(&self) -> f32 {
		self.spec.frames.len() as f32 / 60. + self.spec.lifetime
	}
}

pub(super) struct Batch {
	pipeline: wgpu::RenderPipeline,
	masks: wgpu::BindGroupLayout,
	buffer: wgpu::Buffer,
}
impl Batch {
	pub(super) fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout, format: wgpu::TextureFormat, samples: u32) -> Self {
		let masks = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("particle mask"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Texture {
						sample_type: wgpu::TextureSampleType::Float { filterable: true },
						view_dimension: wgpu::TextureViewDimension::D2,
						multisampled: false,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::FRAGMENT,
					ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
					count: None,
				},
			],
		});
		Self {
			pipeline: pipeline(device, layout, &masks, format, samples),
			masks,
			buffer: device.create_buffer(&wgpu::BufferDescriptor {
				label: Some("distance emitters"),
				size: 16384 * 44,
				usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
				mapped_at_creation: false,
			}),
		}
	}
	pub(super) fn prepare(&self, device: &wgpu::Device, queue: &wgpu::Queue, t: &mut Trail) {
		use wgpu::util::DeviceExt;
		t.mask.get_or_insert_with(|| {
			let texture = device.create_texture_with_data(
				queue,
				&wgpu::TextureDescriptor {
					label: Some("particle mask"),
					size: wgpu::Extent3d {
						width: 65,
						height: 65,
						depth_or_array_layers: 1,
					},
					mip_level_count: 1,
					sample_count: 1,
					dimension: wgpu::TextureDimension::D2,
					format: wgpu::TextureFormat::R8Unorm,
					usage: wgpu::TextureUsages::TEXTURE_BINDING,
					view_formats: &[],
				},
				wgpu::util::TextureDataOrder::LayerMajor,
				&t.spec.mask,
			);
			let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
				min_filter: wgpu::FilterMode::Linear,
				mag_filter: wgpu::FilterMode::Linear,
				..Default::default()
			});
			device.create_bind_group(&wgpu::BindGroupDescriptor {
				label: Some("particle mask"),
				layout: &self.masks,
				entries: &[
					wgpu::BindGroupEntry {
						binding: 0,
						resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())),
					},
					wgpu::BindGroupEntry {
						binding: 1,
						resource: wgpu::BindingResource::Sampler(&sampler),
					},
				],
			})
		});
	}
	pub(super) fn upload(&self, queue: &wgpu::Queue, data: &[[f32; 11]]) {
		queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(data));
	}
	pub(super) fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, globals: &'a wgpu::BindGroup, trail: &'a Trail) {
		if let Some(mask) = &trail.mask
			&& !trail.range.is_empty()
		{
			pass.set_pipeline(&self.pipeline);
			pass.set_bind_group(0, globals, &[]);
			pass.set_bind_group(1, mask, &[]);
			pass.set_vertex_buffer(0, self.buffer.slice(..));
			pass.draw(0..6, trail.range.clone());
		}
	}
}
fn pipeline(
	device: &wgpu::Device,
	globals_layout: &wgpu::BindGroupLayout,
	masks: &wgpu::BindGroupLayout,

	surface_format: wgpu::TextureFormat,
	sample_count: u32,
) -> wgpu::RenderPipeline {
	let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some("distance_emitters"),
		source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("../shaders/distance_emitters.wgsl"))),
	});
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("distance_emitters"),
		bind_group_layouts: &[Some(globals_layout), Some(masks)],
		immediate_size: 0,
	});
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("distance_emitters"),
		layout: Some(&layout),
		cache: None,
		vertex: wgpu::VertexState {
			module: &shader,
			entry_point: Some("vs_main"),
			compilation_options: Default::default(),
			buffers: &[wgpu::VertexBufferLayout {
				array_stride: 44,
				step_mode: wgpu::VertexStepMode::Instance,
				attributes: &wgpu::vertex_attr_array![0=>Float32x4,1=>Float32x4,2=>Float32x3],
			}],
		},
		fragment: Some(wgpu::FragmentState {
			module: &shader,
			entry_point: Some("fs_main"),
			compilation_options: Default::default(),
			targets: &[Some(wgpu::ColorTargetState {
				format: surface_format,
				blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
				write_mask: wgpu::ColorWrites::ALL,
			})],
		}),
		primitive: wgpu::PrimitiveState {
			topology: wgpu::PrimitiveTopology::TriangleList,
			..Default::default()
		},
		depth_stencil: Some(wgpu::DepthStencilState {
			format: wgpu::TextureFormat::Depth24PlusStencil8,
			depth_write_enabled: Some(false),
			depth_compare: Some(wgpu::CompareFunction::LessEqual),
			stencil: wgpu::StencilState::default(),
			bias: wgpu::DepthBiasState::default(),
		}),
		multisample: wgpu::MultisampleState {
			count: sample_count,
			..Default::default()
		},
		multiview_mask: None,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn trail() -> Trail {
		Trail::new(UnaDistanceEmitter {
			mask: vec![255; 65 * 65],
			parent: 0,
			sources: vec![0, 1],
			limit: 1000,
			lifetime: 1.,
			speed: 0.,
			radius: 0.,
			color: [1.; 4],
			emission: [1.; 3],
			sizes: vec![1.; 61],
			frames: (0..=60).map(|i| vec![1., 120., 1., (60 - i) as f32, i as f32]).collect(),
		})
	}
	fn sample(t: &mut Trail, seconds: f32, offset: f32) -> Vec<[f32; 11]> {
		let mut out = vec![];
		t.sample(
			seconds,
			&[
				Mat4::from_translation(Vec3::X * offset),
				Mat4::from_translation(Vec3::X * (1. + offset)),
			],
			&mut out,
		);
		out
	}
	#[test]
	fn moving_blend_retains_world_trail_across_render_rates() {
		let run = |fps| {
			let mut t = trail();
			for i in 0..fps / 2 {
				let s = i as f32 / fps as f32;
				sample(&mut t, s, s);
			}
			sample(&mut t, 0.5, 0.5)
		};
		let a = run(30);
		assert_eq!(a.len(), 120);
		assert!(a[0][0] < 0.01);
		assert!(a.last().unwrap()[0] > 0.99);
		for b in [run(60), run(120)] {
			assert_eq!(a.len(), b.len());
			for (p, q) in a.iter().zip(b) {
				assert!((p[0] - q[0]).abs() < 0.02);
			}
		}
	}
	#[test]
	fn inactive_resets_and_reactivation_has_no_jump() {
		let mut t = trail();
		t.spec.frames[15][0] = 0.;
		assert!(!sample(&mut t, 0.2, 0.).is_empty());
		assert!(sample(&mut t, 0.25, 0.).is_empty());
		assert!(sample(&mut t, 0.267, 5.).is_empty());
		assert!(sample(&mut t, 0.3, 5.).len() <= 5);
		assert!(sample(&mut t, 2.1, 5.).is_empty());
	}
	#[test]
	fn active_transition_preserves_age_and_caps_population() {
		let mut old = trail();
		old.spec.limit = 5;
		assert_eq!(sample(&mut old, 0.5, 0.).len(), 5);
		let mut next = trail();
		next.inherit(&mut [old], 0.5);
		assert_eq!(sample(&mut next, 0., 0.).len(), 5);
		assert!(next.particles.iter().all(|p| p.born < 0.));
	}
}
