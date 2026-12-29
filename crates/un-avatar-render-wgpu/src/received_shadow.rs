//! The shadow that the avatar casts on itself, for the materials that take one (`_ShadowReceive` of lilToon).

use glam::{Mat4, Vec3};

pub(crate) const MAP_SIZE: u32 = 2048;
const MAP_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// Bones end inside the body: room for the crown, the soles, and clothes around them.
const BODY_MARGIN_M: f32 = 0.3;
/// Steps of the covered radius, so that the grid stays put while the avatar moves.
const RADIUS_STEP_M: f32 = 0.25;

pub(crate) struct ReceivedShadow {
	pub(crate) view: wgpu::TextureView,
	pub(crate) frame_buffer: wgpu::Buffer,
	pub(crate) frame_bind_group: wgpu::BindGroup,
	pub(crate) pipeline: wgpu::RenderPipeline,
	/// What the bones reach, in world space.
	pub(crate) bounds: Option<(Vec3, Vec3)>,
}

/// A depth texture; the smallest one stands in where there is no shadow.
pub(crate) fn create_map(device: &wgpu::Device, size: u32) -> wgpu::TextureView {
	device
		.create_texture(&wgpu::TextureDescriptor {
			label: Some("received_shadow_map"),
			size: wgpu::Extent3d {
				width: size,
				height: size,
				depth_or_array_layers: 1,
			},
			mip_level_count: 1,
			sample_count: 1,
			dimension: wgpu::TextureDimension::D2,
			format: MAP_FORMAT,
			usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
			view_formats: &[],
		})
		.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(crate) fn create_pipeline(
	device: &wgpu::Device,
	layout: &wgpu::PipelineLayout,
	shader: &wgpu::ShaderModule,
	vertices: &wgpu::VertexBufferLayout<'_>,
	cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("received_shadow"),
		layout: Some(layout),
		cache,
		vertex: wgpu::VertexState {
			module: shader,
			entry_point: Some("vs_main"),
			compilation_options: Default::default(),
			buffers: std::slice::from_ref(vertices),
		},
		fragment: Some(wgpu::FragmentState {
			module: shader,
			entry_point: Some("fs_shadow_caster"),
			compilation_options: Default::default(),
			targets: &[],
		}),
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: Some(wgpu::DepthStencilState {
			format: MAP_FORMAT,
			depth_write_enabled: Some(true),
			depth_compare: Some(wgpu::CompareFunction::LessEqual),
			stencil: wgpu::StencilState::default(),
			bias: wgpu::DepthBiasState::default(),
		}),
		multisample: wgpu::MultisampleState::default(),
		multiview_mask: None,
	})
}

/// The avatar as the light sees it, and the size of one texel in metres.
pub(crate) fn light_view_proj((min, max): (Vec3, Vec3), to_light: Vec3) -> (Mat4, f32) {
	let radius = ((max - min).length() * 0.5 + BODY_MARGIN_M).max(RADIUS_STEP_M);
	let radius = (radius / RADIUS_STEP_M).ceil() * RADIUS_STEP_M;
	let texel = radius * 2.0 / MAP_SIZE as f32;
	let to_light = to_light.try_normalize().unwrap_or(Vec3::Y);
	let up = if to_light.y.abs() > 0.99 { Vec3::Z } else { Vec3::Y };
	let rotation = Mat4::look_at_rh(Vec3::ZERO, -to_light, up);
	let center = rotation.transform_point3((min + max) * 0.5);
	let snapped = Vec3::new(
		(center.x / texel).round() * texel,
		(center.y / texel).round() * texel,
		center.z + radius,
	);
	let view = Mat4::from_translation(-snapped) * rotation;
	(
		Mat4::orthographic_rh(-radius, radius, -radius, radius, 0.0, radius * 2.0) * view,
		texel,
	)
}

#[cfg(test)]
mod tests {
	use super::*;

	const BODY: (Vec3, Vec3) = (Vec3::new(-0.6, 0.0, -0.2), Vec3::new(0.6, 1.5, 0.3));

	#[test]
	fn the_light_sees_the_whole_avatar_and_nearer_things_come_first() {
		for to_light in [Vec3::new(0.3, 0.5, 0.8), Vec3::Y, Vec3::NEG_Y, Vec3::X, Vec3::ZERO] {
			let (light, texel) = light_view_proj(BODY, to_light);
			assert!((0.0005..0.002).contains(&texel), "{texel}");
			for corner in 0..8 {
				let pick = |bit: u32, low: f32, high: f32| if corner & bit == 0 { low } else { high };
				let point = Vec3::new(
					pick(1, BODY.0.x, BODY.1.x),
					pick(2, BODY.0.y, BODY.1.y),
					pick(4, BODY.0.z, BODY.1.z),
				);
				let seen = light.project_point3(point);
				assert!(
					seen.x.abs() < 1.0 && seen.y.abs() < 1.0 && (0.0..1.0).contains(&seen.z),
					"{to_light} {seen}"
				);
			}
			let to_light = to_light.try_normalize().unwrap_or(Vec3::Y);
			let middle = (BODY.0 + BODY.1) * 0.5;
			assert!(light.project_point3(middle + to_light * 0.1).z < light.project_point3(middle).z);
		}
	}

	#[test]
	fn small_moves_keep_the_shadow_on_the_same_grid() {
		let to_light = Vec3::new(0.3, 0.5, 0.8);
		let (light, texel) = light_view_proj(BODY, to_light);
		let step = Vec3::new(0.0137, 0.0052, -0.0071);
		let (moved, same_texel) = light_view_proj((BODY.0 + step, BODY.1 + step), to_light);
		assert_eq!(texel, same_texel);
		let point = Vec3::new(0.1, 1.2, 0.05);
		let shift = (moved.project_point3(point) - light.project_point3(point)) * MAP_SIZE as f32 * 0.5;
		assert!(
			(shift.x - shift.x.round()).abs() < 0.01 && (shift.y - shift.y.round()).abs() < 0.01,
			"{shift}"
		);
	}
}
