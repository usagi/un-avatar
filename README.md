<p align="center">
  <img src="assets/brand/un-avatar-artwork-supervisor.png" width="160" alt="U.N. Avatar">
</p>

# U.N. Avatar

VRChat のアバターを、そのまま配信の舞台へ。U.N. Avatar は、VRC アバターを、質感・揺れ物・衣装ごと配信に出せるアバターレンダラーです。

- **見た目**：lilToon などの質感を、VRChat に近い姿で描きます。
- **揺れ物**：PhysBone の設定を引き継いで、髪・耳・衣装が揺れます。
- **Unity なしで着せる**：買ったままの `.unitypackage` から、アバターに衣装を着せて舞台に出せます。
- **着替え**：衣装を絵で選び、配信中に着替えられます。小物、色、髪の長さも、VRChat のメニューのまま変えられます。

U.N. Motion や VMC 対応アプリから姿勢・表情・手指を受け取り、OBS へは Spout2 か透過ウィンドウで出します。VRM（0.x / 1.0）も使えます。

[公式サイト](https://usagi.github.io/un-avatar/) · [Windows版をダウンロード](https://github.com/usagi/un-avatar/releases/latest) · [取扱説明書 (日本語)](docs/manual.ja.md) · [Manual (English)](docs/manual.en.md)

## 配信で使う

1. Windows版ZIPをすべて展開し、`un-avatar.exe` を起動します。
2. アバターを選びます。VRC アバターは、買った `.unitypackage` か ZIP を窓へ落とします。
3. U.N. MotionやVMC対応アプリから動きを送り、OBSにSpout2またはウィンドウで取り込みます。

[VRC アバターに衣装を着せる・Unity で改変したアバターを書き出す](docs/vrc-avatar.ja.md)

## 使い方を調べる

[動作環境](docs/operation-guide.md#対応環境) · [複数アバターの運用と設定保存](docs/operation-guide.md#複数プロファイルrenderer-を使う場合) · [更新とバックアップ](docs/update-and-recovery.md) · [ドキュメント一覧](docs/README.md)

## Acknowledgements

U.N. Avatar の toon rendering、material compatibility、Wardrobe / avatar assembly behavior は独立した Rust / wgpu / WGSL / Unity Exporter 実装ですが、互換性検証と behavior の理解にあたり、MIT License で公開されている次の先行プロジェクトを重要な参考実装として扱います。

- [lilToon](https://github.com/lilxyzw/lilToon): UNToon v2 / lilToon-compatible rendering の主要な参考実装
- [MToon](https://github.com/Santarh/MToon): VRM / MToon material compatibility の参考実装
- [Modular Avatar](https://github.com/bdunderscore/modular-avatar): `.unavatar` Wardrobe / MergeArmature / BoneProxy / ObjectToggle behavior の主要な参考実装

これらの project 名は互換性の説明と謝辞のために記載しています。U.N. Avatar は各 project の公式派生物または公式実装ではありません。

## License

[MIT](LICENSE)

Third-party components keep their own licenses. See [docs/third-party-licenses.md](docs/third-party-licenses.md).

## Author

[usagi / USAGI.NETWORK](https://usagi.network)

## ライセンスと公式ブランド

自作のコード、テーマ、操作を示すピクトグラムは MIT です。公式名称、公式・製品ロゴ、アプリアイコン（トレイ画像を含む）は別扱いです。公式版の利用・無改変での再配布（権利表示を保持）、ソースに含めたままの複製と手元でのビルド、紹介・レビュー・サポート・互換性説明での事実に即した掲載ができます。ロゴとアイコンは縦横比を保つ縮小を除き加工せず、公式提供や提携と誤認させないでください。改変版や独自ビルドの配布には独自の名称とアイコンを使い、公式ロゴを配布者の目印にせず、出典を残してください。ブランド素材単体の再配布・改変・転用には別途許諾が必要です。法令上の利用や既存の許諾を制限しません。独立作品と第三者素材にはそれぞれの条件が適用されます。

## License and official branding

Our code, themes and action pictograms are MIT licensed. Official names, brand and product logos and app icons (including tray icons) are separate. You may use and redistribute official releases unchanged with notices intact, copy the assets as part of the source and build locally, and use them for accurate identification in coverage, reviews, support or compatibility guides. Keep logos and icons unchanged except for proportional downscaling. Do not imply endorsement. When distributing a modified or independent build, use your own name and icons, retain attribution and do not use official logos as your branding. Standalone redistribution, modification or reuse of brand assets requires separate permission. Statutory rights and prior permissions remain unaffected. Standalone works and third-party assets retain their own terms.
