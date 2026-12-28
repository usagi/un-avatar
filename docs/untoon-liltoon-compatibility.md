# UNToon v2 lilToon Compatibility Plan

UNToon v2 は lilToon 互換を基準にする。v1 の MToon 互換 shader は参考実装であり、派生元や制約条件ではない。MToon-like な係数へ lilToon 表現を押し込まない。`.unavatar` / lilToon 入力は実装上 `UnaLilToonLikeMaterial` を正本として import し、VRM0/1 や MToon 入力は UNToon semantic material へ正規化する。

## Reference

- lilToon reference: `jp.lilxyzw.liltoon` 2.3.2, MIT License
- Local reference package: `Packages/jp.lilxyzw.liltoon`
- Primary shader files:
  - `Shader/Includes/lil_common_functions.hlsl`
  - `Shader/Includes/lil_pass_forward_normal.hlsl`
  - `Shader/Includes/lil_common_frag.hlsl`
  - `Shader/Includes/lil_common_frag_alpha.hlsl`
  - `Shader/Includes/lil_common_vert.hlsl`
- Current first-pass source blocks:
  - `lil_common_functions.hlsl`: `lilTooningScale`, `lilBlendColor`
  - `lil_common_frag.hlsl`: `lilGetShading`, `lilGetMatCap`, reflection / rim / emission blocks
  - `lil_pass_forward_gem.hlsl`: Gem environment reflection block

WGSL は独立実装とする。ただし、挙動を移植する機能では lilToon の該当 HLSL block を source reference として明示的に読む。

## Material Architecture

- `UnaLilToonLikeMaterial`: v2 開発中の lilToon source profile。lilToon-compatible な Shadow / MatCap / Reflection / Rim / Outline をここへ保持し、UNToon semantic material へ正規化する。
- `UnaMtoonMaterial`: legacy MToon / VRM import 用 source profile。v2 lilToon 互換機能をここへ追加せず、MToon 由来の値を UNToon semantic material へ変換する。
- `UnaMaterialPbr`: glTF/PBR由来の共通 material container。UNPBR の設計正本ではなく、`liltoon_like` / `mtoon` などの source profile payload をぶら下げる既存構造。
- Renderer の通常描画 / runtime requirement / texture role 判定は `UnaRuntimeToonModel::UNToon` と `liltoon_like_runtime()` を経由する。MToon source profile は互換ロード時に `UnaLilToonLikeMaterial` へ正規化し、診断では `*_source_profile()` を参照して provenance を残す。v1 互換性は MToon source profile を runtime UNToon semantic view へ変換する作業として扱い、MToon 専用 renderer へ戻さない。
- Renderer はモデル単位の UNToon dynamic variant planning で、必要な material features、screen-grab、Fur、Gem、AudioLink、GPU skinning / morph resource を集計し、そのモデルに必要十分な shader resource layout を作る。現在の `FullOnePass` / `Portable16` は実装上の歴史名であり、正式な外部 tier ではない。
- Adapter が必要 resource を満たせない場合は、最低保証構成へ固定 fallback し、UNAvatar 側で警告を出す。fallback は互換性維持のための低機能構成であり、lilToon 利用層の標準品質目標ではない。

## Development Rule

画像差分から係数を闇雲に合わせない。次の単位で互換性を確認する。

1. Source properties: Unity material / `.unavatar` が保持すべき property と texture slot
2. Import mapping: `UN_avatar_material` raw params から `UnaLilToonLikeMaterial` runtime parameter への変換
3. Shader behavior: lilToon 本家の計算単位に対応する WGSL 実装
4. Validation sample: Base / original / noble1 / noble13 での見え方確認
5. Known gaps: 未対応 feature と近似理由

`UnaLilToonLikeMaterial` の内部 parameter は、できるだけ単位・次元の整合性を持つ値にする。長さは meters、角度は radians、強度や blend weight は原則 `[0..1]` の無次元量として扱う。色 factor は `colorFactorColorSpace` で source 保存色空間を明示し、renderer uniform 化時に linear RGB へ正規化する。lilToon の Unity material property は source profile であり、互換 import layer が v2 parameter へ変換する。

## Current Snapshot (2026-06-05)

- UNToon dynamic variant が lilToon-compatible path の正本。現在の `FullOnePass` 相当 shader は高機能モデル向けの暫定 monolithic implementation、`Portable16` 相当 shader は最低保証 fallback の暫定 implementation であり、どちらも正式 tier ではない。
- 大きな描画破綻は screen UV / render state / reflection / MatCap / transparency / Fur / Glitter / Gem/refraction の既知問題修正で解消済み。`Mat_Stockings` 周辺の暗色化・強い艶は、今後は broad checklist blocker ではなく数値 trace で追う。
- Fur は Geometry Shader 互換の Compute Fur Cards 実装へ整理済み。旧 shell fallback は削除済みで、`mizuki-split` 目視試験では不具合なし。
- Glitter は本家 source params と基本挙動を実装済み。ただし full material coverage は検証素材不足のため、VR parallax など一部は継続確認扱い。
- Gem/refraction は screen-grab background refraction、roughness LOD、backface chromatic environment sampling まで実装済み。full Gem pass の cubemap / PMREM / HDR decode / stereo parity は未完了。
- 明確な未実装優先候補は AudioLink、Shadow LUT / receive attenuation / 2nd-3rd exact order、Outline exact variants、reflection cubemap の PMREM / HDR / face rotation、UV4-7 / UDIM vertex discard。

## Feature Order

### 1. Main Color / Alpha / Cull / Render Queue

Goal: main texture と base color が正しく、Opaque / Cutout / Transparent の基本が破綻しない状態。

Reference:
- `lil_common_frag_alpha.hlsl`
- `lil_common_frag.hlsl` main texture and premultiply sections

Current status:
- Unity UV は exporter で glTF convention に変換済み。
- Ordinary lilToon Opaque は texture alpha だけで Mask に昇格しない。
- Transparent は lilToon と同じ premultiply + premultiplied blend path へ寄せ始めている。

### 2. Main Shadow

Goal: `_UseShadow`, `_ShadowColor`, `_ShadowBorder`, `_ShadowBlur`, `_ShadowStrength`, shade texture の基本を `UnaLilToonLikeMaterial` に入れる。

Reference:
- `lil_common_frag.hlsl` Shadow block

Notes:
- lilToon は MToon の `shadingShift/shadingToony` と同じ意味ではない。
- lilToon-like v2 では `_ShadowBorder` / `_ShadowBlur` を正本として保持し、MToon 入力は後段でこの表現へ変換する。
- `_Shadow2nd*` / `_Shadow3rd*` は後段。まず 1st shadow を安定させる。

### 3. Normal Map

Goal: normal texture scale と tangent-space normal を安定させ、shadow / rim / matcap の入力を Unity に近づける。

Reference:
- `lil_common_frag.hlsl` Normal blocks
- `lil_common_vert.hlsl` tangent / matcap UV inputs

Notes:
- Normal がずれると MatCap / Rim / Reflection の比較がすべて曖昧になるため、Main Shadow の次に独立確認する。

### 4. MatCap

Goal: `_UseMatCap`, `_MatCapTex`, `_MatCapColor`, `_MatCapMainStrength`, `_MatCapBlend`, `_MatCapBlendMode`, `_MatCapEnableLighting` の 1st MatCap を実装する。

Reference:
- `lil_common_frag.hlsl` `lilGetMatCap`

Notes:
- 現状の UNA は MatCap / Reflection 加算が強く、衣装が銀色に寄りやすい。
- `_MatCapMainStrength = 0` の material は texture があっても寄与しない。
- 2nd MatCap は後段。

### 5. Reflection / Specular

Goal: `_UseReflection`, `_Smoothness`, `_Metallic`, `_Reflectance`, `_ApplySpecular`, `_ApplyReflection`, `_ReflectionBlendMode` の基本を実装する。

Reference:
- `lil_common_frag.hlsl` `lilReflection`

Notes:
- noble13 の pants / sleeves はこの差分が目立つ。
- Cubemap / environment reflection は source preserving true cubemap を正本にする。source PNG は PNG、source EXR は EXR のまま `.unavatar` に保持し、renderer upload / sampling boundary で cube texture として扱う。2D approximation は compatibility fallback であり、lilToon-compatible high-capability path の目標ではない。

### 6. Rim / Rim Shade

Goal: `_UseRim`, `_RimColor`, `_RimMainStrength`, `_RimBorder`, `_RimBlur`, `_RimFresnelPower`, `_RimBlendMode` を実装する。

Reference:
- `lil_common_frag.hlsl` `lilGetRim`
- `lil_common_frag.hlsl` `lilGetRimShade`

Notes:
- v1 の global Rim Override とは分離する。Authored は material ごと、Override は明示的な viewer effect として扱う。

### 7. Outline

Goal: lilToon outline を material feature として再設計する。

Reference:
- lilToon outline pass / outline properties

Notes:
- 現在は比較を乱すため OFF 基準で検証する。
- v1 の outline override は lilToon-like material feature とは別扱いにする。

## Near-Term Target

旧目標の `Main Shadow` までの安定化は完了扱い。以後は目視 tuning より、本家で可能だが UNA で未実装または近似の機能を優先する。

推奨順は AudioLink / Emission integration、Shadow LUT / receive attenuation、Outline exact variants、reflection cubemap PMREM / HDR / face rotation、IDMask / UDIM の残り。`Mat_Stockings` のような残差は、実装差分が見つかった場合だけ本家 source と数値 trace を根拠に修正する。

## Compatibility Checklist

Status legend:

`[ ]`: not started
`[~]`: partial / approximate
`[x]`: implemented and regression-checked against sample wardrobe states
`[defer]`: intentionally deferred with reason

`[~]` の項目は必ず sub-level に `done` と `remaining` を書く。何ができていて、何が残っているかが曖昧な `[~]` は使わない。
`remaining` は `unimplemented` / `approximation` / `validation` / `portable` のどれに近いかが読める粒度で書く。

### Material Identity / Render State

- `[~]` lilToon material detection: `sourceShader`, `family`, shader variant names
  - done: Unity Exporter が `sourceShader` / `family` と raw material params を `UN_avatar_material` に保持し、Importer が lilToon family を検出する。
  - done: Importer は `Hidden/lilToonGem` を `LiltoonGem` source profile として分類する。
  - done: CLI diagnose が shader 名、enabled keywords、raw float params から `lite` / `cutout` / `transparent` / `twopass` / `outline` / `fur` / `refraction` / `gem` / `alpha_mask` を分類し、scene-level counts と material-level features を出す。
  - remaining: Unity/lilToon の active pass list と keyword dependency を直接反映した variant classifier へ強化する。
- `[~]` alpha mode: Opaque / Cutout / Transparent / Transparent ZWrite
  - done: lilToon shader name、renderQueue、`_ZWrite` から Opaque / Mask / Blend / Transparent ZWrite の基本を推定する。
  - done: FORWARD_BACK は本家と同じく `TwoPassTransparent` の shader だけで描き、`_PreCull` / `_PreCutoff` / `_PreZWrite` / `_PreZTest` に従う。FORWARD の奥行きは `_ZWrite` / `_ZTest` に従い、`_PreZWrite` とは独立に決める。
  - done: lilToon Transparent color pass でも本家同様に `clip(alpha - _Cutoff)` を適用する。
  - remaining: `_TransparentMode`、refraction/fur variants、`_PreColor` / `_PreColorMask` / `_PreSrcBlend` などの prepass state を本家仕様に沿って分類する。
- `[~]` blend state: lilToon premultiply path for transparent materials
	- done: Transparent 系は shader-side premultiply + premultiplied blend path へ寄せ始めている。
	- done: `_SrcBlend` / `_DstBlend` / `_BlendOp` / `_SrcBlendAlpha` / `_DstBlendAlpha` / `_BlendOpAlpha` / `_SrcBlendAlphaFA` / `_DstBlendAlphaFA` / `_BlendOpAlphaFA` / `_AlphaBoostFA` を lilToon-like material に保持する。`_AlphaBoostFA` は forward-add 系の値なので、通常 transparent color pass の alpha には掛けない。
	- done: lilToon-like material の RGB blend が `_SrcBlend = One` / `_DstBlend = One` / `_BlendOp = Add` の場合は additive toon pipeline で描く。
	- remaining: RGB / alpha / forward-add alpha blend state の組み合わせを wgpu pipeline blend state へより厳密に反映する。
- `[~]` cull mode: `_Cull`, double-sided handling
  - done: `_Cull` / double-sided state を Runtime cull mode へ反映する。
  - done: sample wardrobe の `_OutlineZTest = Less` に合わせて outline pass depth compare を Less に寄せる。
  - remaining: outline pass cull、per-material outline ZTest、transparent/fur/refraction variant 固有の cull 差分を分離する。
- `[~]` lighting / toon AA controls
  - done: `_LightMinLimit` / `_LightMaxLimit` / `_MonochromeLighting` / `_VertexLightStrength` / `_AAStrength` / `_GSAAStrength` を lilToon-like material に保持する。
  - done: `_AAStrength` を shadow / specular / rim の toon ramp blur へ反映し、light min/max と monochrome lighting を main toon direct light に反映する。
  - done: light color correction は本家 `LIL_CORRECT_LIGHTCOLOR_*` と同じく `_LightMinLimit` / `_LightMaxLimit` clamp 後に `_MonochromeLighting` を適用する。
  - remaining: vertex light、GSAA、MatCap/specular/rim 個別 lighting path の min/max 適用を本家に合わせる。
- `[~]` render queue ordering: Unity renderQueue / lilToon queue conventions
  - done: `UN_avatar_material.renderQueue` を lilToon-like material に保持し、Transparent / Transparent ZWrite の draw color path を source renderQueue 昇順で並べる。2500 以下で同順位の物は、Unity エディターの実測に合わせて 1回描き → outline → TwoPass → TwoPass + outline の順に描き、同じ種類の FORWARD_BACK を先にまとめる。
  - remaining: Opaque / Mask queue、transparent distance sorting、outline / fur / refraction subpass ordering、stencil / offset との相互作用を Unity/lilToon に合わせる。
- `[~]` stencil / color mask / offset
  - done: Unity Exporter report に non-default stencil / color mask / offset / outline color mask / outline offset を unsupported material render state として集約出力する。
  - remaining: Runtime pipeline の stencil / color mask / depth offset 対応、material sorting との相互作用を設計する。

### Texture Coordinates

- `[x]` Unity mesh UV to glTF convention conversion in Unity Exporter
- `[~]` main texture Tiling / Offset to `uvOffsetScale`
  - done: main texture property の Tiling / Offset を `uvOffsetScale` として保持し、Unity UV から glTF convention へ変換する。
  - remaining: main texture 以外の各 slot ごとの `_ST`、UV mode、UV set selection を保持する。
- `[~]` `KHR_texture_transform` for glTF fallback material
  - done: glTF fallback の baseColorTexture に `KHR_texture_transform` を出す。
  - remaining: baseColor 以外の textureInfo transform と `.unavatar` extension asset 参照時の transform 表現を揃える。
- `[~]` per-texture UV set selection / UV mode
  - done: Unity Exporter が既知 texture slot ごとの non-identity Tiling / Offset を `textureUvOffsetScales`、`*_UVMode` を `textureUvModeFactors` として保存し、Importer が `UnaLilToonLikeMaterial` へ保持する。
  - done: renderer は normal map sampling で `_BumpMap` / `_NormalMap` / `_BumpTex` の slot 別 Tiling / Offset を使う。
  - done: renderer は `_ShadowStrengthMask` / `_MatCapBlendMask` / `_AlphaMask` の slot 別 Tiling / Offset を sampling UV に使う。
  - done: current high-capability material では `_ShadowBorderMask` / `_ShadowBlurMask` / `_MatCap2ndBlendMask` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: 最低保証 fallback では resource 上限維持のため、これらの追加 mask runtime sampling は mask packing または multi-pass 化まで抑制する。
  - done: renderer は `_ShadowColorTex` / `_ShadeTex` / `_1st_ShadeMap` / `_RimColorTex` / `_EmissionMap` / `_ReflectionColorTex` / `_SmoothnessTex` / `_MetallicGlossMap` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: renderer の他 texture sampling に slot 別 transform / UV mode / UV set selection を接続し、MatCap 系の専用 UV1 parameter と AudioLink / UDIM 系を分離する。
- `[~]` lilToon `_MainTex_ScrollRotate`
  - done: Unity Exporter が `_MainTex_ScrollRotate` を `uvAnimationScrollX/Y/RotationSpeedFactor` へ正規化し、Importer / Renderer が base UV animation として適用する。
  - remaining: main texture 以外の slot 別 UV mode / UV transform との組み合わせを本家へ合わせる。
- `[~]` UV animation mask
  - done: Exporter / importer / renderer が `uvAnimationMaskTextureIndex` を保持し、animated UV の mask.r として使う。
  - remaining: lilToon slot 別 mask / UV mode と scroll-rotate pivot の本家互換性を検証する。

### Main Color / Base Layer

- `[~]` `_MainTex` / `_BaseMap`
  - done: main texture slot を glTF baseColorTexture と lilToon-like main texture として読み込む。
  - done: field_drape の `Mat_Hair_Yellow2` で `_UseMain3rdTex = 1` が出たため、2nd / 3rd main layer の enabled / blend mode / enable lighting raw params を v2 material に保持する。
  - done: Unity Exporter が `_Main2ndTex` / `_Main3rdTex` を `main2ndTextureIndex` / `main3rdTextureIndex` として保存し、Importer が v2 material に保持する。
  - done: Importer が `_Color2nd` / `_Color3rd` と `_Main2ndTexAlphaMode` / `_Main3rdTexAlphaMode` を保持し、current high-capability renderer が `_Main2ndTex` / `_Main3rdTex` を `lilBlendColor` 互換 blend mode と alpha mode で base color へ順次合成する。
  - done: Exporter / Importer / Renderer が `_Main2ndBlendMask` / `_Main3rdBlendMask` を保持し、current high-capability renderer で layer alpha に `mask.r` を乗算する。
  - done: `_Main2ndDissolveMask` / `_Main2ndDissolveNoiseMask` / `_Main2ndDissolveNoiseMask_ScrollRotate` / `_Main2ndDissolveNoiseStrength` / `_Main2ndDissolveColor` / `_Main2ndDissolveParams` / `_Main2ndDissolvePos` と 3rd 相当を保持し、layer alpha と edge emission へ接続する。
  - done: Renderer が `_Main2ndTex_UVMode` / `_Main3rdTex_UVMode` の 0..4、`_Main2ndTex_Cull` / `_Main3rdTex_Cull`、`_Main2ndDistanceFade` / `_Main3rdDistanceFade` を layer alpha へ接続する。
  - done: `_Main2ndEnableLighting` / `_Main3rdEnableLighting` が 1 未満の layer は、本家同様に shadow 後へ unlit contribution を blend し直す。
  - done: `_Main2ndTexIsDecal` / `_Main3rdTexIsDecal` と left-only / right-only / copy / flip mirror / flip copy / angle / animated decal atlas / decal sub-param を保持し、本家 `lilCalcDecalUV` / `lilGetSubTex` 相当の decal UV と alpha mask を layer alpha へ接続する。
  - remaining: AudioLink、UV mode 4 の MatCap UV は fragment 側近似のため本家 vertex `fd.uvMat` との完全一致を検証する。
- `[~]` `_Color` / `_BaseColor`
  - done: base color factor として保持し、main texture に乗算する。
  - remaining: color space、HDR color、lilToon main color adjustment との順序を本家に合わせる。
- `[~]` `_MainTexHSVG`
  - done: Unity Exporter が `_MainTexHSVG` を `mainTexHsvgFactor` として保存し、Importer が `UnaLilToonLikeMaterial.main_color` へ保持する。Renderer は base texture RGB に hue/saturation/value/gamma 近似補正を適用する。
  - remaining: 本家の color space、gamma 係数、main texture color adjustment の適用順を照合する。
- `[~]` gradation map
  - done: Unity Exporter が本家 lilToon の `_MainGradationTex` / `_MainGradationStrength` を `gradationMapTextureIndex` / `gradation_strength_factor` として保存し、旧 `_GradationMap` は fallback として扱う。Importer が `UnaLilToonLikeMaterial.main_color` へ保持する。
  - done: current high-capability renderer が main texture RGB に対して channel 別 1D gradation lookup を行い、`_MainGradationStrength` で補間する。
  - remaining: 本家の Linear/sRGB 変換、color adjust mask、alpha/shadow との合成順、per-slot UV mode を renderer へ接続する。最低保証 fallback は resource 上限維持のため gradation sampling を落とす。
- `[~]` 2nd / 3rd main texture layers
  - done: current high-capability renderer が color texture、color factor、blend mask、blend mode、enable lighting factor、alpha mode、layer dissolve、UV mode 0..4、layer cull、layer distance fade、decal UV/alpha mask、shadow 後の unlit layer contribution を反映する。最低保証 fallback は resource 上限維持のため layer sampling を落とす。
  - remaining: AudioLink、UV mode 4 の MatCap UV は fragment 側近似のため本家 vertex `fd.uvMat` との完全一致を検証する。

### Alpha / Masks

- `[~]` `_Cutoff`
	- done: Mask material の cutoff として保持し、fragment discard に使う。
	- remaining: alpha mask、dither、Transparent ZWrite color pass との関係を整理する。
- `[~]` Opaque texture-alpha handling: do not infer cutout from ordinary Opaque
  - done: ordinary lilToon Opaque は texture alpha だけで Mask へ昇格しない。
  - remaining: Cutout shader / explicit alpha mode / renderQueue と texture alpha の診断を compatibility report に出す。
- `[~]` `_AlphaMaskMode`
	- done: source raw params を v2 alpha mask mode として保持し、mode 1/2/3/4 を fragment alpha に反映する。
	- done: `_AlphaMask` texture が無い material では本家 macro と同じく alphaMask 初期値 1 相当の white fallback を使う。
	- done: lilToon の `_COLOROVERLAY_ON` / `LIL_FEATURE_ALPHAMASK` keyword が有効な material だけで alpha mask を適用する。raw `_AlphaMaskMode` が残っていても shader variant で無効な場合は無視する。
	- remaining: dither、Transparent ZWrite と Unity render queue の組み合わせを sample で検証する。
- `[~]` `_AlphaMask`
	- done: Exporter / importer / v2 material で texture reference を保持し、`mask.r * _AlphaMaskScale + _AlphaMaskValue` を alpha へ適用する。
	- done: Renderer は `_AlphaMask` の slot 別 Tiling / Offset を sampling UV に使う。
	- done: Exporter は Unity material の enabled keywords を `UN_avatar_material.enabledKeywords` として保持する。
	- remaining: UV mode / UV set、mask LOD、alpha-to-mask との関係を本家へ合わせる。
- `[~]` `_SubpassCutoff`
	- done: source raw param を lilToon-like blend state に保持する。
	- remaining: two-pass / refraction / fur variants の subpass ordering と Unity render queue の組み合わせを検証する。
- `[~]` dither / alpha-to-mask
	- done: `_AlphaToMask` を alpha mode 推定だけでなく lilToon-like blend state に保持する。
	- remaining: wgpu alpha-to-coverage / dither pattern 実装、MSAA 設定、Transparent ZWrite との相互作用を検証する。
- `[defer]` refraction alpha interactions

### Shadow

- `[~]` `_UseShadow`
  - done: `_UseShadow = 0` の material では shade color fallback を寄与させない。
  - done: lilToon source material では lilToon-like v2 shadow branch を使い、MToon shadow transition とは別式にした。
  - remaining: Unity/lilToon との比較で border/blur の係数域を調整し、影マスク・受光・2nd/3rd shadow との合成を詰める。
- `[~]` `_ShadowColor`
  - done: `_ShadowColor` / `_ShadeColor` を 1st shadow color source として保持する。
  - remaining: `shadowColorTex` alpha blend と `_ShadowColorType` LUT path を実装する。
- `[~]` `_ShadowColorTex`
	- done: Unity Exporter が `_ShadowColorTex` を `shadowColorTextureIndex` として明示保存する。Importer は `UnaLilToonLikeMaterial.shadow.color_texture_index` へ読み込み、Renderer は lilToon-like shadow color texture を MToon shade texture より優先して bind する。
	- done: Renderer は `_ShadowColorTex` / fallback shade texture slot の Tiling / Offset を sampling UV に使う。
	- done: texture 未指定時は本家の未定義 `shadowColorTex = 0` 相当として transparent black fallback を使い、1st shadow は `lerp(albedo, tex.rgb, tex.a) * _ShadowColor` で合成する。
	- done: `_Shadow2ndColorTex` / `_Shadow3rdColorTex` を exporter / importer / current high-capability renderer へ接続し、texture alpha で albedo と texture color を lerp してから authored shadow color を掛ける。最低保証 fallback は resource 上限維持のため texture sampling を落とす。
	- remaining: `_ShadowColorType == LUT` path を実装する。
- `[~]` `_ShadowStrength`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、lilToon shadow branch の shade/base mix 強度に接続した。
  - remaining: lilToon 本家の direct/indirect light 影響範囲と一致するか、Base / original / noble1 / noble13 で確認する。
- `[~]` `_ShadowBorder`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、0..1 の toon border として保持して shader に渡す。
  - remaining: lilToon 本家の `_ShadowBorder` 係数と同じ見え方になるように、NdotL 変換と範囲を検証する。
- `[~]` `_ShadowBlur`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、border 周辺の linear ramp 幅として shader に渡す。
  - remaining: 本家の blur curve / smoothstep 相当処理との差分を確認し、必要なら関数を差し替える。
- `[~]` `_ShadowBorderRange`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、1st shadow の border 下限拡張として WGSL に接続した。
  - remaining: `_ShadowBorderColor` との gradation mix と AO mask 合成後の扱いを本家 `lilGetShading` に合わせる。
- `[~]` `_ShadowMainStrength`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、lilToon-like shadow branch の `indirectCol = lerp(indirectCol, indirectCol * albedo, value)` 相当へ接続した。
  - remaining: shadow color texture / LUT / 2nd shadow との順序を本家に合わせる。
- `[~]` `_ShadowEnvStrength`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、環境光による shadow 側の albedo 回帰量として WGSL に接続した。
  - remaining: Unity の `fd.indLightColor` 相当を U.N. Avatar の lighting model として定義し、現在の ambient scalar 近似を置き換える。
- `[~]` `_ShadowBorderColor`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、shadow border の direct color gradation mix に接続した。
  - remaining: border mix の入力値と AO mask 適用順を本家 `lilGetShading` と照合する。
- `[~]` `_ShadowStrengthMask`
  - done: Unity Exporter が `_ShadowStrengthMask` を `shadowStrengthMaskTextureIndex` として保存する。Importer は `UnaLilToonLikeMaterial.shadow.strength_mask_texture_index` へ読み込み、Renderer は 1st shadow strength に mask.r を掛ける。
  - done: Renderer は `_ShadowStrengthMask` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: UV mode / UV set、mask LOD、face SDF shadow mode、2nd/3rd channel 利用を本家に合わせる。
- `[~]` `_ShadowBorderMask`
  - done: Unity Exporter が `_ShadowBorderMask` を `shadowBorderMaskTextureIndex` として保存する。Importer は `UnaLilToonLikeMaterial.shadow.border_mask_texture_index` へ読み込む。
  - done: current high-capability material では Renderer が `_ShadowBorderMask` を runtime sampling し、shadow border 入力に mask.r を掛ける。
  - remaining: 最低保証 fallback では resource 上限維持のため runtime sampling を抑制する。UV mode / UV set、`_ShadowAOShift`、`_ShadowPostAO`、mask LOD、2nd/3rd channel 利用、本家の `lilTooningNoSaturateScale` path は継続。
- `[~]` `_ShadowBlurMask`
  - done: Unity Exporter が `_ShadowBlurMask` を `shadowBlurMaskTextureIndex` として保存する。Importer は `UnaLilToonLikeMaterial.shadow.blur_mask_texture_index` へ読み込む。
  - done: current high-capability material では Renderer が `_ShadowBlurMask` を runtime sampling し、shadow blur 入力に mask.r を掛ける。
  - remaining: 最低保証 fallback では resource 上限維持のため runtime sampling を抑制する。UV mode / UV set、mask LOD、2nd/3rd channel 利用、本家の `aastrencth` と blur scale の対応を検証する。
- `[~]` `_ShadowReceive`
  - done: source raw params を v2 shadow parameter として保持する。
  - remaining: Unity/lilToon の shadow attenuation 相当入力を UNAvatar lighting に追加して、`lns *= lerp(1.0, calculatedShadow, _ShadowReceive)` へ接続する。
- `[~]` `_ShadowNormalStrength`
  - done: source raw params を保持し、1st shadow の `NdotL` に使う normal を geometry normal と normal-mapped normal の補間に接続する。
  - remaining: 2nd/3rd shadow normal strength、backface behavior、normal map scale との順序を本家へ合わせる。
- `[~]` 2nd / 3rd shadow layers
  - done: 2nd / 3rd shadow color、border、blur、normal strength の raw params を保持し、1st shadow branch へ近似接続した。
  - done: shadow color texture 無し path では本家 `lerp(albedo, tex, tex.a) * _Shadow2ndColor.rgb` 相当として albedo を shadow color に乗算する。
  - remaining: 本家 `lilGetShading` の layer ordering、mask texture、feature gate、3rd shadow color alpha semantics を Unity reference で検証する。
- `[~]` `_Shadow2ndColor`
  - done: source raw color params を保持し、alpha を strength として 1st shadow の indirect color を `albedo * _Shadow2ndColor.rgb` へ寄せる近似へ接続した。
  - remaining: `_UseShadow2nd` 相当の feature gate、texture alpha blend、2nd shadow color texture、3rd shadow との本家合成順を検証する。
- `[~]` `_Shadow2ndBorder`
  - done: source raw params を保持し、2nd shadow toon threshold へ接続した。
  - remaining: 本家 `lilGetShading` の 1st / 2nd threshold 関係と mask 合成を照合する。
- `[~]` `_Shadow2ndBlur`
  - done: source raw params を保持し、2nd shadow toon blur へ接続した。
  - remaining: mask、anti-alias strength、3rd shadow との関係を本家へ合わせる。
- `[~]` `_Shadow2ndNormalStrength`
  - done: source raw params を保持し、2nd shadow NdotL 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - remaining: 2nd normal map、backface behavior、normal map scale との順序を本家へ合わせる。
- `[~]` `_Shadow2ndReceive`
  - done: source raw params を保持する。
  - remaining: Unity/lilToon の shadow attenuation 相当入力を UNAvatar lighting に追加して 2nd shadow receive へ接続する。
- `[~]` `_Shadow3rdColor`
  - done: source raw color params を保持し、alpha を strength として 2nd shadow 後の indirect color を `albedo * _Shadow3rdColor.rgb` へ寄せる近似へ接続した。
  - remaining: `_UseShadow3rd` 相当の feature gate、texture alpha blend、2nd shadow との順序を本家へ合わせる。
- `[~]` `_Shadow3rdBorder`
  - done: source raw params を保持し、3rd shadow toon threshold へ接続した。
  - remaining: 本家 `lilGetShading` の 2nd / 3rd threshold 関係と mask 合成を照合する。
- `[~]` `_Shadow3rdBlur`
  - done: source raw params を保持し、3rd shadow toon blur へ接続した。
  - remaining: mask、anti-alias strength、3rd shadow color alpha の扱いを本家へ合わせる。
- `[~]` `_Shadow3rdNormalStrength`
  - done: source raw params を保持し、3rd shadow NdotL 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - remaining: 2nd normal map、backface behavior、normal map scale との順序を本家へ合わせる。
- `[~]` `_Shadow3rdReceive`
  - done: source raw params を保持する。
  - remaining: Unity/lilToon の shadow attenuation 相当入力を UNAvatar lighting に追加して 3rd shadow receive へ接続する。
- `[defer]` shadow AO masks: after base shadow model is stable

### Normal / Geometry Basis

- `[~]` normal texture slot
  - done: glTF normalTexture / lilToon-like normal slot として読み込み、1st normal map の slot 別 Tiling / Offset を renderer に接続した。
  - done: current high-capability renderer が lilToon-like 2nd normal map を `_Bump2ndMap` 系 slot transform と `_BumpScale2nd` / `_NormalScale2nd` で 1st normal に合成する。
  - done: `_Bump2ndMap_UVMode` の 0..3 を renderer に接続し、選択した UV に `_Bump2ndMap_ST` を適用する。
  - done: `_Bump2ndScaleMask` を保持し、本家同様に `fd.uvMain` で sampling して `_BumpScale2nd` へ乗算する。
  - remaining: 1st normal map の green channel convention と Unity/lilToon tangent-space parity を検証する。
- `[~]` normal scale
  - done: normalTexture scale を shader uniform に渡す。
  - remaining: Unity/lilToon tangent-space parity、green channel convention、backface normal behavior を検証する。
- `[~]` tangent-space parity validation against Unity
  - done: glTF TANGENT を `.unavatar` mesh buffer へ保持し、wgpu vertex layout / WGSL normal map TBN へ接続した。tangent 欠落 mesh は CPU 側で position / uv / normal から tangent を生成し、shader は常に tangent TBN を使う。
  - remaining: Unity/lilToon reference との green channel convention、bitangent sign、backface normal behavior を画像比較で検証する。
- `[~]` 2nd normal map
  - done: Unity Exporter / glTF `UN_avatar_material.mtoon` の `normal2ndTextureIndex` / `normal2ndScaleFactor` を保持し、import 後は `UnaLilToonLikeMaterial.normal` に入れる。texture pipeline では normal map role として扱う。
  - done: current high-capability WGSL が 1st normal と 2nd normal を本家 `lilBlendNormal` 相当の `xy` 加算 / `z` 乗算で合成する。最低保証 fallback は resource 上限維持のため 2nd normal sampling を落とす。
  - done: `_Bump2ndMap_UVMode` の 0..3 を renderer に接続する。
  - done: `_Bump2ndScaleMask` を renderer に接続する。
  - remaining: green channel convention を lilToon 本家へ合わせる。
- `[~]` anisotropy normal interactions
  - done: `_UseAnisotropy` / `_Anisotropy*` 係数と tangent / scale mask / shift noise mask texture reference を `UnaLilToonLikeMaterial.reflection` に保持する。
  - done: current high-capability WGSL が anisotropy tangent / scale mask / shift noise mask を bind し、anisotropy normal を MatCap / 2nd MatCap / Reflection / specular normal へ反映する。最低保証 fallback は resource 上限維持のため anisotropy sampling を落とす。
  - done: anisotropy normal は本家 `lilGetAnisotropyNormalWS` と同じく正の anisotropy で bitangent を選び、view direction に対して ortho-normalize した方向へ補間する。
  - done: anisotropy specular は本家 `lilCalcSpecular` の tangent/bitangent roughness と 1st/2nd anisotropic GGX 形状へ合わせ、anisotropy 有効時の `_SpecularToon` は specularTerm 後段で toon 化する。
  - remaining: normal strength との厳密な合成順、green channel convention を検証する。

### MatCap

- `[~]` `_UseMatCap`
  - done: `_UseMatCap = 0` の場合は source color fallback から MatCap 寄与を落とす。
  - done: lilToon source material では `_UseMatCap = 0` を `matcapBlend = 0` として runtime に渡す。
  - done: MatCap 描画 path は `_UseShadow` に依存せず `_UseMatCap * _MatCapBlend` で選択する。
  - remaining: texture slot があるが `_UseMatCap = 0` の material を sample wardrobe で確認し、material feature flag として明示分離する。
- `[~]` `_MatCapTex`
  - done: 1st MatCap texture index / source asset ref を読み込む。
  - done: `_MatCapPerspective` / `_MatCapZRotCancel` / `_MatCapVRParallaxStrength` を v2 material に保持し、Perspective は MatCap UV の view direction selection へ接続する。
  - remaining: VR parallax、camera roll を含む Z rotation cancel false path、UV1 blend を本家仕様へ近づける。
- `[~]` `_MatCapColor`
  - done: `_MatCapColor` を strength と混ぜずに material color として保持する。
  - done: `_MatCapColor.a` を 1st MatCap blend weight に接続する。
  - remaining: HDR color と `_MatCapColorTex` 相当の拡張が必要か確認する。
- `[~]` `_MatCapMainStrength`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、MatCap color を albedo に寄せる blend 量として WGSL に接続した。
  - remaining: lilToon 本家の lighting/shadow 合成後の albedo 参照位置と一致するか確認する。
- `[~]` `_MatCapBlend`
	- done: glTF `UN_avatar` extras / Unity property から読み取り、1st MatCap の final blend weight として WGSL に接続した。
	- done: `_MatCapApplyTransparency` を保持し、本家 `LIL_RENDER == 2 && !LIL_REFRACTION` と同じく transparent non-refraction material の 1st MatCap blend weight へだけ fragment alpha を反映する。
	- remaining: blend mask / transparency / shadowmix の本家合成順を検証する。
- `[~]` `_MatCapBlendMode`
  - done: Normal / Add / Screen / Multiply の 0..3 を読み取り、lilToon `lilBlendColor` 相当の WGSL branch に接続した。
  - remaining: mode default と unknown value の扱いを本家 material default と照合する。
- `[~]` `_MatCapEnableLighting`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、MatCap color と directional light color の mix 量として WGSL に接続した。
  - remaining: Unity の forward base light color / shadowmix との対応を確認し、必要なら環境光側も含める。
- `[~]` `_MatCapNormalStrength`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、MatCap UV 計算用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - done: `_MatCapCustomNormal` / `_MatCapBumpMap` / `_MatCapBumpScale` を保持し、custom normal 有効時は本家同様 `_MatCapBumpMap` を `_ST` 付き `fd.uvMain` で sample して MatCap UV 計算用 normal に使う。最低保証 fallback は resource 上限維持のため neutral normal に落とす。
  - remaining: lilToon の `fd.matcapN` と完全一致する view-space 入力、VR parallax、backface behavior を検証する。
- `[~]` `_MatCapShadowMask`
  - done: glTF `UN_avatar` extras / Unity property から読み取り、MatCap blend weight を current shadowmix approximation (`shading`) で抑制する係数へ接続した。
  - remaining: lilToon の `fd.shadowmix`、MatCap mask texture、2nd MatCap との合成順を本家へ合わせる。
- `[~]` `_MatCapLod`
  - done: source raw params を保持し、1st MatCap texture sample の explicit LOD に接続した。
  - remaining: mip availability、texture compression 後の LOD、2nd MatCap LOD との扱いを本家へ合わせる。
- `[~]` `_MatCapBlendMask`
	- done: Exporter / importer / v2 material で texture reference を保持し、MatCap blend factor に mask.r を掛ける。
	- done: Renderer は `_MatCapBlendMask` の slot 別 Tiling / Offset を sampling UV に使う。
	- remaining: VR parallax、2nd MatCap との合成順を本家へ合わせる。mask UV は本家同様 `fd.uvMain` 固定。
- `[~]` `_MatCapBackfaceMask`
	- done: source raw params を保持し、backface の 1st MatCap blend weight に掛ける。
	- remaining: transparent / outline / cull mode との本家条件を照合する。
- `[~]` 2nd MatCap
  - done: `_UseMatCap2nd`、`_MatCap2ndTex`、`_MatCap2ndColor`、`_MatCap2ndMainStrength`、`_MatCap2ndBlend`、`_MatCap2ndBlendMode`、`_MatCap2ndEnableLighting`、`_MatCap2ndShadowMask`、`_MatCap2ndApplyTransparency`、`_MatCap2ndNormalStrength`、`_MatCap2ndCustomNormal`、`_MatCap2ndBumpMap`、`_MatCap2ndBumpScale`、`_MatCap2ndLod`、`_MatCap2ndBackfaceMask`、`_MatCap2ndBlendMask`、`_MatCap2ndPerspective` / `_MatCap2ndZRotCancel` / `_MatCap2ndVRParallaxStrength` を source params として保持する。
  - done: current high-capability material では `_MatCap2ndTex` / `_MatCap2ndBlendMask` / `_MatCap2ndBumpMap` を runtime sampling し、2nd MatCap contribution を合成する。
  - remaining: 最低保証 fallback では resource 上限維持のため runtime contribution を抑制する。VR parallax、camera roll を含む Z rotation cancel false path、1st MatCap との本家合成順を詰める。mask UV は本家同様 `fd.uvMain` 固定。

### Reflection / Specular

- `[~]` `_UseReflection`
  - done: source raw params と reflection texture asset ref を保持し、lilToon-like shader branch の specular / reflection 有効判定へ接続した。
  - done: lilToon source material flag を renderer uniform に保持し、reflection path は `_UseShadow` に依存せず `_UseReflection` で選択する。
  - remaining: Unity の environment reflection と forward add 条件を本家に合わせる。roughness mip と effect normal strength は実装済みだが、Unity reference との追加検証は継続。
- `[~]` `_Smoothness`
  - done: source raw params を保持し、lilToon-like specular power と reflection の perceptual roughness / surface reduction へ接続した。
  - done: smoothness / anisotropy 由来の perceptual roughness は本家 `lilReflection` と同じく 0..1 saturate 相当にし、GGX specular の `max(fd.roughness, 0.002)` だけを specular 計算側に残す。
  - remaining: roughness mip selection として本家 `lilReflection` に合わせる。
- `[~]` `_SmoothnessTex`
  - done: Exporter / importer / v2 material で texture reference を保持し、smoothness factor に mask.r を掛ける。
  - done: Renderer は `_SmoothnessTex` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: texture UV mode / UV set、GSAA、roughness mip selection との順序を本家へ合わせる。
- `[~]` `_Metallic`
  - done: source raw params を保持し、specular color の `lerp(_Reflectance, albedo, metallic)` 相当へ接続した。
  - done: 本家 `lilReflection` と同じく metallic 分だけ `fd.col.rgb` を減らし、specular color は `lerp(_Reflectance, fd.albedo, metallic)` として扱う。
  - remaining: MatCap / Rim / environment reflection との正確な ordering を本家へ合わせる。
- `[~]` `_MetallicGlossMap`
  - done: Exporter / importer / v2 material で texture reference を保持し、metallic factor に mask.r を掛ける。
  - done: Renderer は `_MetallicGlossMap` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: texture UV mode / UV set、environment reflection との順序を本家へ合わせる。
- `[~]` `_Reflectance`
  - done: source raw params を保持し、specular color と reflection Fresnel lerp の specular term へ接続した。
  - remaining: color space と dielectric specular の本家係数へ合わせる。
- `[~]` `_ApplySpecular`
	- done: source raw params を保持し、lilToon-like specular blend weight の gate として接続した。specular term 本体には二重乗算しない。
	- remaining: shadowmix / attenuation との合成順を本家に合わせる。
- `[~]` `_ApplySpecularFA`
	- done: source raw params を forward-add specular gate として保持する。
	- remaining: forward-add lighting path、shadowmix / attenuation との合成順を本家に合わせる。
- `[~]` `_SpecularToon`
  - done: v2 reflection parameter として保持し、enabled 時は specular highlight を toon scale path へ分岐する。
  - done: current high-capability renderer の anisotropy path では本家 `lilCalcSpecular` と同じく GGX anisotropic specularTerm を作ってから toon scale を適用する。
  - remaining: forward-add attenuation と合わせた本家 `lilCalcSpecular` 互換へ近づける。effect normal strength は本家同様、通常 specular では raw lerp length を保持する。
- `[~]` `_SpecularBorder`
	- done: v2 reflection parameter として保持し、toon specular border に接続する。
	- remaining: roughness 変換を含めて本家係数域を検証する。
- `[~]` `_SpecularBlur`
	- done: v2 reflection parameter として保持し、`_AAStrength` を掛けた toon specular blur に接続する。
	- remaining: 本家の `lilTooningScale` 係数域と一致するか検証する。
- `[~]` `_SpecularNormalStrength`
  - done: source raw params を保持し、specular highlight 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - done: 通常 specular path は本家 `lilCalcSpecular` 呼び出しと同じく、effect normal strength の raw lerp を再正規化しない。
  - remaining: lilToon の `fd.N` と完全一致する tangent / view-space 入力、GSAA、backface behavior を検証する。
- `[~]` `_ReflectionNormalStrength`
  - done: source raw params を保持し、environment reflection lookup 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - done: reflection lookup 用 normal は本家 `lilReflection` 呼び出しと同じく、effect normal strength の raw lerp を再正規化しない。
  - done: authored cube source upload では roughness blur 付き RGBA16F mip chain を生成し、roughness LOD sampling が mip 0 固定にならないようにした。
  - done: environment reflection の lookup direction は reflection normal を使うが、Fresnel の `nv` は本家 `fd.nv` と同じく base normal / view dot を使う。
  - remaining: lilToon の `fd.reflectionN`、seam-aware PMREM convolution、true cubemap face rotation、backface behavior と合わせて検証する。
- `[~]` `_ApplyReflection`
  - done: source raw params を保持し、reflection texture / environment approximation の blend weight gate として接続した。reflection term 本体には二重乗算しない。
  - done: `textureShape=TextureCube` source のうち latlong / sphere-map と判断できるものを runtime upload boundary で cube texture に展開し、WGSL は `texture_cube` sampling を使う。
  - done: horizontal / vertical strip と horizontal / vertical cross の基本配置を runtime upload boundary で cube texture に展開する。
  - done: cube upload 時に roughness blur 付き RGBA16F mip chain を生成し、roughness LOD を使える texture にした。
  - remaining: seam-aware PMREM convolution、Unity face rotation の完全一致、six separate face asset、diagnostics 表示を詰める。
- `[~]` `_ReflectionColor`
  - done: source raw color params と `_ReflectionColorTex` reference を保持し、specular/reflection color と alpha strength に接続した。
  - done: Renderer は `_ReflectionColorTex` の slot 別 Tiling / Offset を sampling UV に使う。
  - done: `_ReflectionApplyTransparency` を保持し、本家 `LIL_RENDER == 2 && !LIL_REFRACTION` と同じく transparent non-refraction material の specular/reflection alpha strength へだけ fragment alpha を反映する。
  - remaining: color space handling、HDR range を本家に合わせる。
- `[~]` `_ReflectionCubeTex` source asset import
  - done: EXR / HDR など glTF core image で扱えない reflection source asset を `UN_avatar.textureAssets` から image index へ解決する。
  - done: glTF core image 側の PNG/JPEG TextureCube と、`UN_avatar.textureAssets` 側の EXR/HDR TextureCube の両方で `textureShape` metadata を保持する。
  - done: lilToon-like material では `_ReflectionCubeOverride` 有効時だけ authored cube asset を使う。override 無効または cube 無しの場合は黒 fallback とし、Unity reflection probe 未実装を白環境で代用して革/布を白化させない。
  - done: `sourceLayout` / `unityGenerateCubemap` を metadata として保持し、renderer で latlong / sphere-map source を cube texture view / `texture_cube` sampling に接続した。source binary は再エンコードしない。
  - done: renderer で horizontal / vertical strip と horizontal / vertical cross source を cube texture view / `texture_cube` sampling に接続した。
  - remaining: Unity cubemap layout enum と face rotation の網羅、six-face source の展開、unsupported layout の warning/report を整える。
- `[~]` `_ReflectionCubeEnableLighting`
  - done: source raw params を保持し、environment reflection approximation に main light color mix として接続した。
  - remaining: Unity/lilToon の `fd.lightColor`、cubemap HDR decode、PMREM / roughness mip、forward-add 条件との一致を検証する。
- `[~]` `_ReflectionCubeColor`
  - done: source raw color params を保持し、`_ReflectionCubeOverride` 有効時の authored cube tint として environment reflection approximation へ接続した。
  - remaining: `_ReflectionColor` / `_ReflectionColorTex` / cubemap HDR decode との本家合成順を検証する。
- `[~]` `_ReflectionCubeOverride`
  - done: source raw params を v2 reflection parameter として保持し、override 有効時だけ `_ReflectionCubeColor` を reflection approximation へ掛ける。
  - remaining: authored cubemap と将来の reflection probe fallback を、`.unavatar` source metadata と renderer environment pipeline に分離して実装する。
- `[~]` `_ReflectionBlendMode`
  - done: source raw params を保持し、`lilBlendColor` 互換の Normal/Add/Screen/Multiply に接続した。
  - remaining: reflection color texture と environment reflection の本家合成順に合わせる。
- `[~]` environment reflection source policy
  - done: `.unavatar` は reflection source binary を format-preserving に保持する。PNG/JPEG は glTF core image、EXR/HDR 等は `UN_avatar.textureAssets` を使い、`textureShape` で cube source を示す。
  - done: current high-capability renderer の reflection binding を cube texture にし、latlong / sphere-map / strip / cross source を runtime で cube faces に展開する。
  - done: authored cube source upload で roughness blur 付き RGBA16F mip chain を生成する。
  - remaining: seam-aware PMREM convolution を追加し、unsupported cube layout や 2D fallback を diagnostics に記録する。
- `[~]` lilToon Gem: environment reflection
  - done: `Hidden/lilToonGem` を source profile として保持し、`_GemEnvColor` / `_GemEnvContrast` / `_RefractionFresnelPower` を import する。
  - done: `_RefractionStrength` / `_GemChromaticAberration` / `_GemParticleLoop` / `_GemParticleColor` / `_GemVRParallaxStrength` を Gem source params として保持する。
  - done: Gem material は `_UseReflection = 0` でも `lil_pass_forward_gem.hlsl` と同じく environment reflection を Fresnel で加算する。
  - done: environment reflection 側は backface の RGB 別 sampling / base color multiplication / Gem particle を conservative approximation として反映する。
  - done: `_lilBackgroundTexture` 相当として opaque/outline 後のscreen-grab textureを透明/Gem passへ渡し、`_RefractionStrength` / `_RefractionFresnelPower` / `_GemChromaticAberration` による背景屈折近似を反映する。
  - done: 背景屈折offsetは `view_proj` で world normal endpoint を投影する view-space normal offset approximation に寄せ、`_GemVRParallaxStrength` を Gem view direction selection に反映する。
  - done: Gem environment reflection は smoothness 由来の roughness LOD で `textureSampleLevel` する。authored cube source は runtime upload で roughness blur 付き RGBA16F mip chain を持つ。
  - done: field_drape の懐中時計で、ガラス面の白い反射が出る最低限の改善を確認した。
  - remaining: lilToon 本家と同じ true cubemap / PMREM policy、HDR cubemap decode、VR stereo差分を実装する。

### Rim / Rim Shade / Backlight

- `[~]` `_UseRim`
  - done: `UnaLilToonLikeMaterial.rim.enabled_factor` として保持し、lilToon-like shader branch の rim contribution gate へ接続した。
  - remaining: backface mask、VR parallax、directional rim、shadow mask、transparent application を本家 `lilGetRim` に合わせる。
- `[~]` `_RimColor`
  - done: `_RimColor` を alpha 付きの v2 rim color として保持し、shader で rim 色に使用する。legacy MToon fallback への強度乗算とは分離済み。
  - remaining: color space、`_RimIndirColor`、RimShade との合成順を本家に合わせる。
- `[~]` `_RimColorTex`
  - done: Unity Exporter が `_RimColorTex` を `rimMultiplyTextureIndex` として保存し、Importer は `UnaLilToonLikeMaterial.rim.texture_index` へ読み込む。Renderer は lilToon-like rim texture を legacy MToon rim texture より優先して bind する。
  - done: Renderer は `_RimColorTex` の slot 別 Tiling / Offset を sampling UV に使う。
  - remaining: alpha semantics、directional rim / indirect rim での共用順を本家に合わせる。
- `[~]` `_RimMainStrength`
  - done: v2 rim parameter として保持し、shader で `lerp(rimColor, rimColor * albedo, value)` 相当へ接続した。
  - done: `_RimApplyTransparency` を保持し、本家 `LIL_RENDER == 2 && !LIL_REFRACTION` と同じく transparent non-refraction material の direct / indirect rim contribution へだけ fragment alpha を反映する。
  - remaining: texture alpha、indirect rim、RimShade との順序を照合する。
- `[~]` `_RimBorder`
  - done: v2 rim parameter として保持し、rim factor の toon border へ接続した。
  - remaining: anti-alias strength と本家 `lilTooningScale` 係数を一致させる。
- `[~]` `_RimBlur`
  - done: v2 rim parameter として保持し、rim factor の toon blur へ接続した。
  - remaining: anti-alias strength と本家 blur curve を一致させる。
- `[~]` `_RimFresnelPower`
  - done: v2 rim parameter として保持し、`pow(1 - abs(N dot V), power)` へ接続した。
  - remaining: VR parallax 時の view vector を実装する。
- `[~]` `_RimNormalStrength`
  - done: source raw params を保持し、rim Fresnel 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - remaining: lilToon の `fd.rimN`、2nd normal map、backface behavior と合わせて検証する。
- `[~]` `_RimBackfaceMask`
  - done: source raw params を保持し、backface fragment の rim contribution gate へ接続した。
  - remaining: cull mode / outline pass / transparent backface の本家条件と照合する。
- `[~]` `_RimEnableLighting`
  - done: v2 rim parameter として保持し、rim color と main light color の mix に接続した。
  - remaining: forward add branch と blend mode 3 以上の本家条件を反映する。
- `[~]` `_RimDirStrength`
  - done: source raw params を保持し、directional rim と indirect rim の strength として接続した。
  - remaining: 本家 directional rim の view-space/light-space 入力と `_RimDirRange` の係数域を検証する。
- `[~]` `_RimDirRange`
  - done: source raw params を保持し、directional rim factor の power 近似へ接続した。
  - remaining: lilToon の directional rim range と同じ見え方になるよう係数変換を調整する。
- `[~]` `_RimIndirColor`
  - done: source raw color params を保持し、indirect rim color contribution へ接続した。
  - remaining: `_RimIndirRange`、lighting、RimShade との本家合成順を検証する。
- `[~]` `_RimIndirRange`
  - done: source raw params を保持し、本家 `lnIndir = saturate((1-lnRaw+range)/(1+range))` 相当の indirect rim range へ接続した。
  - remaining: 本家の indirect rim range 係数域と alpha semantics を照合する。
- `[~]` `_RimIndirBorder`
	- done: source raw params を保持し、indirect rim toon border へ接続した。
	- remaining: blur の係数域を本家へ合わせる。
- `[~]` `_RimIndirBlur`
	- done: source raw params を保持し、`_AAStrength` を掛けた indirect rim toon blur へ接続した。
	- remaining: border の係数域を本家へ合わせる。
- `[~]` `_RimBlendMode`
  - done: v2 rim parameter として保持し、`lilBlendColor` 互換の Normal/Add/Screen/Multiply に接続した。
  - remaining: lilToon の blend mode enum 全体、RimShade / indirect rim との合成順を実装する。
- `[~]` `_RimShadowMask`
  - done: source raw params を保持し、lilToon-like rim contribution を current shadowmix approximation (`shading`) で抑制する係数へ接続した。
  - remaining: lilToon の `fd.shadowmix`、directional / indirect rim 分離、shadow mask texture と合わせた合成順を検証する。
- `[~]` `_UseRimShade`
  - done: v2 rim shade parameter として保持し、有効時は本家 `lilGetRimShade` と同じく rim shade factor で `lit -> lit * color` へ補間する。
  - done: `_RimShadeMask` を v2 material に保持し、current high-capability renderer の RimShade 係数へ乗算する。最低保証 fallback は resource 上限維持のため mask sampling を落とす。
  - remaining: AO/lighting との順序を本家へ合わせる。effect normal strength は本家同様、RimShade factor では raw lerp length を保持する。
- `[~]` `_RimShadeColor`
  - done: source raw color params を保持し、rim shade darkening color と alpha strength に接続する。
  - remaining: HDR/color space を本家へ合わせる。
- `[~]` `_RimShadeNormalStrength`
  - done: source raw params を保持し、RimShade factor 用 normal を geometry normal と normal-mapped normal の補間へ接続した。
  - done: RimShade factor 用 normal は本家 `lilGetRimShade` 呼び出しと同じく、effect normal strength の raw lerp を再正規化しない。
  - remaining: 2nd normal map、backface behavior との順序を本家へ合わせる。
- `[~]` backlight raw params
  - done: `_UseBacklight`、`_BacklightColor`、`_BacklightMainStrength`、`_BacklightNormalStrength`、`_BacklightBorder`、`_BacklightBlur`、`_BacklightDirectivity`、`_BacklightViewStrength`、`_BacklightReceiveShadow`、`_BacklightBackfaceMask` を v2 material に保持する。
  - done: `_BacklightColorTex` を exporter / importer / current high-capability renderer へ接続した。最低保証 fallback は resource 上限維持のため white fallback。
  - done: Renderer は `_BacklightColorTex` の slot 別 Tiling / Offset を、本家 `LIL_SAMPLE_2D_ST(..., fd.uvMain)` 相当で sampling UV に使う。
  - done: field_drape の `Mat_Hair_Yellow2` / `Mat_Hair_Yellow2_Base` で `_UseBacklight = 1` が出たため、Backlight を renderer に接続する。
  - done: 単眼描画の指向性は lilToon の `fd.hl = dot(fd.headV, fd.L)` に合わせ、画素からカメラへの単位ベクトルと光方向の内積で評価する。`L - V * _BacklightViewStrength` がゼロのときは方向項をゼロとする。
  - done: 投影影のない描画では減衰を 1 とし、材質の toon shadow による Backlight の二重減衰を解消した。
  - remaining: `_BacklightReceiveShadow` は uniform まで保持する。投影影を実装する際は受影時の attenuation と `distance(fd.L, fd.origL)` を LN のトゥーン化前に適用する。

### Emission

- `[~]` `_UseEmission`
  - done: `UnaLilToonLikeMaterial.emission.enabled_factor` として保持し、lilToon-like shader branch の emission contribution gate へ接続した。
  - done: Emission path は `_UseShadow` に依存せず lilToon source material flag で選択する。
  - remaining: emission feature toggle を compatibility report に出し、2nd emission と gradation は分離する。
- `[~]` `_EmissionColor`
  - done: alpha 付きの v2 emission color として保持し、shader で emission 色と blend alpha に使用する。
  - done: `_EmissionFluorescence` を保持し、current high-capability renderer で inverse-lighting 近似として emission color に反映する。
  - remaining: HDR color handling、AudioLink、gradation との合成順を lilToon に合わせる。
- `[~]` `_EmissionMainStrength`
  - done: v2 emission parameter として保持し、shader で `lerp(emissionColor, emissionColor * albedo, value)` 相当へ接続した。
  - remaining: fluorescence、mask、gradation との順序を照合する。
- `[~]` `_EmissionMap`
  - done: glTF emissive texture / `_EmissionMap` を v2 emission texture として扱い、lilToon-like branch では white fallback 付きで bind する。
  - done: Renderer は `_EmissionMap` の slot 別 Tiling / Offset を sampling UV に使う。
  - done: current high-capability renderer が `_EmissionMap_ScrollRotate` を lilToon `lilCalcUV` 相当の scroll/rotation として emission map sampling に適用する。
  - done: `_EmissionParallaxDepth` を保持し、tangent-space view 由来の parallax offset 近似を emission map UV へ加算する。
  - done: `_EmissionMap_UVMode` の 0..4 を renderer に接続する。mode 4 は本家 `fd.uvRim = float2(fd.nvabs, fd.nvabs)` 相当の rim UV を使う。
  - remaining: AudioLink との合成順を実装する。
- `[~]` `_EmissionBlend`
  - done: v2 emission parameter として保持し、emission contribution alpha に接続した。
  - done: `_EmissionBlink` と `_EmissionBlendMask` を保持し、current high-capability renderer の emission blend 係数へ反映する。`_EmissionBlendMask_ScrollRotate` も mask sampling に適用する。
  - done: 本家 `LIL_RENDER == 2 && !LIL_REFRACTION` と同じく transparent non-refraction material では `emissionBlend *= fd.col.a` 相当として、1st / 2nd emission blend に fragment alpha を掛ける。
  - remaining: AudioLink と合わせた最終係数を本家に合わせる。最低保証 fallback は resource 上限維持のため `_EmissionBlendMask` sampling を落とす。
- `[~]` `_EmissionBlendMode`
  - done: v2 emission parameter として保持し、`lilBlendColor` 互換の Normal/Add/Screen/Multiply に接続した。
  - remaining: lilToon の blend mode enum 全体と 2nd emission との合成順を実装する。
- `[~]` emission gradation
  - done: `_EmissionUseGrad` / `_EmissionGradTex` / `_EmissionGradSpeed` を 1st emission gradation state として保持する。
  - done: current high-capability renderer が `_EmissionGradTex` を 1D gradation texture 相当として `x = _EmissionGradSpeed * time` / `y = 0.5` で sampling し、1st emission color に乗算する。
  - remaining: HDR emission color / AudioLink との合成順を renderer へ接続する。最低保証 fallback は resource 上限維持のため gradation sampling を落とす。
- `[~]` 2nd emission
  - done: Exporter / Importer が `_UseEmission2nd`、`_Emission2ndColor`、`_Emission2ndMap`、`_Emission2ndBlendMask`、`_Emission2ndGradTex`、`_Emission2ndBlend`、`_Emission2ndBlendMode`、`_Emission2ndMainStrength`、`_Emission2ndUseGrad`、`_Emission2ndGradSpeed` を v2 emission state として保持する。
  - done: current high-capability renderer が 2nd emission map / blend mask / gradation を sampling し、main strength と `lilBlendColor` 互換 blend mode で lit color へ合成する。
  - done: `_Emission2ndBlink` / `_Emission2ndFluorescence` / `_Emission2ndMap_ScrollRotate` / `_Emission2ndBlendMask_ScrollRotate` を保持し、current high-capability renderer の 2nd emission sampling と blend 係数へ反映する。
  - done: `_Emission2ndParallaxDepth` を保持し、tangent-space view 由来の parallax offset 近似を 2nd emission map UV へ加算する。
  - done: `_Emission2ndMap_UVMode` の 0..4 を renderer に接続する。mode 4 は本家 `fd.uvRim = float2(fd.nvabs, fd.nvabs)` 相当の rim UV を使う。
  - remaining: AudioLink、transparent application を本家順序へ合わせる。最低保証 fallback は resource 上限維持のため 2nd emission sampling を落とす。

### Outline

- `[~]` `_UseOutline` / outline width extraction
  - done: `_UseOutline` を v2 outline toggle として保持し、lilToon-like branch の authored outline pass を gate する。
  - remaining: outline pass variant、outline cull、transparent outline の扱いを material feature として再設計する。
- `[~]` `_OutlineWidth`
  - done: lilToon outline width を meters へ正規化して保持し、v2 authored outline width に接続する。
  - remaining: screen/world mode、camera distance scaling を本家の単位系に合わせる。
- `[~]` `_OutlineColor`
  - done: outline color factor として保持し、v2 authored outline color に接続する。
  - done: `_OutlineTex` の color / alpha を outline color に乗算する。Gem screen-grab 追加後は outline pass 専用 material layout に分離し、main toon / Gem pass の sampled resource budget を消費しない。
  - remaining: alpha discard、lighting mix との合成を本家に合わせる。
- `[~]` `_OutlineLitColor`
  - done: source raw color params を保持し、alpha がある場合は outline NdotL / `_OutlineLitScale` / `_OutlineLitOffset` による lit outline color への補間へ接続した。
  - remaining: view-space outline NdotL、`_OutlineLitShadowReceive` の shadow attenuation、`_OutlineLitApplyTex` の texture source を本家へ合わせる。
- `[~]` `_OutlineTex`
  - done: Exporter / importer / v2 material で texture reference を保持し、outline専用 material layout の runtime sampling に接続する。
  - remaining: sampler / UV transform / color space / alpha discard の本家互換性を照合する。
- `[~]` `_OutlineWidthMask`
  - done: Exporter / importer / v2 material で texture reference を保持し、outline width mask binding に接続する。
  - remaining: mask channel、UV mode、width scaling の本家互換性を照合する。
- `[~]` `_OutlineFixWidth`
  - done: v2 material parameter として保持する。
  - done: outline vertex shader が camera-to-vertex distance の `saturate` を使い、近距離で outline width を細くする本家 `_OutlineFixWidth` 相当の係数を適用する。
  - remaining: Unity/lilToon の stereo camera / object-space outline vector / `_OutlineVertexR2Width` と組み合わせた単位系を検証する。
- `[~]` `_OutlineEnableLighting`
  - done: v2 material parameter として保持し、既存 outline lighting mix に接続する。
  - remaining: `_OutlineLitColor` / `_OutlineColor` との本家合成順を Unity reference で検証する。
- `[~]` `_OutlineZBias`
  - done: v2 material parameter として保持し、outline vertex shader の clip-space depth bias へ接続する。
  - remaining: Unity/lilToon の offset 符号・係数・near/far 依存を reference で検証する。
- `[note]` Authored outline vs UN Avatar silhouette outline
  - 本家 lilToon は `_UseOutline` が有効な material で `FORWARD_OUTLINE` pass を使い、`lilCalcOutlinePosition` / `lilCalcOutlinePositionLite` により vertex を normal / `_OutlineVectorTex` / vertex color 由来 vector 方向へ押し出す geometry outline を描く。`_OutlineWidth` は `0.01` 倍され、`_OutlineWidthMask`、`_OutlineVertexR2Width`、`_OutlineFixWidth`、`_OutlineZBias` が幅や位置に影響する。
  - したがって v2 lilToon-compatible authored outline の正本は geometry outline。v1 の `AvatarOutlinePolicy::Override` / `AvatarOutlineKind::{Ink,Brush,Double}` 系の画面空間シルエット囲みは lilToon 由来ではなく、UN Avatar 独自の post effect / user override として別扱いにする。
  - PostProcess pipeline lazy creation では、authored geometry outline は mesh pipeline 側、silhouette post outline は post process 側として分離し、silhouette post outline が無効なら avatar-outline post pipelines を起動時に作らない。
- `[defer]` outline validation: keep OFF during early lilToon-like material matching

### Advanced / Deferred

- `[~]` Glitter
  - done: `_UseGlitter` / `_GlitterColor` / `_GlitterColorTex` / `_GlitterShapeTex` / `_GlitterParams1` / `_GlitterParams2` / `_GlitterAtras` / strength / contrast / lighting / shadow / transparency / backface / UV mode / shape / angle randomize / VR parallax strength を source params として保持し、renderer へ接続する。transparency は本家 `LIL_RENDER == 2 && !LIL_REFRACTION` と同じく transparent non-refraction material だけに適用する。
  - done: 本家 lilToon の Unity `_Time.x = t/20` 相当、Voronoi cell、color texture、shape atlas、shape rotation、scale randomize、UV set selection を WGSL に実装した。
  - remaining: VR parallax basis は UNA に Unity の正確な `fd.headV` / stereo camera basis が無いため近似。
- `[~]` Parallax / POM
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_UseParallax` / `_UsePOM` / `_ParallaxMap` / `_Parallax` / `_ParallaxOffset` を保持する。
  - done: Renderer は本家 `lilParallax()` 相当の height-map offset を main UV に適用し、main / normal / shadow / emission など後続 sampling に共有する。最低保証 fallback は parallax map を height 0.5 fallback に落とす。
  - done: POM は tangent-space view ray による bounded ray march と linear interpolation を実装する。
  - remaining: POM step count は GPU 安定性のため上限 64 の近似。本家の `LIL_POM_DETAIL 200` と完全一致する高負荷 path ではない。
- `[~]` AudioLink
  - done: v2 profile / renderer manifest の `[audio_link]` schema と lazy runtime policy を `docs/unavatar-v2-audiolink.md` に固定した。`source = "none"` では CPU audio worker を起動せず shader fallback のみ、`source = "input_device"` でも可視 wardrobe material が AudioLink を使う時だけ capture/FFT を起動する方針。
  - done: renderer scene upload 後の可視 draw set から external AudioLink texture 要否を判定し、`audio_link_texture_needed` runtime status として公開する。判定条件は lilToon-like material、`_UseAudioLink > 0`、Main2nd/Main3rd/Emission/Emission2nd/Vertex 系 target toggle のいずれか。
  - done: glTF importer / `UnaLilToonLikeMaterial` が `_UseAudioLink`、default value、UV params、mask/local map source slots、Main2nd/Main3rd/Emission/Emission2nd/Vertex 連動 toggle を保持する。
  - done: current high-capability renderer は本家 `fd.audioLinkValue = 1.0` 初期値と、AudioLink package 未接続時の `_AudioLinkDefaultValue` fallback 波形を実装し、`_AudioLink2Emission` / `_AudioLink2EmissionGrad` / `_AudioLink2Emission2nd` / `_AudioLink2Emission2ndGrad` を emission alpha と gradation UV offset へ接続する。
  - done: `source = "input_device"` かつ可視 material が AudioLink を必要とする場合だけ `cpal` capture と `rustfft` worker を起動し、renderer thread は lock-free queue から最新 frame を nonblocking で取得して upload する。FFT と audio IO は renderer/main thread では実行しない。
  - done: generated external `_AudioTexture`-style input を emission / main layer / vertex AudioLink value へ接続し、Main2nd/Main3rd alpha 連動と vertex displacement を実装する。
  - done: 本家 `lilAudioLinkFrag` / `lil_vert_audiolink.hlsl` に基づき、`_AudioLinkMask` の mode 3/4 mask/spectrum mask、mask UV mode/scroll/rotate、`_AudioLinkLocalMap`、vertex moving vector + normal strength を接続する。
  - done: fragment AudioLink mode 5 は vertex から渡した object-space position を使い、本家 `fd.positionOS` ベースの distance formula に合わせる。
  - remaining: VRChat AudioLink texture layout の厳密 parity は未実装。
- `[~]` Distance fade
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_DistanceFade` / `_DistanceFadeColor` / `_DistanceFadeMode` / `_DistanceFadeRimColor` / `_DistanceFadeRimFresnelPower` を保持する。
  - done: Renderer は本家 `lilDistanceFade()` の distance ramp、facing gate、negative-alpha fade、rim fresnel color を final color/alpha へ接続する。
  - remaining: `_DistanceFadeMode` の object depth は UNA fragment に object-center depth が無いため camera-to-fragment distance 近似。
- `[~]` Backface color
  - done: glTF importer / `UnaLilToonLikeMaterial` が `_BackfaceColor` を保持する。
  - done: Renderer は本家 `lil_pass_forward_normal.hlsl` と同じく Emission / Dissolve additive 後、Distance Fade 前に backface fragment の `rgb` を `lerp(rgb, _BackfaceColor.rgb * fd.lightColor, _BackfaceColor.a)` 相当へ接続する。
- `[~]` dissolve
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_DissolveMask` / `_DissolveNoiseMask` / `_DissolveNoiseMask_ScrollRotate` / `_DissolveNoiseStrength` / `_DissolveColor` / `_DissolveParams` / `_DissolvePos` を保持する。
  - done: Renderer は本家 `lilCalcDissolve()` / `lilCalcDissolveWithNoise()` 相当の mode 1 texture / mode 2 UV / noise / edge emission (`_DissolveColor.rgb * dissolveAlpha`) を base material alpha/discard へ接続する。最低保証 fallback は Dissolve textures を white/no-noise fallback に落とす。
  - done: mode 2 UV directional dissolve は、本家同様に no-noise path では `lilRotateUV(uv, dissolvePos.w).x`、noise path では `dot(uv, normalize(dissolvePos.xy)) + noise` を使い分ける。Main2nd/Main3rd layer dissolve も同じ分岐。
  - remaining: mode 3 は object-space position ではなく world-space position 近似。IDMask-controls-dissolve は通常 dissolve に接続済みだが、layer dissolve は本家同様に layer 独立 dissolve として扱う。
- `[~]` ID mask / UDIM discard
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_IDMaskCompile` / `_IDMaskFrom` / `_IDMask1..8` / `_IDMaskPrior1..8` / `_IDMaskIndex1..8` / `_IDMaskIsBitmap` / `_IDMaskControlsDissolve` を保持する。
  - done: Renderer は `_IDMaskFrom` 0..3 の UV0..3 と 8 の VertexID、range mode、bitmap mode、IDMask-controls-dissolve の active/invert を base alpha / Dissolve へ接続する。Outline も IDMask で discard する。
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_UDIMDiscardCompile` / `_UDIMDiscardMode` / `_UDIMDiscardUV` / `_UDIMDiscardRow0_0..Row3_3` を保持する。
  - done: Renderer は UV0..3 の 4x4 UDIM tile discard を fragment discard として接続する。Fur fragment も通常 toon 経路では同じ discard を受ける。
  - remaining: `_IDMaskFrom` 4..7 の UV4..7 は UNA mesh vertex layout に保持していないため未対応。UDIM vertex discard mode (`_UDIMDiscardMode == 0`) は NaN vertex output ではなく fragment discard 近似。
- `[x]` fur variant
  - done: CLI diagnose が fur variant を feature として分類し、scene/material report に出す。
  - done: Unity Exporter / glTF importer / `UnaLilToonLikeMaterial` が `_UseFur` / `_FurLayerNum` / `_FurVector` / `_FurVectorScale` / `_FurGravity` / `_FurAO` / `_FurRootOffset` / `_FurCutoutLength` / `_FurRandomize` / `_FurNoiseTiling` / `_FurNoiseOffset` と `_FurVectorTex` / `_FurLengthMask` / `_FurNoiseMask` / `_FurMask` の source slot を保持する。
  - done: Renderer は fur material を別 draw list に分類し、Compute Fur Cards (`compute_fur_cards.wgsl`) で lilToon Geometry Shader `AppendFur()` 相当の root/tip card topology を生成する。
  - done: 毛の表裏は `_FurCull`（既定 0 = 両面）で決め、本体の `_Cull` と分ける。本家の毛のパスは facing を受け取らないため、裏面も表として陰影を付け、`_FlipNormal` と裏面色は適用しない。
  - done: 本体の裏面法線は `_FlipNormal=1` の時だけ反転し、影などに使う `origN` は反転しない。Gem の裏面は常に反転する。MToon と glTF PBR の両面素材は、見ている側へ反転する従来の扱いを保つ。
  - done: `_FurLayerNum` 1/2/3 を本家 `AppendFur` の sample count 4/7/13 に対応させ、固定 barycentric sequence、頂点単位 fur vector、`_FurVectorTex` / `_FurLengthMask` / `_FurGravity` / `_FurRandomize` を Compute 生成へ接続する。
  - done: current high-capability Fur fragment は `_FurNoiseMask` / `_FurMask` / `_FurRootOffset` / `_FurAO` を Fur layer alpha / AO へ接続し、最低保証 fallback は high-capability Fur textures を落として resource budget を維持する。
  - done: Fur / FurCutout / FurTwoPass 相当の pre pass / transparent pass、Fur 専用 alpha / AO / rim を Compute Fur Cards の generated buffers で描く。
  - done: 旧 instanced shell fallback は削除済み。Compute Fur Cards が生成できない場合に別表現へ黙って落ちない。
  - done: `mizuki-split` の動作試験で Fur は美しく表現され、不具合は目視確認されていない。
- `[defer]` refraction variant
- `[~]` gem variant
  - done: Gem の source profile / additive blend / environment reflection approximation / screen-grab background refraction approximation / view-space normal offset approximation / VR parallax strength / roughness LOD / backface chromatic environment sampling / Gem particle approximation まで実装した。
  - remaining: cubemap / PMREM policy、HDR cubemap decode、VR stereo差分を含む full Gem pass は未実装。

## Completion Rule

各項目は次を満たしたら `[x]` にする。

1. Exporter が source property / texture slot を保持する。
2. Importer が `UnaLilToonLikeMaterial` parameter へ変換する。
3. Renderer WGSL が対応計算を持つ。
4. Base / original / noble1 / noble13 の少なくとも 1 つで差分確認する。
5. 未対応・近似の場合は compatibility report または docs に残す。
