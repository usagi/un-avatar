# U.N. Avatar

**いつものアバターで、配信中にお着替え。**<br>
Change outfits on stream without leaving the stage.

舞台のサムネイルを選ぶと、今の姿がふわっと消えて、動く「お着替え中」の看板が登場。準備ができたら、新しい衣装で戻ってきます。

[UNPM で入れる](https://github.com/usagi/un-packagemanager/releases/latest) · [Windows x64 ZIP](https://github.com/usagi/un-avatar/releases/latest) · [取扱説明書](docs/manual.ja.md) · [English manual](docs/manual.en.md) · [公式サイト](https://usagi.github.io/un-avatar/)

![Dr.USAGI 2027 の舞台と、元の姿・Field Drape の衣装選択](docs/images/manual-home.png)

*Dr.USAGI 2027 のRenderer映像を舞台で再生した例です。右のサムネイルで衣装を選べます。追加衣装は CYCR の Field Drape です。*

## 衣装を買ったら、まずは試着

単独版 UNPM で **U.N. Avatar** を選ぶか、Windows x64 ZIP をすべて展開して `un-avatar.exe` を開きます。

1. アバターの .unitypackage か ZIP を窓にドロップします。
2. 対応する衣装を追加し、「保存して呼ぶ」で舞台へ。
3. 右の衣装を選んで着替えます。OBS には Spout2 かウィンドウキャプチャで取り込めます。

対応する素体と衣装なら Unity を開かずに着替えられます。Unity で改変済みの姿は [Unity Exporter で書き出す](docs/vrc-avatar.ja.md) こともできます。VRM 0.x / 1.0 は衣装ごとのファイルをまとめて切り替えられます。

**旧版からの更新**　旧 UNMF/Z と UNLink は直接通信できません。連携する場合は、送る側と受け取る側を一緒に更新してください。 [変更点と移行手順](docs/releases/3.0.0.md)

[同じ舞台で着替えた姿を見る](docs/images/stage-dress.png) · [看板を自分の画像や動画に変える](docs/manual.ja.md)

### Quick start · Windows x64

Install **U.N. Avatar** with [UNPM](https://github.com/usagi/un-packagemanager/releases/latest) or extract the ZIP and open `un-avatar.exe`. Drop a supported avatar package into the window, add an outfit, then pick its thumbnail on stage. Capture the result in OBS with Spout2 or Window Capture. For an edited Unity project, [install Unity Exporter through VCC](docs/vrc-avatar.en.md). Update both ends of a legacy UNMF/Z connection to UNLink.

## いつもの表情や、髪の揺れも

lilToon の質感や PhysBone の揺れを再現し、表情や小物を舞台で切り替えられます。動きは [U.N. Motion](https://github.com/usagi/un-motion) や VMC 対応アプリから受け取れます。素材や設定によって Unity での見え方とは異なる場合があります。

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
