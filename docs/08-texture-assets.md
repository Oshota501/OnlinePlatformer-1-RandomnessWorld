# 8. テクスチャ・画像の制作一覧

[ゲーム要素一覧](07-game-elements.md) をもとに、試作で使う画像と読み込み方法をまとめる。制作の進捗は [TODO.mdのテクスチャ・画像制作](../TODO.md#6-テクスチャ画像制作) で扱う。

## キャラクター

| 対象 | 用途と内訳 | 1フレームの実寸 | アニメーションキー |
| --- | --- | --- | --- |
| 大柄タイプ | 待機2、走行6、上昇・下降2、踏ん張りの入り・維持2の計12フレーム。幅広い輪郭と、踏ん張り中の平らな背中が見える形。 | 128×160 px | `character.heavy.idle`、`.run`、`.jump`、`.brace` |
| 軽量タイプ | 待機2、走行6、上昇・下降2、空中ダッシュの入り・維持2の計12フレーム。小さな輪郭と、進行方向への傾きで動作を見せる。 | 80×112 px | `character.light.idle`、`.run`、`.jump`、`.dash` |

右向きの素材を作り、左向きは描画時に反転する。全フレームで足元中央のアンカーをそろえる。ロビーのキャラクター表示は待機フレームを使用し、落下時は下降フレームを使う。

## からくり・小物・HUD

| 対象 | 画像 | 1フレームの実寸 | 素材キー |
| --- | --- | --- | --- |
| 開始地点 | 開始・復帰位置の目印1枚。 | 80×16 px | `spawn` |
| ゴール | スタートと区別できる門や旗1枚。 | 80×120 px | `goal` |
| コイン | 回転4フレーム。HUDでも正面のフレームを再利用する。 | 40×40 px | `coin` |
| ショップ | 通常・在庫切れの2枚。屋根やシャッターの形で状態を判別できるようにする。 | 80×80 px | `shop.open`、`shop.sold_out` |
| スイッチ | 未押下・押下の2枚。沈み込みで状態を見せる。 | 80×20 px | `switch.up`、`switch.down` |
| ジャンプブースト | ショップとHUDで共用するアイコン1枚。 | 48×48 px | `item.jump_boost` |
| 固有アビリティ | 踏ん張りと空中ダッシュのHUDアイコンを各1枚。 | 48×48 px | `ability.brace`、`ability.air_dash` |

既存のCSV例の素材ID `coin`、`shop`、`switch` は各素材グループを指し、状態に応じて描画時にフレームを選ぶ。まだ決まっていない素材キーは、実装で使うゲーム要素の定義IDと区別する。

## 地形メッシュに貼る素材

| 対象 | 画像 | 実寸 | 素材キー |
| --- | --- | --- | --- |
| 静的地形 | 地形の面と上端の縁を各1枚。 | 80×80 px、80×16 px | `ground.fill`、`ground.edge` |
| 可動足場 | 静的地形と区別する短い帯を1枚。 | 80×40 px | `platform` |
| 落下箇所の目印 | 崖の縁などに貼る警告模様を1枚。 | 80×16 px | `ledge.warning` |

地形の形状、接触判定、可動足場の軌道はマップデータとメッシュで作る。模様を繰り返す場合は区画ごとにアトラス内のUVを指定する。白い背景は背景色で塗り、名前、数値、残り時間、ボタン、通知、空の所持枠はHTML/CSSやテキストで表現する。

## 出力と確認

- 計41フレーム。キャラクター24、からくり・小物・HUD 13、地形4を、用途別の3アトラスに収録する。
- アトラスは `client/public/textures/` にPNGとJSONをセットで配置する。PNGはRGBA各8 bit・sRGB・透過あり。各画像は基準画面の2倍で作り、素材の端を2 px以上押し出す。アトラスは標準1024×1024 px、上限2048×2048 px。2倍素材として読み込み、ゲーム内では半分の寸法で表示する。
- JSONには素材キー、画像内の矩形、アンカー、アニメーションのフレーム順・再生時間を記録する。矩形と押し出し領域が重ならないことを確認する。
- PixiJSで各アトラスを読み込み、実際の表示サイズでキャラクターの足元、左右反転、状態の見分けやすさ、素材のにじみを確認する。

## PixiJSでの読み込み

| 配信URL | 参照するデータ |
| --- | --- |
| `/textures/characters.json` | `sheet.animations["character.heavy.idle"]` などでアニメーションを取得する。 |
| `/textures/props.json` | 回転コインは `sheet.animations.coin`。HUD用の正面コインは `sheet.textures["coin.0"]`。静止画は表の素材キーで `sheet.textures` を引く。 |
| `/textures/terrain.json` | `sheet.textures["platform"]` などの `Texture` をメッシュに使う。 |

各JSONはPixiJSのスプライトシート形式で、対応PNGは同じディレクトリにある。Viteは `client/public/textures/` をビルド成果物の `/textures/` にコピーする。 `meta.scale` は `"2"`。矩形の値はPNG上のピクセル数で、PixiJSが表示寸法を半分にする。

```ts
import { AnimatedSprite, Assets, type Spritesheet } from "pixi.js";

type TimedSheetData = Spritesheet["data"] & {
  meta: { animationTiming: Record<string, { durationsMs: number[]; loop: boolean }> };
};

const key = "character.heavy.run";
const sheet = await Assets.load<Spritesheet>("/textures/characters.json");
const timeline = (sheet.data as TimedSheetData).meta.animationTiming[key];
const sprite = new AnimatedSprite(
  sheet.animations[key].map((texture, index) => ({
    texture,
    time: timeline.durationsMs[index],
  })),
);
sprite.anchor.set(0.5, 1);
sprite.loop = timeline.loop;
```

`durationsMs` はフレームと同じ順序で、`loop` がループの有無を示す。各フレームの直接参照キーはアニメーションキーに `.0`、`.1` のような番号を付ける。跳躍の上昇・下降は移動状態に合わせて選べる。再生時間は描画用で、落下やアビリティの効果時間はサーバーの状態を使う。

## 再生成

画像の描画とアトラス化に使うソースは [scripts/build_textures.py](../scripts/build_textures.py)。Pythonに Pillow 13.0.0 を入れ、リポジトリのルートで `python scripts/build_textures.py` を実行する。生成済みのPNGとJSONはリポジトリに含まれるため、通常のクライアントビルドはそのまま実行できる。

[デザイン・グラフィックス・レンダリング](05-graphics.md)
