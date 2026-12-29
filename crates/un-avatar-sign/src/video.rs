use super::*;
use std::{
	process::{Command, Stdio},
	thread,
	time::Instant,
};

fn program() -> Option<std::path::PathBuf> {
	#[cfg(all(windows, target_arch = "x86_64"))]
	if let Some(path) = crate::decoder::installed() {
		return Some(path);
	}
	let name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
	std::env::split_paths(&std::env::var_os("PATH")?)
		.filter(|p| p.is_absolute())
		.map(|p| p.join(name))
		.find(|p| p.is_file())
}
pub fn available() -> bool {
	program().is_some()
}
fn run(program: &Path, path: &Path, ext: &str, audio: bool, cap: usize) -> Result<Vec<u8>, String> {
	let mut cmd = Command::new(program);
	#[cfg(windows)]
	{
		use std::os::windows::process::CommandExt;
		cmd.creation_flags(0x08000000);
	}
	cmd.args([
		"-nostdin",
		"-v",
		"error",
		"-xerror",
		"-max_alloc",
		"134217728",
		"-filter_threads",
		"1",
		"-threads",
		"2",
		"-protocol_whitelist",
		"file",
		"-f",
		if ext == "webm" { "matroska" } else { "mov" },
	]);
	if !audio && ext == "webm" {
		let mut header = Vec::new();
		std::fs::File::open(path)
			.map_err(|e| e.to_string())?
			.take(65536)
			.read_to_end(&mut header)
			.map_err(|e| e.to_string())?;
		if header.windows(5).any(|b| b == b"V_VP9") {
			cmd.args(["-c:v", "libvpx-vp9"]);
		}
	}
	cmd.arg("-i").arg(path).args(["-t", "10.1", "-sn", "-dn"]);
	if audio {
		cmd.args(["-vn", "-map", "0:a:0?", "-ac", "2", "-ar", "48000", "-f", "f32le"]);
	} else {
		cmd.args([
			"-an",
			"-map",
			"0:v:0",
			"-vf",
			"fps=24,scale=320:320:force_original_aspect_ratio=decrease,format=rgba,pad=320:320:(ow-iw)/2:(oh-ih)/2:color=black@0",
			"-f",
			"rawvideo",
		]);
	}
	let mut child = cmd
		.arg("pipe:1")
		.stdin(Stdio::null())
		.stdout(Stdio::piped())
		.stderr(Stdio::null())
		.spawn()
		.map_err(|e| e.to_string())?;
	let out = child.stdout.take().unwrap();
	let read = thread::spawn(move || {
		let mut data = Vec::new();
		out.take(cap as u64 + 1).read_to_end(&mut data).map(|_| data)
	});
	let start = Instant::now();
	let success = loop {
		match child.try_wait() {
			Ok(Some(s)) => break s.success(),
			Ok(None) if start.elapsed() < Duration::from_secs(6) => thread::sleep(Duration::from_millis(10)),
			_ => {
				let _ = child.kill();
				let _ = child.wait();
				return Err("video timeout".into());
			}
		}
	};
	let data = read.join().map_err(|_| "decoder stopped")?.map_err(|e| e.to_string())?;
	if data.len() > cap {
		return Err("video exceeds 10 seconds".into());
	}
	if !success && !(audio && data.is_empty()) {
		return Err("FFmpeg decode failed".into());
	}
	Ok(data)
}
pub(super) fn decode(clip: &mut Clip, path: &Path, ext: &str) -> Result<(), String> {
	const SIZE: usize = 320 * 320 * 4;
	let program = program().ok_or("FFmpeg not found")?;
	let frames = run(&program, path, ext, false, SIZE * 240)?;
	if frames.is_empty() || frames.len() % SIZE != 0 {
		return Err("invalid video".into());
	}
	for frame in frames.chunks_exact(SIZE) {
		clip.add(
			RgbaImage::from_raw(320, 320, frame.to_vec()).unwrap(),
			Duration::from_secs_f64(1. / 24.),
		)?;
	}
	drop(frames);
	let pcm = run(&program, path, ext, true, 48000 * 8 * 10)?;
	clip.audio = Arc::new(
		pcm.chunks_exact(4)
			.map(|b| f32::from_le_bytes(b.try_into().unwrap()).clamp(-1., 1.))
			.collect(),
	);
	if let Some(last) = clip.frames.last_mut() {
		last.0 = last.0.max(Duration::from_secs_f64(clip.audio.len() as f64 / 96000.));
	}
	Ok(())
}
