# 4. API・通信プロトコル

クライアントとAPIを同一オリジンで配信し、HTTPSでルームとゲストセッションを管理する。対戦中はWSSを1本接続し、JSONで入力と状態をやり取りする。以下は `v1` の契約案。

## HTTP

| メソッド・パス | 主なリクエスト | 応答 |
| --- | --- | --- |
| `GET /healthz` | セッション不要。Renderのヘルスチェックからも呼び出す。 | コンテンツと静的ファイルの準備ができたら `200`。未準備なら `503`。 |
| `POST /api/v1/rooms` | `displayName` | `201`。ルーム作成、ゲストセッションの発行、`roomCode` と `playerId` の返却。 |
| `POST /api/v1/rooms/{roomCode}/join` | `displayName` | `200`。ロビーに参加し、ルーム作成と同じ形式でセッションを発行。 |
| `GET /api/v1/session` | ゲストセッションCookie | `200`。現在の `roomCode`、`playerId`、`phase`。有効なセッションがなければ `401`。 |
| `POST /api/v1/session/leave` | ゲストセッションCookie | `204`。参加枠を解放し、セッションと接続を無効化。 |
| `GET /api/v1/rooms/{roomCode}/ws` | 同じ部屋のゲストセッションCookie | `101`。WebSocketに切り替え。|
| `GET /api/v1/content` | セッション不要。 | `200`。`protocolVersion`、`contentVersion`、ゲーム設定、キャラクター・アビリティ・アイテムの定義。クライアントは起動時に取得し、予測と表示に使う。 |
| `GET /api/v1/metrics` | セッション不要。 | `200`。ルーム数、tick数と期限超過数、作成・参加の試行数と拒否数など、個人を特定しない集計値。 |

部屋コードは紛らわしい文字を除いた英数字32種からランダムに8桁。入力時に大文字にそろえる。表示名は前後の空白を除いて1～16文字とし、HTMLのテキストとして表示する。ブラウザー1つにつき有効な参加枠は1つ。別の部屋へ移るには現在の部屋を出る。

HTTPエラーは `{ "code": "ROOM_FULL" }` のような形式で返す。状態に応じて `400`（入力不正）、`401`（セッションなし）、`403`（部屋の権限なし）、`404`（部屋なし）、`409`（満員・進行中・すでに参加中）、`429`（回数制限）を使い、UIはコードを表示文に変換する。

## WebSocket

メッセージには `type` と `payload` を含める。接続後にクライアントが `session.hello` を送る。サーバーは `protocolVersion` と `contentVersion` が一致すれば応答し、続いて `room.state` と、対戦中なら現在の `stage.begin` と `game.snapshot`、結果画面なら `run.ended` を送る。バージョンが合わない場合は再読み込みを案内する。

| 方向 | メッセージ | 主なペイロードと処理 |
| --- | --- | --- |
| 双方向 | `session.hello` | `protocolVersion`、`contentVersion`。サーバーは受付時に本人の `playerId` を返す。 |
| クライアント → サーバー | `lobby.selectCharacter`、`lobby.setReady` | `characterId` または `ready`。ロビー状態と選択の重複を確認し、キャラクター変更時は準備完了を解除する。 |
| クライアント → サーバー | `run.start`、`run.replay` | ホストのみ。開始は2人が準備済みのロビー、再挑戦は結果画面で受け付ける。 |
| クライアント → サーバー | `player.input` | `stageId`、`seq`、`move`（`-1`／`0`／`1`）。移動の変更時と押し続けている間に送る。 |
| クライアント → サーバー | `player.action` | `stageId`、`seq`、`action`（`jump`／`ability`／`armItem`）。押し始めの操作を送る。 |
| クライアント → サーバー | `shop.buy` | `stageId`、`requestId`、`shopInstanceId`、`itemId`。成立後に共有残高、在庫、所持枠を更新する。 |
| サーバー → クライアント | `room.state` | `phase`、参加者、ホスト、準備状態、再接続期限。 |
| サーバー → クライアント | `stage.cleared`、`stage.begin` | クリア時は `clearedStages`。開始時は `stageId`、ステージ番号、確定した地形・配置、動的状態の初期値。 |
| サーバー → クライアント | `game.snapshot` | `stageId`、`tick`、`ackSeq`、参加者の位置・速度・状態、可動要素、取得済みコイン、残高・在庫・所持品。20 Hzで動的状態を送る。 |
| サーバー → クライアント | `shop.buyResult`、`command.error` | 購入結果は `requestId` と結果コード。ほかの拒否も `code` で判別できるようにする。 |
| サーバー → クライアント | `run.ended` | `clearedStages` と `reason`（`cleared`／`team_fell`／`aborted`）。 |
| 双方向 | `session.ping`／`session.pong` | `t`。クライアントが2秒ごとに送り、往復遅延をHUDに表示する。 |

`game.snapshot` の各参加者には、予測の補正に使う物理状態 `body` も含める。サーバーが接続を閉じるときは `command.error`（`code: "CONNECTION_CLOSED"`、`detail` に `replaced by a new connection`・`left`・`room closed` など）を送ってから閉じる。`contentVersion` は `content/` のファイル内容から計算するため、デプロイでコンテンツが変わると古い画面には再読み込みを案内する。

入力の `seq` は同一接続内で両入力メッセージ共通の連番。処理済みの番号や古い `stageId` の入力は破棄する。移動入力の更新が250 ms途切れた場合は、そのプレイヤーの移動を中立に戻す。購入時は、同じ参加者・ステージ・`requestId` の再送に元の結果を返す。同じIDに別の購入内容を指定した場合はエラーとする。

## ゲスト参加とボット対策

- 利用者にアカウントやログインを求めない。作成・参加時に暗号学的乱数で作ったゲストセッションを `HttpOnly`・`Secure`・`SameSite=Strict` のCookieで発行し、ルーム内の権限と有効期限はサーバーで管理する。招待URLで共有するのは部屋コードのみ。
- APIの書き込みとWebSocket接続は `Origin` を確認する。WebSocketではセッションとルームの一致を確認し、1参加枠につき有効な接続を1本にする。復帰時は同じセッションを使い、古い接続を閉じる。
- 作成・参加にIP単位の回数制限を設け、WebSocketには接続数・メッセージ頻度・サイズの上限を設ける。初期値は作成5回／分、参加10回／分、受信120メッセージ／秒・1メッセージ16 KiBまで。入力、価格、座標、クリア判定はサーバーが検証し、クライアントは表示・操作に必要な情報を送る。
- 制限で正規の参加が妨げられていないか、作成・参加の拒否数や試行数を集計する。ボットによる荒らしが続く場合は、まず頻繁な作成・入室試行に追加確認を出す。アカウント認証は、ゲスト参加のままでは対処できない問題が確認された段階で検討する。

[画面遷移・UI](02-screens.md) · [操作とゲームルール](03-functional-requirements.md) · [接続管理と同期](06-architecture.md)
