# OnlinePlatformer-1-RandomnessWorld

## ゲーム概要（仕様案）

毎回異なるワールドを仲間と進む、2Dのオンライン協力型ローグライク・プラットフォーマー。ワールドは複数のステージで構成し、各ステージの足場、からくり、ゴールは固定カメラの1画面に収める。

## プレイの流れ

1. ルームに集まり、プレイヤーごとにキャラクターを選んで出発する。
2. 足場を渡り、仲間の動きやアビリティを組み合わせて、からくりを突破する。ステージでコインを集め、ショップでアイテムを買える。
3. **誰か1人がゴールに立てばチーム全員がクリア**。仲間も一緒に次のステージへ進む。
4. 最終ステージを抜ければワールドクリア。落下したプレイヤーは短い待ち時間のあと、そのステージの開始地点に復帰する。復帰を待つ間に全員が落下状態になれば挑戦終了。**最終スコアはクリアしたステージ数**で、次の挑戦では新しいシードを使う。

## キャラクターと協力アクション

| キャラクター案 | 特徴 | アビリティ案 |
| --- | --- | --- |
| 大柄タイプ | 足が遅い。構えると背中に仲間を乗せて踏み台になれる。 | 「踏ん張り」で数秒間その場に固定され、仲間が安定してジャンプできる。 |
| 軽量タイプ | 足が速くジャンプが得意。 | 「空中ダッシュ」で空中を短く水平移動できる。再使用には着地が必要。 |

たとえば、深い谷の手前で大柄タイプが踏ん張り、軽量タイプがその背中からジャンプして空中ダッシュで対岸へ渡る。軽量タイプが対岸のゴールに立てば、谷の手前で支えたプレイヤーも一緒にクリアできる。

## ランダム生成とオンライン同期

- ステージのひな型を用意し、シードからひな型、足場の位置、スイッチや可動足場の配置を選ぶ。
- 足場間の距離や高低差は、選んだキャラクターの移動性能と協力アクションで突破できる組み合わせに絞る。各ステージには、その編成でゴールに届くルートを最低1つ用意する。
- サーバーがステージの構成を決め、プレイヤーの位置、からくりの状態、ゴール判定を全員に同期する。

## 最初の試作

まずはオンライン2人プレイで、大柄タイプと軽量タイプを1人ずつ使う。踏み台・空中ダッシュと、スイッチで動く足場を使った1画面ステージを1回の挑戦で3つ遊べるようにする。ステージ内でのコイン取得、ショップでのアイテム購入、挑戦終了後のスコア表示まで試す。

## 仕様書

1. [概要・遊びの狙いと技術選定](docs/01-overview.md)
2. [画面遷移・UI](docs/02-screens.md)
3. [機能要求・操作とCSV拡張](docs/03-functional-requirements.md)
4. [API・通信プロトコル](docs/04-api.md)
5. [デザイン・グラフィックス・レンダリング](docs/05-graphics.md)
6. [アーキテクチャ](docs/06-architecture.md)
7. [試作に含めるゲーム要素](docs/07-game-elements.md)
8. [テクスチャ・画像の制作一覧](docs/08-texture-assets.md)

## 開発環境

[開発TODO](TODO.md)

### Dockerで起動

BuildKit対応のDockerを使用し、リポジトリのルートで実行する。

```sh
docker build -t randomness-world .
docker run --rm -p 3000:10000 randomness-world
```

ブラウザーで `http://localhost:3000` を開くと、スタート画面が表示される。2つのブラウザー（またはシークレットウィンドウ）で部屋を作成・参加すると、2人で遊べる。`http://localhost:3000/healthz` は、配信用の画面が準備できるとHTTP 200を返す。

### Node.jsとRustで起動

Node.js 24とRust 1.93以上が使える環境では、リポジトリのルートで次を実行する。

```sh
npm --prefix client ci
npm --prefix client run build
cargo run --locked --manifest-path server/Cargo.toml
```

サーバーは既定でポート3000を使い、環境変数 `PORT` で変更できる。コンテンツ定義は `content/`（`CONTENT_DIR` で変更可）から起動時に読み込んで検証し、不正な定義があればファイル名と行番号を表示して起動を止める。

| 環境変数 | 用途 |
| --- | --- |
| `PORT` | 待受ポート（既定 3000） |
| `CONTENT_DIR` / `STATIC_DIR` | コンテンツ定義（既定 `content`）とフロントエンド成果物（既定 `client/dist`）の場所 |
| `INSECURE_COOKIES` | 設定するとセッションCookieの `Secure` を外す。`localhost` 以外のHTTPで試すとき用 |
| `TRUST_FORWARDED_FOR` | 回数制限で `X-Forwarded-For` の送信元IPを使う。Render上（`RENDER` 変数あり）では自動で有効 |

### 開発とテスト

```sh
# Rust: コンテンツ検証、物理、ステージ生成、ルール、プロトコルのテスト
cargo test --manifest-path server/Cargo.toml
# 1 tickの処理時間（2人部屋100室分）
cargo test --release --manifest-path server/Cargo.toml tick_budget -- --ignored --nocapture
# TypeScript: Rustと共通の移動テストケース（content/tests/physics-cases.json）
npm --prefix client test
# 2ブラウザーのE2E確認（サーバー起動中に実行。Playwrightが必要）
node client/e2e/two-players.mjs http://localhost:3000 /tmp
```

物理を意図的に変えたときは `UPDATE_PHYSICS_CASES=1 cargo test --manifest-path server/Cargo.toml shared_physics_cases` で共通テストケースの期待値を更新し、TypeScript側のテストも通ることを確認する。フロントエンドだけを編集するときは、Rustサーバーを起動したまま `npm --prefix client run dev` を使うと、Viteの開発サーバーがAPIとWebSocketをポート3000へ中継する。

### 操作

| 操作 | キー |
| --- | --- |
| 左右移動 | A / D または ← / → |
| ジャンプ | Space |
| アビリティ（踏ん張り／空中ダッシュ） | Shift |
| ショップを開く | 範囲内で E |
| アイテムを待機 | Q |
| メニュー／閉じる | Esc |
| 当たり判定の表示（開発用） | F3 |

### コード構成

| パス | 内容 |
| --- | --- |
| `content/` | マップ要素・配置のCSV、キャラクター・アビリティ・アイテム・ゲーム設定のJSON、共通の移動テストケース |
| `server/src/content.rs` | 型付きレジストリ `Registry<T>`、登録済み挙動、CSV／JSONの読込と検証 |
| `server/src/stage.rs` | シードによるステージ生成、配置の検査、到達可能性の検査と固定配置への切替 |
| `server/src/physics.rs`・`game.rs` | 移動・衝突、挑戦の進行（コイン、ショップ、ゴール、落下・復帰） |
| `server/src/room.rs`・`api.rs` | ルームのタスク（60 Hz更新・20 Hz配信・再接続）、HTTP API、ゲストセッション、回数制限、WebSocket |
| `client/src/game/` | 移動予測（`physics.ts`）、補間とHUD・ショップ（`session.ts`）、PixiJS描画（`renderer.ts`）、テクスチャアトラスの読込とアニメーション（`atlas.ts`）。アトラスが読めない場合は単色で描画する |
| `client/src/main.ts` | 画面遷移とロビー・結果画面 |Render向けの構成は [render.yaml](render.yaml) と [デプロイ仕様](docs/06-architecture.md#renderへのデプロイ) を参照。
