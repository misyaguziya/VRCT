# speech.cpp（言語ごとの音声認識）の UI の引き継ぎ資料

ローカルの音声認識エンジン speech.cpp を同梱し、**言語ごとに「その言語は speech.cpp のどのモデルで認識するか」を選べる**バックエンドができている
（2026-12-01、`feature/speechcpp-foundation`。モデルの取得・削除と、言語ごとの振り分け、サーバーの状態の push）。UI はまだ無い。
モデルの管理の作りは `docs/model_catalog_ui_handover.md` と同じなので、先にそちらを読むこと。この資料は差分だけを書く。

設計の経緯は `docs/rust_next_design_2026-11-15.md` の P5 節。評価は `docs/p5_engine_eval_vrchat_2026-12-01.md`。

## 1. 何ができて、何がまだか

- できた: speech.cpp のモデルをカタログに足した（family `speech`）。入れる・中止・削除は Whisper・CTranslate2 と同じ。
  speech.cpp 本体（`speech.exe` と `speech.dll`）は VRCT に同梱した（`_internal/speech/`）。
- できた: 設定 `SPEECH_LANGUAGE_MODELS`（言語 → speech.cpp のモデル。割り当てた言語だけを speech.cpp で認識する）、デバイスの選択
  `SELECTED_SPEECH_DEVICE`、サーバーの状態 `speech_server_state`（push あり）。エンジンの選択（Google・Whisper など）は変わらない。
- まだ: **UI**。`SPEECH_LANGUAGE_MODELS` は既定で空（`{}`）なので、UI が無い間は今の文字起こしと何も変わらない。
- カタログに入っているのは今 1 つだけ（Haas-ja v1.0、日本語）。カタログには「Whisper より良いと確かめたモデル」だけを足す方針。
  構造は複数のモデル・複数の言語を前提にしてある（モデルが増えても UI の作りは変わらない）。
- 以前の `SPEECH_JAPANESE`（ON/OFF）と `SPEECH_WEIGHT_TYPE`（選択中のモデル）は**無くなった**（`/get/data/speech_japanese`、
  `/set/enable|disable/speech_japanese`、`/get|set/data/selected_speech_weight_type`、`/run/error_speech_japanese` も同じ）。
  モデルの「選択」は無く、言語ごとの割り当てがその代わり。未リリースなので移行は無い。

## 2. 今までと違うところ

- **自動では入れない**。Whisper・CTranslate2 は起動時にオンラインなら取るが、speech.cpp のモデルは起動時に取らない。
  ユーザーが押したときだけ `/run/download_speech_weight` で取る。起動時にすることは、入っているかの確認
  （`selectable_speech_weight_type_dict` の更新）だけ。
- 大きさは約 626 MiB（Haas-ja v1.0 は 656,381,472 バイト、1 ファイル）。
- 「入っている」の確かめ方が違う: ファイルがカタログの大きさどおりにあり、先頭が `GGUF` であること
  （途中で切れたものは入っているとみなさない）。SHA-256 は取得のときだけ照合する。
- 言語表・トークナイザーは無い。代わりにカタログの `languages` が、そのモデルが認識できる言語（VRCT の言語名）。

## 3. 起動時に一括で届く（6 件）

他の設定とまとめて `/run/initialization_complete` に入る。`src-ui/logics/useReceiveRoutes.js` の受け手は UI を実装するときに足す
（足すまでは起動のたびに「未知のエンドポイント」で `console.error` が出る）。

| キー | 型 | 中身 |
|---|---|---|
| `/get/data/selectable_speech_weight_type_dict` | object | `{"haas-ja-v1.0": false}`。値は入っているか（起動時に確認した結果。取得が終わると true になる） |
| `/get/data/speech_language_models` | object | 言語 → モデル id の割り当て。既定 `{}`。例 `{"Japanese": "haas-ja-v1.0"}` |
| `/get/data/selectable_speech_language_models` | object | 言語 → その言語を認識できる speech.cpp のモデル id の配列（カタログの順）。今は `{"Japanese": ["haas-ja-v1.0"]}` |
| `/get/data/speech_server_state` | object | サーバーの状態（5 章）。起動直後は `{"state": "stopped", "reason": null, "models": {}}` |
| `/get/data/selectable_speech_device_list` | list | `["auto", "cpu"]` |
| `/get/data/selected_speech_device` | string | 選んでいるデバイス。既定 `"auto"` |

`selectable_speech_language_models` はカタログ全体から作るので、入っていないモデルも出る。UI は
`selectable_speech_weight_type_dict`（入っているか）と組み合わせて、選択肢の横に「未取得」「ダウンロード」を出す。

`/get/data/model_catalog` と `/get/data/model_list` には、speech.cpp のモデルも入る。

```json
{"id": "haas-ja-v1.0", "family": "speech", "size": 656381472, "license": "Apache-2.0",
 "repo": "sakasegawa/Haas-ja-v1.0-GGUF", "languages": ["Japanese"]}
```

```json
{"id": "haas-ja-v1.0", "family": "speech", "bytes": 0, "installed": false,
 "partial": false, "in_use": false, "downloading": false}
```

- `languages`: **speech.cpp のモデルにだけ**付く（他の family には無い）。VRCT の言語名の配列。
- カタログに `qwen3-asr-1.7b`（Qwen3-ASR 1.7B、約 2.2 GB、28 言語。実機での比較用）が増えた。同じ言語に複数のモデルが出るので、UI は言語ごとの選択肢をそのまま並べればよい。カタログの `takes_language`（言語を送るモデルか。Haas-ja は拒むので false）はバックエンド内部の項目で、API には出ない。
- `family`: 新しく `speech`（speech.cpp のモデル）。UI は「文字起こし（Whisper）」「翻訳」と分けて出す。
- `in_use`: speech.cpp のモデルは、`SPEECH_LANGUAGE_MODELS` のどれかの言語に割り当てられている間だけ true。
  **その間は削除が `WEIGHT_IN_USE` で断られる**。割り当てを外せば削除できる（Whisper・CTranslate2 は今までどおり、選択中は断る）。
  UI は、true の間は削除ボタンを無効にして「音声認識で使用中」と出すとよい。

## 4. 叩けるもの

| エンドポイント | 送るもの | 応答 |
|---|---|---|
| `/run/download_speech_weight` | id（`"haas-ja-v1.0"`） | `true`（始めた。結果は push） |
| `/get/data/selectable_speech_weight_type_dict` | なし | 3 章の dict |
| `/get/data/speech_language_models` | なし | 割り当ての object |
| `/set/data/speech_language_models` | **割り当て全体**の object | 保存した object |
| `/get/data/selectable_speech_language_models` | なし | 言語 → モデル id の配列 |
| `/get/data/speech_server_state` | なし | `{"state", "reason", "models"}`（5 章） |
| `/get/data/selectable_speech_device_list` | なし | `["auto", "cpu"]` |
| `/get/data/selected_speech_device` | なし | `"auto"` か `"cpu"` |
| `/set/data/selected_speech_device` | `"auto"` か `"cpu"` | 保存した値。それ以外は `VALIDATION_CONFIG_VALUE_INVALID`（400、`data` は送った値） |

`/set/data/speech_language_models` は**全体を置き換える**（差分ではない）。1 言語を変えるときは、今の割り当てを `get` で取り、
その言語だけ変えて全体を送る。外すときはその言語を除いて送る。空の `{}` で全部外れる。

次のどれかを含むと、全体が拒否される（`VALIDATION_CONFIG_VALUE_INVALID`、400、`data` は送った値。保存済みの割り当ては変わらない）:
カタログに無いモデル id、speech.cpp 以外のモデル（Whisper・CTranslate2 の id）、そのモデルが認識できない言語
（`selectable_speech_language_models` に無い組み合わせ）、object 以外。**モデルが入っていなくても割り当てられる**（その後に UI がダウンロードを案内する）。

中止（`/run/cancel_weight_download`）・削除（`/delete/data/model`）・一覧（`/get/data/model_list`）は今のものがそのまま使える（id を送る）。
Whisper・CTranslate2 の id を `/run/download_speech_weight` に送っても、逆も、何も始まらない（ログに出るだけ）。

## 5. サーバーの状態（`speech_server_state`）

`{"state": "stopped" | "starting" | "ready" | "unavailable", "reason": null | "model_missing" | "start_failed" | "crashed", "models": {"<モデル id>": {"state": ..., "reason": ...}, ...}}`

`state` と `reason` は全体の値、`models` はモデルごとの値（下記）。例:

```json
{"state": "ready", "reason": null,
 "models": {"haas-ja-v1.0": {"state": "ready", "reason": null},
            "qwen3-asr-1.7b": {"state": "unavailable", "reason": "model_missing"}}}
```

| state | reason | 意味 |
|---|---|---|
| `stopped` | null | サーバーが動いていない（まだ要る発話が無い、割り当てが空、デバイスを変えた、終了後） |
| `starting` | null | サーバーを起動している。その間の発話は選んでいるエンジンが処理する |
| `ready` | null | サーバーが動いている |
| `unavailable` | `model_missing` | 割り当てたモデルが入っていない（下記の規則） |
| `unavailable` | `start_failed` | 起動できなかった |
| `unavailable` | `crashed` | 落ちたので起動し直したが、また落ちた |

遷移（`/run/speech_server_state` に、全体の `state` / `reason` **かモデルごとの値のどれかが変わったときだけ**同じ object が push される。取得は `/get/data/speech_server_state`）:

```
stopped --(割り当てた言語の発話が来た)--> starting --> ready
                                              \--> unavailable (start_failed)
ready --(落ちた)--> starting (1 回だけ起動し直す) --> ready か unavailable (crashed)
stopped --(発話が来たがモデルが無く、動いているサーバーも無い)--> unavailable (model_missing)
unavailable (model_missing) --(モデルが入って次の発話が来た)--> starting
任意 --(割り当てが空になる / デバイスを変える / 終了)--> stopped
```

### 複数のモデルがあるとき

speech.cpp のサーバーは 1 つのサーバーに認識モデルを 1 つしか載せられない（`speech serve` に 2 つ渡すと断られる）。
そこで**割り当てに出てくるモデルごとに 1 つずつサーバーを起動する**（そのモデルの言語の発話が最初に来たとき）。`state` はそれらをまとめた値:

- どれかが起動中なら `starting`。そうでなく 1 つでも動いていれば `ready`。
- 動いているものが無く、失敗したものがあれば `unavailable`（その `reason`。複数なら先に失敗したもの）。
- 動いているものが無く、`model_missing` の状態なら `unavailable / model_missing`。それ以外は `stopped`。
- **一部のモデルが入っていなくても**、他のサーバーが動いている（または起動中の）間は `state` も push も変わらない。
  入っていないのは `selectable_speech_weight_type_dict` で分かるので、UI は割り当てた各行の横に「未取得」を出す。

### モデルごとの値（`models`）

`models` には、**サーバーを持つモデルと、割り当て（`SPEECH_LANGUAGE_MODELS`）に出てくるモデルすべて**が入る（どちらでもないモデルは入らない）。
全体の `state` / `reason` は今までと同じ規則のまま（後方互換）。各モデルの値:

| そのモデルの状態 | `state` / `reason` |
|---|---|
| サーバーを起動している | `starting` / null |
| サーバーが動いている | `ready` / null |
| 起動できなかった / 落ちて再起動もだめだった | `unavailable` / `start_failed` または `crashed` |
| サーバーが無く、そのモデルの言語の発話が来たがモデルが入っていなかった | `unavailable` / `model_missing`（次の発話で入っていれば `starting` になる。割り当てが変わる・デバイスを変えると消える） |
| サーバーが無く、まだ発話が要っていない（割り当てやデバイスを変えた直後も） | `stopped` / null |

- 全体では `model_missing` は「動いているサーバーが無いとき」だけ出るが、`models` のほうは他のサーバーが動いていても、そのモデルの発話が要ったのにモデルが無ければ `unavailable / model_missing` になる。
  このため**全体が変わらなくても push が届く**（割り当てを変えて `models` の項目が増減したときも）。UI は `models` で各行の状態を出せる。
- 割り当てが空で、サーバーも無ければ `models` は `{}`。
  `model_missing` が出るのは「入っていないモデルの言語の発話が来て、動いているサーバーが 1 つも無い」ときだけ。
- 割り当てを変えると、割り当てに無くなったモデルのサーバーだけ止まる（残るサーバーは動き続ける）。
  失敗していた（`unavailable`）モデルは、割り当てを変えると次の発話でやり直す（外して付け直しても、別の割り当てを足しても効く）。
- デバイスを変えると全部止まり、次に必要になったときに新しいデバイスで起動する。
- **ログ**: `logs/speech_server_<モデル id>.log`（モデルごと）。

## 6. push

| エンドポイント | 中身 |
|---|---|
| `/run/download_progress_speech_weight` | `{"weight_type": "haas-ja-v1.0", "progress": 0〜1}`（モデル全体、1% ごとか 0.5 秒ごと） |
| `/run/downloaded_speech_weight` | `"haas-ja-v1.0"`（`selectable_speech_weight_type_dict` も true になっている） |
| `/run/error_speech_weight` | エラー応答（ダウンロードの失敗） |
| `/run/speech_server_state` | `{"state", "reason", "models"}`（5 章。全体かモデルごとのどれかが変わったとき） |
| `/run/error_speech_server` | エラー応答（speech.cpp が使えない。下記） |

```json
{"error_code": "WEIGHT_SPEECH_DOWNLOAD", "message": "speech.cpp weight download error", "data": null,
 "details": {"weight_type": "haas-ja-v1.0", "reason": "network"}, "category": "weight", "severity": "error"}
```

`reason` は `network` / `sha256` / `disk_space` / 無し（揃ったのに GGUF として読めなかった）。意味と UI の案は
`docs/model_catalog_ui_handover.md` の 3 章と同じ。中止したときは何も push しない。

### error_speech_server

```json
{"error_code": "TRANSCRIPTION_SPEECH_UNAVAILABLE", "message": "speech.cpp could not be used; the selected transcription engine is used instead",
 "data": null, "details": {"reason": "model_missing"}, "category": "transcription", "severity": "warning"}
```

HTTP の status は 400。`details.reason` は `speech_server_state` の `reason` と同じ。**使えない状態に入るたびに 1 回だけ**届く
（`unavailable` に入った 1 回。同じ状態の間は繰り返さない）。どの reason でも文字起こしは続いている（選んでいるエンジンで）。
トースト程度の通知でよい。

| reason | UI の案 |
|---|---|
| `model_missing` | モデルの取得を案内する（モデルが入ると、次の発話で自動的に起動する。設定をやり直さなくてよい） |
| `start_failed` | 「speech.cpp を起動できませんでした。選択中のエンジンで認識します」。デバイスを `cpu` にすると直ることがある（GPU のドライバー） |
| `crashed` | 同上 |

`start_failed`・`crashed` は、デバイスを変える・割り当てを変える・VRCT を再起動する、のどれかまで再挑戦しない。

## 7. 言語ごとの振り分け

- 振り分けは**発話ごと**に決まる。割り当てを変えても、デバイスを変えても、言語を変えても、マイク・スピーカーを止めて
  始め直す必要は無い（次の発話から効く）。VR キーボードのマイクも同じ。
- speech.cpp に行くのは「その発話の候補言語が**1 つだけ**で、その言語に割り当てがあり、そのモデルが入っていて、サーバーが `ready`」のときだけ。
  候補が複数（日本語＋英語など）のとき、割り当てのない言語、サーバーが起動中・失敗・モデル未取得のときは、選んでいるエンジン
  （Google・Whisper など）が今までどおり処理する。つまりこの設定が言語の選択を狭めることは無い。選んでいるエンジンの設定
  （`SELECTED_TRANSCRIPTION_ENGINE`）は変わらない。
- サーバーは**最初に必要になったときに裏で起動する**（起動中の発話は選んでいるエンジンが処理する）。VRCT の起動時には起動しない。
  起動に数秒〜数十秒（GPU は初回にカーネルのコンパイルが入る）。
- デバイス: `auto` は最初の GPU（Vulkan）、無ければ CPU。`cpu` は CPU のみ。スレッドは 4 固定（設定は無い）。
- **失敗したとき**: サーバーが落ちた・応答しないときは 1 回だけ起動し直す。起動し直しても（または最初の起動が）失敗したら、
  そのモデルは使えない状態（`unavailable`）にして `error_speech_server` を 1 回 push する。文字起こしは止めず、失敗した発話も
  含めて選んでいるエンジンが処理する。
- [ASR-stats] のログでは、speech.cpp が答えた言語の時間の後ろに `@speech.cpp:<モデル id>` が付く。

## 8. ライセンスの表示

- モデル（Haas-ja v1.0）: **Apache-2.0**（`license` に入っている）。表示だけ（同意は求めない）。
- speech.cpp 本体は MIT。同梱の表記は `_internal/licenses/speech-cpp/`（speech.cpp・ggml・cpp-httplib・miniaudio）。

## 9. 例

日本語を Haas-ja で認識する（モデルが入っていない状態から）:

```
→ /get/data/selectable_speech_language_models        ← {"Japanese": ["haas-ja-v1.0"]}
→ /run/download_speech_weight  "haas-ja-v1.0"          （進捗と完了は push）
→ /set/data/speech_language_models  {"Japanese": "haas-ja-v1.0"}   ← {"Japanese": "haas-ja-v1.0"}
  （割り当てた直後 → /run/speech_server_state {"state": "stopped", "reason": null, "models": {"haas-ja-v1.0": {"state": "stopped", "reason": null}}}
   日本語を話す   → /run/speech_server_state {"state": "starting", "reason": null, "models": {"haas-ja-v1.0": {"state": "starting", "reason": null}}}
                 → /run/speech_server_state {"state": "ready", "reason": null, "models": {"haas-ja-v1.0": {"state": "ready", "reason": null}}}）
→ /set/data/speech_language_models  {}                  ← {}   （割り当てを外す。push: stopped。削除できるようになる）
```

モデルを取る前に割り当てた場合、最初の日本語の発話で `error_speech_server`（`model_missing`）と
`speech_server_state` `{"state": "unavailable", "reason": "model_missing", "models": {"haas-ja-v1.0": {"state": "unavailable", "reason": "model_missing"}}}` が 1 回ずつ届く。モデルが入ったあとの次の発話で `starting` になる。

### ラベルの案

| 場所 | 日本語 | English |
|---|---|---|
| 見出し | 言語ごとの音声認識モデル（speech.cpp） | Speech model per language (speech.cpp) |
| 行 | 〈言語〉 … モデル: 〈未使用 / Haas-ja v1.0〉 | 〈Language〉 … Model: 〈None / Haas-ja v1.0〉 |
| 補足 | その言語だけを話す設定のとき、高速で精度の高いローカルの認識を使います。モデルのダウンロードが必要です（約 626 MB） | Used when that language is the only one to recognize: fast, accurate and local. Requires downloading the model (about 626 MB) |
| デバイス | speech.cpp の実行デバイス | Device for speech.cpp |
| デバイスの選択肢 | 自動（GPU があれば GPU） / CPU | Auto (GPU if available) / CPU |
| 状態 | 停止中 / 起動中 / 使用できます / 使えません | Stopped / Starting / Ready / Unavailable |
| 使用中の削除 | 音声認識で使用中のため削除できません | In use for speech recognition |
| モデル未取得のエラー | speech.cpp のモデルが未ダウンロードのため、選択中のエンジンで認識します | The speech.cpp model is not downloaded; the selected engine is used |
| 起動失敗・停止のエラー | speech.cpp を使えませんでした。選択中のエンジンで認識します | speech.cpp could not be used; the selected engine is used |

「その言語 1 つだけ」のときだけ効くことは、補足に書いておく（複数言語のときは今までのエンジン）。
