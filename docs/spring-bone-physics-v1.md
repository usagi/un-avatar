# 揺れ物の計算

髪・耳・服などの揺れの、計算の仕方と設定の書き方。入力の形は [`unphysics-undynamics-v2.md`](unphysics-undynamics-v2.md) にある。

3.0 で、独自の応答式と `verlet` / `xpbd` の選択をやめた。揺れは、PhysBone なら Unity、VRM なら参照実装と同じ所へ骨が来る事を目標にする。

## 刻み

```toml
[physics.dynamics.solver]
simulation_hz = 60
substeps = 1
```

- `simulation_hz` は 30〜240、`substeps` は 1〜8。アバター全体で1つだけ持つ。
- 描画の速さとは別に、決まった長さの刻みで進める。係数は 1/60 秒を基準に読むので、刻みを変えても揺れ方は変わらない。

## PhysBone の読み方

VRC PhysBone の group は、Unity で動かした記録と骨の位置を比べて決めた、次の式で解く。係数は 1/60 秒ごとの割合で読む。刻みが違う時は、1/60 秒の変化を行列で持ち、その累乗を使うので、同じ動きになる。

1. 先を、PhysBone の付け根の動きに Immobile の割合だけ付いて行かせる。Immobile Type が World なら、アバター全体の動きに付いて行かせる。
2. 前の刻みの勢いを Spring の割合だけ残す。
3. 重力を混ぜた置いた姿勢へ、Pull の割合だけ寄せる。
4. 前の向きへ、Stiffness の割合だけ戻す。
5. 当たり判定の外へ、めり込んだ分だけ動かす。骨の太さは、付け根側と先の間を直線でつなぐ。
6. 角度 limit の中へ入れる。置いた姿勢が範囲の外なら、範囲の端まで動く。範囲は Limit Rotation (曲線を含む) を反映した骨の座標系で持ち、親のひねりに付いて回る。

曲線は、付け根を 0、一番長い鎖で最後に回る骨を 1 として読む (先端の骨は回らないので数えない)。太さだけは、その骨の先の位置を、先端を 1 として読む。枝分かれの無い付け根は、Multi-Child Type によらず骨そのものが回る。鎖の最後の骨は回らない。

Multi-Child Type が Ignore なら、枝分かれの骨は回らない。鎖を枝の所で切り、共通の幹は1本の group として1度だけ解く。枝から先の group は、`center_node` に付け根を持ち、枝の骨でなく付け根の動きに Immobile で付いて行く。

## VRM の SpringBone の読み方

参照実装は、描画1枚ごとに1回計算する。毎秒 60 枚の時の結果に合わせ、刻みの長さによらず同じ所へ進める。

- `stiffness` は、置いた向きへ押す強さ。`dragForce` は、1/60 秒ごとに勢いの減る割合。
- `gravityPower` / `gravityDir` は、そのまま押す力として加える。
- 骨の先は世界の座標で持つ。`center` があれば、その座標で持つ。
- VRM 0.x の子の無い骨は、7 cm の長さがあるものとして揺らす。VRM 1.0 の最後の joint は、先の位置を示すだけで揺れない。

## Group Classification

SpringBone group にはカテゴリ ID を持たせる。カテゴリ ID は文字列を正本とし、固定 enum を永続 schema にしない。

既定カテゴリは次の 7 種。

| Category | Typical chains |
| --- | --- |
| `hair` | hair, bangs, side hair, back hair |
| `ears` | animal ears, long ears |
| `tail` | tail, ponytail-like tail chain |
| `cloth` | skirt, sleeve, ribbon cloth, cape |
| `accessory` | ornaments, cords, chains, medals |
| `soft_body` | breast / butt body jiggle |
| `other` | unclassified |

ただし、この 7 種は「組み込み既定カテゴリ」であって、ユーザー定義カテゴリを排除しない。将来 UI でカテゴリの追加、削除、名称変更、group の再分類を可能にしても、既存 TOML schema を破壊しないこと。

カテゴリ定義は list 方式で持つ。`id` は永続参照用の安定キー、`name` は UI 表示名、`matches` は自動分類用の literal alias 群とする。

```toml
[[physics.dynamics.solver.categories]]
id = "hair"
name = "Hair"
matches = ["hair", "bangs", "side_hair", "back_hair", "髪", "前髪", "横髪", "後ろ髪"]

[[physics.dynamics.solver.categories]]
id = "ears"
name = "Ears"
matches = ["ears", "ear", "animal_ear", "long_ear", "耳", "ミミ", "けもみみ"]

[[physics.dynamics.solver.categories]]
id = "tail"
name = "Tail"
matches = ["tail", "尻尾", "しっぽ"]

[[physics.dynamics.solver.categories]]
id = "cloth"
name = "Cloth"
matches = ["cloth", "skirt", "sleeve", "cape", "shirt", "sweater", "blouse", "dress", "coat", "frill", "frills", "stocking", "stockings", "布", "スカート", "袖", "ケープ", "シャツ", "セーター", "ブラウス", "ドレス", "コート", "フリル", "靴下", "ストッキング"]

[[physics.dynamics.solver.categories]]
id = "accessory"
name = "Accessory"
matches = ["accessory", "ornament", "chain", "cord", "ribbon", "accessories", "bag", "bookbag", "earring", "earrings", "earringroot", "shoe", "shoes", "maryjane", "mary_jane", "footwear", "boot", "boots", "watch", "pocket_watch", "brooch", "broach", "hat", "hatroot", "tie", "tieroot", "bowroot", "bow_tie", "bowties", "necklace", "potion", "bottle", "cable", "nervecable", "strings", "装飾", "アクセサリ", "飾り", "リボン", "鞄", "バッグ", "時計", "ブローチ", "靴", "ブーツ", "帽子", "ネクタイ", "蝶ネクタイ", "首飾り", "ネックレス", "瓶", "ボトル", "ケーブル", "紐"]

[[physics.dynamics.solver.categories]]
id = "soft_body"
name = "Soft Body"
matches = ["breast", "bust", "butt", "cheek", "胸", "尻", "お尻", "頬"]

[[physics.dynamics.solver.categories]]
id = "other"
name = "Other"
matches = []
```

ユーザー定義カテゴリも同じ形で追加する。

```toml
[[physics.dynamics.solver.categories]]
id = "long_ribbon"
name = "Long ribbon"
matches = ["long_ribbon", "long ribbon", "長いリボン"]
```

`name` は GUI 表示専用であり、分類や override 参照には使わない。表示名変更で既存設定が壊れることを避けるため。表示名そのものでも分類したい場合は、同じ文字列を `matches` に明示的に入れる。

カテゴリ ID の正規化:

- ASCII lower snake case を推奨する。
- `id` は空白を含めない。
- 未知カテゴリはエラーにせず、そのまま保持する。
- 空または不正なカテゴリ ID だけ `other` へ正規化する。

`matches` の正規化:

- v1 は正規表現ではなく literal match とする。
- ASCII は lower case 化し、space / hyphen / underscore の差を吸収する。
- 日本語など非 ASCII 文字列はそのまま扱う。
- group comment/name、source id の leaf component 名、root bone 名、chain node 名、必要なら mesh/material 名の正規化文字列に `matches` のいずれかが含まれたら一致とする。
- full source path は leaf component / node names で決まらない場合の fallback とする。親階層の衣装名や部位名が、実際の component/root 自身の意味名を上書きしてはならない。
- 複数カテゴリへ一致した場合は、category list で先に出たものを優先する。

分類は importer または runtime preprocessing で行う。

優先順位:

1. group exact override の `category`
2. `physics.dynamics.solver.categories[].matches`
3. 組み込み classifier
4. 未分類 `other`

`tail` は UI / template category として `hair` と分ける。長い単一チェーンで大きく揺れることが多く、ユーザーが選ぶ preset の初期候補が異なるため。カテゴリ名だけで揺れ方が変わる事はない。

## 調整

調整は、作者の値への倍率で持つ。骨ごとの差は残り、1 に戻せば作者の設定そのものになる。項目の一覧は `unphysics-undynamics-v2.md` の「相対調整」にある。

```toml
[[physics.dynamics.solver.overrides]]
category = "hair"
swing_time_scale = 1.5
rest_response_scale = 0.6

[[physics.dynamics.solver.match_overrides]]
name = "ribbon regex"
source_id_regex = ["(?i)ribbon|bow"]
gravity_scale = 0.5

[[physics.dynamics.solver.group_overrides]]
source_id = "physbone:Armature/Hips/Spine/Chest/Neck/Head/Bone"
bounce_scale = 0.0
```

次の順に重ね、同じ項目は後の物が勝つ。

1. `overrides`: カテゴリごと。画面の「揺れ」はここに書く。
2. `match_overrides`: 名前ごと。書いた順に重ねる。
3. `group_overrides`: `source_id` の完全一致。

- `category` は `categories[].id` を指す。無いカテゴリを指していても、エラーにはしない。
- `source_id_contains` は、source id・comment・骨の名前を区切って小文字にした物と、語の単位で比べる。
- 壊れた正規表現は、`dynamics_warnings` と group の `invalid_match_regexes` に出す。
- 旧 `[physics.spring_bone]` は、`[physics.dynamics.solver]` が無い時だけ読む。新しくは書かない。

## 動かす時の決まり

- カテゴリや名前の照合は、読み込みと設定の変更の時だけ行う。毎回の計算では、文字列を比べない。
- 当たり判定の形は、設定の変更の時に作っておく。毎回の計算では、骨の位置だけを当てはめる。
- 揺れを切るか、揺れる物が無い時は、計算を止め、置いた姿勢に戻す。
- 設定を変えても、揺れている途中の骨は、その位置と勢いを保つ。
