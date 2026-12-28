//! The U.N. Avatar package: the app window, the renderer with Spout2, and the command-line tool.

use crate::unpm_pack::{self as pack, App, Options};
use anyhow::{Result, ensure};
use std::ffi::OsString;
use std::path::Path;

pub fn make_unpm_package(repo: &Path, args: Vec<OsString>) -> Result<()> {
	let o = Options::parse(repo, env!("CARGO_PKG_VERSION"), args)?;
	// Without Spout2 the renderer still starts, but OBS never receives the picture.
	ensure!(
		crate::spout2_dev_available(repo),
		"Spout2 is not prepared. Run `cargo xtask spout2` first."
	);
	if !o.skip_build {
		let build = || pack::cargo(repo, "un-avatar", &o.target, "3");
		pack::run(build()?.args(["-p", "un-avatar", "-p", "un-avatar-cli"]))?;
		let mut renderer = build()?;
		renderer.args([
			"-p",
			"un-avatar-render-wgpu",
			"--bin",
			"un-avatar-renderer",
			"--features",
			"spout-sdk",
		]);
		crate::set_spout_env(repo, &mut renderer)?;
		pack::run(&mut renderer)?;
	}
	let app = App {
		id: "un-avatar",
		repository: "usagi/un-avatar",
		files: vec![
			("un-avatar.exe", o.program("un-avatar.exe")),
			("un-avatar-renderer.exe", o.program("un-avatar-renderer.exe")),
			("un-avatar-cli.exe", o.program("un-avatar-cli.exe")),
			("Spout.dll", crate::spout2_package_dir(repo).join("Spout.dll")),
			("LICENSE", repo.join("LICENSE")),
		],
		docs: &[
			("README.md", "README.md"),
			("manual.ja.md", "docs/manual.ja.md"),
			("manual.en.md", "docs/manual.en.md"),
			("manual-home.png", "docs/images/manual-home.png"),
			("manual-avatars.png", "docs/images/manual-avatars.png"),
		],
		projects: &["apps/un-avatar", "crates/un-avatar-render-wgpu", "crates/un-avatar-cli"],
		notices: vec![
			"docs/third-party-licenses.md".into(),
			"apps/un-avatar/LICENSE.unuit".into(),
		],
	};
	pack::package(repo, &app, &o)?;
	Ok(())
}
