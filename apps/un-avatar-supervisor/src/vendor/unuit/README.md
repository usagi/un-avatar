# Supervisor GUI · UNArtDesign 1.1

2026-12-17 時点の un-artdesign/decisions/009-v1.1.md と un-uit/web を参照。MIT。共通ファイルの更新は原本からコピーし SHA256SUMS を更新する。配信映像・ゲーム・アバターには適用しない。

新規は System。金環蝕と白夜を日常画面に使用し、入口は増やさない。旧版への復帰は設定を削除せずアプリだけを戻す。
従来の system / dark / light の保存形式とボタン順を維持する。未知の文字列は System 相当で表示し、他項目の編集時に原値を保持する。

更新後は npm run check と Vite ビルドを行い、隔離画面で OS 追従・固定・入力選択・一覧のフォーカスと金環蝕→白夜→金環蝕の位置保持を確認する。
