//! `dress <out.unavatar> <avatar prefab> <outfit prefab,...|-> <package>...` where a prefab is a GUID or the end of its path.
//! Prefix with --fbx-materials to match outfit slots to FBX face materials within each color folder.
//! With only packages after `list`, it lists the prefabs.

use std::{path::PathBuf, time::Instant};

use un_avatar_io_unity::{contents::Contents, dress, package::Library};

fn main() -> Result<(), Box<dyn std::error::Error>> {
	let mut args = std::env::args().skip(1).collect::<Vec<_>>();
	let mode = if args.first().is_some_and(|s| s == "--fbx-materials") {
		args.remove(0);
		if args.len() < 4 || !args[0].ends_with(".unavatar") {
			return Err("--fbx-materials requires an .unavatar output, avatar, outfit and packages".into());
		}
		dress::OutfitMaterials::MatchSource
	} else {
		dress::OutfitMaterials::Prefab
	};
	let listing = args.first().is_some_and(|a| a == "list");
	let files = args.iter().skip(if listing { 1 } else { 3 }).map(PathBuf::from).collect::<Vec<_>>();
	let start = Instant::now();
	let mut library = Library::open(&files)?;
	let prefabs = dress::prefabs(&library);
	if listing {
		let contents = Contents::read(&library);
		for (kind, items) in [("avatar", contents.avatars), ("outfit", contents.outfits)] {
			for i in items {
				println!("{kind} {} {} ({})", i.guid, i.name, i.folder);
			}
		}
		println!("{} prefabs, {:.2?}", prefabs.len(), start.elapsed());
		return Ok(());
	}
	let find = |name: &str| {
		prefabs
			.iter()
			.find(|p| p.0 == name || p.1.ends_with(name))
			.map(|p| p.0.clone())
			.ok_or(format!("no prefab {name}"))
	};
	if args[1] == "tree" {
		// `- tree <prefab> <package>...` prints the objects of one prefab.
		let mut prefabs = un_avatar_io_unity::prefab::Prefabs::new(&library);
		let mut scene = un_avatar_io_unity::scene::Scene::default();
		let flat = prefabs.open(&find(&args[2])?)?;
		scene.add(&flat, None)?;
		for (i, n) in scene.nodes.iter().enumerate() {
			let kinds = n.components.iter().map(|c| scene.components[*c].kind.as_str()).collect::<Vec<_>>();
			println!(
				"{}{} {:?} {:?} {:?} {kinds:?}",
				if n.active { "" } else { "(off) " },
				scene.path(i),
				n.translation,
				n.rotation,
				n.scale
			);
		}
		println!(
			"changes: {} made, {} for objects that are gone, {:.2?}",
			prefabs.changed,
			prefabs.stale,
			start.elapsed()
		);
		return Ok(());
	}
	let avatar = find(&args[1])?;
	let (together, list) = args[2].strip_prefix('=').map_or((false, args[2].as_str()), |l| (true, l));
	let outfits = list.split(',').filter(|o| *o != "-").map(find).collect::<Result<Vec<_>, _>>()?;
	println!("read {} files in {:.2?}", library.assets.len(), start.elapsed());
	let outfits = outfits.iter().map(String::as_str).collect::<Vec<_>>();
	// The avatar's own clothes first, then each outfit by itself. `=` in front of the list wears all at once.
	// `MIX="0,2:0/Boots;2/Dress"` wears the first and the third outfit without the boots of one and the dress of the other.
	let mixed = std::env::var("MIX").unwrap_or_default();
	let mixes = mixed.split('|').filter(|m| !m.is_empty()).enumerate().map(|(i, m)| {
		let (worn, off) = m.split_once(':').unwrap_or((m, ""));
		dress::Set {
			name: format!("Mix {}", i + 1),
			outfits: worn.split(',').filter_map(|o| o.parse().ok()).collect(),
			off: off
				.split(';')
				.filter_map(|p| p.split_once('/').and_then(|(o, p)| Some((o.parse().ok()?, p.to_string()))))
				.collect(),
			..Default::default()
		}
	});
	let plan = un_avatar_io_unity::plan::plan(&mut library, &avatar, &outfits, &mixes.collect::<Vec<_>>())?;
	for (o, pieces) in plan.pieces.iter().enumerate() {
		for p in pieces {
			println!("  {o}/{} {:?}", p.path, p.places);
		}
	}
	for set in &plan.sets[1..] {
		println!(
			"{}: takes off {:?}, lets go of {:?}, leaves alone {:?}",
			set.name,
			set.hide,
			set.shapes.iter().map(|s| &s.1).collect::<Vec<_>>(),
			set.still.iter().map(|s| &s.1).collect::<Vec<_>>()
		);
	}
	println!("not for this avatar: {:?}, missing {}", plan.strangers, plan.missing);
	println!("planned in {:.2?}", start.elapsed());
	let mut sets = plan.sets;
	if together {
		let all = dress::Set {
			name: "All".into(),
			outfits: (0..outfits.len()).collect(),
			..Default::default()
		};
		sets = vec![all];
	}
	// An output that is a package gets prefabs for Unity instead.
	if args[0].ends_with(".unitypackage") {
		let sets = if together { &sets[..] } else { &sets[1..] };
		for note in un_avatar_io_unity::export::package(&mut library, &avatar, &outfits, sets, args[0].as_ref())? {
			println!("- {note}");
		}
		println!("done in {:.2?}", start.elapsed());
		return Ok(());
	}
	for note in dress::build_with_materials(&mut library, &avatar, &outfits, &sets, args[0].as_ref(), mode)? {
		println!("- {note}");
	}
	println!("done in {:.2?}", start.elapsed());
	Ok(())
}
