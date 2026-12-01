# speech.cpp（日本語の音声認識）の UI の引き継ぎ資料

ローカルの音声認識エンジン speech.cpp を同梱し、**日本語の音声認識を speech.cpp（Haas-ja）で行う**バックエンドができている
（2026-12-01、`feature/speechcpp-foundation`。モデルの取得・選択と、日本語の音声の振り分け）。UI はまだ無い。モデルの管理の作りは `docs/model_catalog_ui_handover.md`
と同じなので、先にそちらを読むこと。この資料は差分だけを書く。

設計の経緯は `docs/rust_next_design_2026-11-15.md` の P5 節。評価は `docs/p5_engine_eval_vrchat_2026-12-01.md`。

## 1. 何ができて、何がまだか

- できた: speech.cpp のモデルをカタログに足した（family `speech`）。入れる・中止・削除・選択は Whisper・CTranslate2 と同じ。
  speech.cpp 本体（`speech.exe` と `speech.dll`）は VRCT に同梱した（`_internal/speech/`）。
- できた（2 段目）: 設定 `SPEECH_JAPANESE`（ON のとき、日本語だけの音声を speech.cpp で文字起こしする）と、デバイスの選択
  `SELECTED_SPEECH_DEVICE`。エンジンの選択（Google・Whisper など）は変わらない。7 章に振る舞いをまとめた。
- まだ: **UI**。`SPEECH_JAPANESE` は既定 OFF なので、UI が無い間は今の文字起こしと何も変わらない。
- カタログに入っているのは今 1 つだけ（Haas-ja v1.0）。日本語の文字起こし用。

## 2. 今までと違うところ

- **自動では入れない**。Whisper・CTranslate2 は起動時にオンラインなら取るが、speech.cpp のモデルは起動時に取らない。
  ユーザーが押したときだけ `/run/download_speech_weight` で取る。起動時にすることは、入っているかの確認
  （`selectable_speech_weight_type_dict` の更新）だけ。
- 大きさは約 626 MiB（656,381,472 バイト、1 ファイル）。
- 「入っている」の確かめ方が違う: ファイルがカタログの大きさどおりにあり、先頭が `GGUF` であること
  （途中で切れたものは入っているとみなさない）。SHA-256 は取得のときだけ照合する。
- 言語表・トークナイザーは無い（`languages` なし）。

## 3. 起動時に一括で届く（5 件、新規）

他の設定とまとめて `/run/initialization_complete` に入る。`src-ui/logics/useReceiveRoutes.js` にはまだ受け手が無いので、
**UI を実装するときに足す**（足すまでは起動のたびに「未知のエンドポイント」で `console.error` が出る。
`model_catalog` のときと同じく、受け手が決まるまでは「Not Implemented」欄に `ns: null` の行を置いてもよい）。

| キー | 型 | 中身 |
|---|---|---|
| `/get/data/selectable_speech_weight_type_dict` | object | `{"haas-ja-v1.0": false}`。値は入っているか（起動時に確認した結果。取得が終わると true になる） |
| `/get/data/selected_speech_weight_type` | string | 選んでいるモデル。既定 `"haas-ja-v1.0"` |
| `/get/data/speech_japanese` | bool | 日本語の音声認識を speech.cpp で行うか。既定 `false` |
| `/get/data/selectable_speech_device_list` | list | `["auto", "cpu"]` |
| `/get/data/selected_speech_device` | string | 選んでいるデバイス。既定 `"auto"` |

`/get/data/model_catalog` と `/get/data/model_list` には、speech.cpp のモデルも入る。

```json
{"id": "haas-ja-v1.0", "family": "speech", "size": 656381472, "license": "Apache-2.0",
 "repo": "sakasegawa/Haas-ja-v1.0-GGUF"}
```

```json
{"id": "haas-ja-v1.0", "family": "speech", "bytes": 0, "installed": false,
 "partial": false, "in_use": true, "downloading": false}
```

- `family`: 新しく `speech`（speech.cpp のモデル）が増えた。UI は「文字起こし（Whisper）」「翻訳」と分けて出す。
- `in_use`: speech.cpp のモデルは**設定 `SPEECH_JAPANESE` が ON の間だけ** true（選択は 1 つしか無く常に選ばれているので、
  選択では決めない）。**ON の間は削除が `WEIGHT_IN_USE` で断られる**。OFF なら削除できる（Whisper・CTranslate2 は今までどおり、選択中は断る）。
  UI は、ON の間は削除ボタンを無効にして「日本語の音声認識で使用中」と出すとよい。

## 4. 叩けるもの

| エンドポイント | 送るもの | 応答 |
|---|---|---|
| `/run/download_speech_weight` | id（`"haas-ja-v1.0"`） | `true`（始めた。結果は push） |
| `/get/data/selected_speech_weight_type` | なし | id |
| `/set/data/selected_speech_weight_type` | id | 保存した id。カタログに無い id は `VALIDATION_CONFIG_VALUE_INVALID`（400、`data` は送った値） |
| `/get/data/selectable_speech_weight_type_dict` | なし | 3 章の dict |
| `/get/data/speech_japanese` | なし | bool |
| `/set/enable/speech_japanese` | なし | `true`（保存した値） |
| `/set/disable/speech_japanese` | なし | `false` |
| `/get/data/selectable_speech_device_list` | なし | `["auto", "cpu"]` |
| `/get/data/selected_speech_device` | なし | `"auto"` か `"cpu"` |
| `/set/data/selected_speech_device` | `"auto"` か `"cpu"` | 保存した値。それ以外は `VALIDATION_CONFIG_VALUE_INVALID`（400、`data` は送った値） |

中止（`/run/cancel_weight_download`）・削除（`/delete/data/model`）・一覧（`/get/data/model_list`）は今のものがそのまま使える（id を送る）。
Whisper・CTranslate2 の id を `/run/download_speech_weight` に送っても、逆も、何も始まらない（ログに出るだけ）。

エンドポイントの名前は Whisper の `selected_whisper_weight_type` に揃えた（`speech_weight_type` ではなく `selected_speech_weight_type`）。

## 5. push

| エンドポイント | 中身 |
|---|---|
| `/run/download_progress_speech_weight` | `{"weight_type": "haas-ja-v1.0", "progress": 0〜1}`（モデル全体、1% ごとか 0.5 秒ごと） |
| `/run/downloaded_speech_weight` | `"haas-ja-v1.0"`（`selectable_speech_weight_type_dict` も true になっている） |
| `/run/error_speech_weight` | エラー応答 |
| `/run/error_speech_japanese` | エラー応答（speech.cpp が使えない。下記） |

```json
{"error_code": "WEIGHT_SPEECH_DOWNLOAD", "message": "speech.cpp weight download error", "data": null,
 "details": {"weight_type": "haas-ja-v1.0", "reason": "network"}, "category": "weight", "severity": "error"}
```

`reason` は `network` / `sha256` / `disk_space` / 無し（揃ったのに GGUF として読めなかった）。意味と UI の案は
`docs/model_catalog_ui_handover.md` の 3 章と同じ。中止したときは何も push しない。

## 6. ライセンスの表示

- モデル（Haas-ja v1.0）: **Apache-2.0**（`license` に入っている）。表示だけ（同意は求めない）。
- speech.cpp 本体は MIT。同梱の表記は `_internal/licenses/speech-cpp/`（speech.cpp・ggml・cpp-httplib・miniaudio）。

## 7. 日本語の音声認識の振り分け（`SPEECH_JAPANESE`）

- 振り分けは**発話ごと**に決まる。ON にしても OFF にしても、デバイスを変えても、言語を変えても、マイク・スピーカーを止めて
  始め直す必要は無い（次の発話から効く）。VR キーボードのマイクも同じ。
- speech.cpp に行くのは「その発話の候補言語が**日本語 1 つだけ**」のときだけ。日本語＋英語のように複数のとき、
  日本語以外のときは、選んでいるエンジン（Google・Whisper など）が今までどおり処理する。つまりこの設定が言語の選択を
  狭めることは無い。選んでいるエンジンの設定（`SELECTED_TRANSCRIPTION_ENGINE`）は変わらない。
- **モデルを入れていないと効かない**。ON にはできる（モデルが無くても `true` を返す）。入っていなければ選んでいるエンジンのまま動き、
  `/run/error_speech_japanese` が 1 回届く（`details.reason` は `model_missing`）。UI は ON のときにモデルが無ければ
  ダウンロードを案内する。入れた後は ON のままで効く（OFF/ON し直さなくてよい）。
- speech.cpp のサーバーは**最初に必要になったときに裏で起動する**（起動中の発話は選んでいるエンジンが処理する）。VRCT の起動時には
  起動しない。起動に数秒〜数十秒（GPU は初回にカーネルのコンパイルが入る）。OFF にする、デバイスを変える、モデル
  （`selected_speech_weight_type`）を変える、VRCT を終える、のどれかで止まり、次に必要になったときに新しい設定で起動し直す。
- デバイス: `auto` は最初の GPU（Vulkan）、無ければ CPU。`cpu` は CPU のみ。スレッドは 4 固定（設定は無い）。
- **失敗したとき**: サーバーが落ちた・応答しないときは 1 回だけ起動し直す。起動し直しても（または最初の起動が）失敗したら、
  その ON の間は speech.cpp を使えない状態にして、`/run/error_speech_japanese` を **1 回だけ** push する。文字起こしは止めず、
  失敗した発話も含めて選んでいるエンジンが処理する。OFF → ON で状態が戻る（デバイス・モデルを変えても戻る）。

### error_speech_japanese

```json
{"error_code": "TRANSCRIPTION_SPEECH_UNAVAILABLE", "message": "speech.cpp could not be used; the selected transcription engine is used instead",
 "data": null, "details": {"reason": "model_missing"}, "category": "transcription", "severity": "warning"}
```

HTTP の status は 400。`details.reason`:

| reason | 意味 | UI の案 |
|---|---|---|
| `model_missing` | ON だがモデルが入っていない | モデルの取得を案内する |
| `start_failed` | speech.cpp を起動できなかった | 「speech.cpp を起動できませんでした。選択中のエンジンで認識します」。デバイスを `cpu` にすると直ることがある（GPU のドライバー）。ログは `logs/speech_server.log` |
| `crashed` | 落ちたので起動し直したが、また落ちた | 同上 |

どれも文字起こしは続いている（選んでいるエンジンで）。トースト程度の通知でよい。ON のスイッチは ON のままでよい
（OFF → ON で再挑戦できる）。

### ラベルの案

| 場所 | 日本語 | English |
|---|---|---|
| スイッチ | 日本語の音声認識を speech.cpp (Haas-ja) で行う | Recognize Japanese speech with speech.cpp (Haas-ja) |
| 補足 | 日本語だけを話す設定のとき、高速で精度の高いローカルの認識を使います。モデルのダウンロードが必要です（約 626 MB） | Used when Japanese is the only language to recognize: fast, accurate and local. Requires downloading the model (about 626 MB) |
| デバイス | speech.cpp の実行デバイス | Device for speech.cpp |
| デバイスの選択肢 | 自動（GPU があれば GPU） / CPU | Auto (GPU if available) / CPU |
| 使用中の削除 | 日本語の音声認識で使用中のため削除できません | In use for Japanese speech recognition |
| モデル未取得のエラー | speech.cpp のモデルが未ダウンロードのため、選択中のエンジンで認識します | The speech.cpp model is not downloaded; the selected engine is used |
| 起動失敗・停止のエラー | speech.cpp を使えませんでした。選択中のエンジンで認識します | speech.cpp could not be used; the selected engine is used |

「日本語だけ」のときだけ効くことは、補足に書いておく（複数言語のときは今までのエンジン）。
