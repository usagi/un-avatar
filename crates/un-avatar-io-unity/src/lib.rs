//! Reads avatars and outfits straight from `.unitypackage` files, and writes prefabs for them, without Unity.

mod animator;
pub mod contents;
mod cube;
pub mod dress;
pub mod export;
pub mod fbx;
mod material;
mod mesh_asset;
pub mod pace;
pub mod package;
mod particles;
mod payload;
pub mod plan;
pub mod prefab;
mod reactive;
pub mod scene;
pub mod yaml;
