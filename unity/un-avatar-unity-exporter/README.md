# U.N. Avatar Unity Exporter

Unity で仕上げたアバターと衣装を、配信用の `.unavatar` に書き出します。

1. VCC の **Settings → Packages → Add Repository** に下の URL を登録します。登録済みなら追加し直す必要はありません。
2. プロジェクトの **Manage Project** で **U.N. Avatar Unity Exporter** を追加または更新します。
3. Unity の **Tools → U.N. Avatar → Export .unavatar** でアバターと保存先を選びます。今の姿だけなら **Current to Base Only** で書き出し、ファイルを U.N. Avatar にドロップしてください。

Export an avatar and its outfits from Unity for use on stream. In VCC, add this URL under **Settings → Packages → Add Repository**. In **Manage Project**, add or update **U.N. Avatar Unity Exporter**. Existing subscribers keep the same URL.

```text
https://usagi.github.io/un-avatar/vcc/index.json
```

## Requirements

- Unity 2022.3 LTS
- Optional: VRC SDK Avatars, Modular Avatar, NDMF, lilToon

The exporter includes a built-in minimal GLB writer. UnityGLTF is not required.

## Usage

1. Install via VCC as above, or add the local package from `unity/un-avatar-unity-exporter` for development.
2. Open `Tools > U.N. Avatar > Export .unavatar`.
3. Select the avatar root.
4. Choose `Wardrobe` for a full wardrobe-capable `.unavatar`, or `Current to Base Only` to write the current scene state as Base while keeping captured wardrobe settings untouched.
5. For `Wardrobe`, set the avatar to the base appearance and click `Capture Current As Base`.
6. Change the scene to an outfit appearance, enter a set name, then click `Capture Current As New Set`.
7. Repeat or duplicate captured sets for additional outfits.
8. Select a set row to apply it and copy its name into `Set Name`.
9. Adjust the scene, edit `Set Name` if needed, then use the row `Update` button to overwrite that set.
10. Use `Base` or select a set row to restore a captured state in the Unity scene.
11. Use `Restore from .unavatar` to restore Base operations and captured wardrobe sets from an existing `.unavatar`.
12. Click `Export`. Validation runs automatically; the standalone `Validate` button is available only in Developer mode.

## Developer Mode

Developer mode is off by default. Turn it on at the bottom of the exporter
window only when diagnostic output or release-gated benchmark tools are needed.

PNG encoder benchmarking is also off by default. Enable `PNG Encoder Benchmark`
inside Developer mode to activate `Tools > U.N. Avatar > Benchmark PNG Encoders`
and the matching in-window run button. The benchmark writes
`un-avatar-png-encoder-benchmark.csv` under the system temp directory. Each row
also decodes the generated PNG and checks that the resulting RGBA pixels match
the benchmark input exactly.

The encoder policy is documented in
`docs/unity-exporter-png-encoding.md`. The native fpng path is only for generated
RAW RGBA that must become PNG; source-backed PNG/JPEG assets are preserved and
not re-encoded.

The exporter writes:

- `avatar.unavatar`
- `avatar.unavatar.report.json`

Supported Animator curve bindings are preserved for the whole clip, including zero-valued resets. Files exported with the earlier 32-binding limit need to be exported again to recover omitted data; updating the exporter alone cannot repair an existing `.unavatar`. The same applies to menu dials, colors that belong to materials used only by a menu switch, and FX controllers with more than 32 layers, which 2.4 and earlier cut off.

## Prototype Scope

The exporter writes a built-in-writer GLB and patches the root glTF JSON with a `UN_avatar` extension. Modular Avatar is not baked into the mesh at export time; supported component data is carried as metadata for the runtime resolver.

`Wardrobe` is the v2 target mode. It stores all captured wardrobe sets in one `.unavatar` using authored capture diffs. `Current to Base Only` is a lightweight mode that writes the current scene state as Base and ignores captured wardrobe sets for that export. Full FX Animator evaluation is intentionally out of scope for this prototype.
