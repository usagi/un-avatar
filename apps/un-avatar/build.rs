fn main() {
	#[cfg(windows)]
	{
		let icon = std::path::Path::new("../../assets/icons/un-avatar.ico");
		println!("cargo:rerun-if-changed={}", icon.display());
		if icon.is_file() {
			let mut res = winresource::WindowsResource::new();
			res.set_icon(icon.to_str().expect("icon path utf-8"));
			res.set("ProductName", "U.N. Avatar");
			res.set("FileDescription", "U.N. Avatar — Desktop Console");
			res.set("LegalCopyright", "USAGI.NETWORK");
			if let Err(err) = res.compile() {
				println!("cargo:warning=winresource skipped: {err}");
			}
		}
	}
}
