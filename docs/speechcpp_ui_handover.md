# speech.cpp のモデル（GGUF）の UI の引き継ぎ資料

ローカルの音声認識エンジン speech.cpp を同梱するための**共通の土台のうち、モデルの取得・選択のバックエンドはできている**
（2026-12-01、`feature/speechcpp-foundation`）。UI はまだ無い。モデルの管理の作りは `docs/model_catalog_ui_handover.md`
と同じなので、先にそちらを読むこと。この資料は差分だけを書く。

設計の経緯は `docs/rust_next_design_2026-11-15.md` の P5 節。評価は `docs/p5_engine_eval_vrchat_2026-12-01.md`。

## 1. 何ができて、何がまだか

- できた: speech.cpp のモデルをカタログに足した（family `speech`）。入れる・中止・削除・選択は Whisper・CTranslate2 と同じ。
  speech.cpp 本体（`speech.exe` と `speech.dll`）は VRCT に同梱した（`_internal/speech/`）。
- まだ: **文字起こしのエンジンとして選ぶこと、音声を渡すこと、デバイス・スレッドの設定、UI**。今の文字起こしは何も変わらない。
- カタログに入っているのは今 1 つだけ（Haas-ja v1.0）。日本語の文字起こし用。

## 2. 今までと違うところ

- **自動では入れない**。Whisper・CTranslate2 は起動時にオンラインなら取るが、speech.cpp のモデルは起動時に取らない。
  ユーザーが押したときだけ `/run/download_speech_weight` で取る。起動時にすることは、入っているかの確認
  （`selectable_speech_weight_type_dict` の更新）だけ。
- 大きさは約 626 MiB（656,381,472 バイト、1 ファイル）。
- 「入っている」の確かめ方が違う: ファイルがカタログの大きさどおりにあり、先頭が `GGUF` であること
  （途中で切れたものは入っているとみなさない）。SHA-256 は取得のときだけ照合する。
- 言語表・トークナイザーは無い（`languages` なし）。

## 3. 起動時に一括で届く（2 件、新規）

他の設定とまとめて `/run/initialization_complete` に入る。`src-ui/logics/useReceiveRoutes.js` にはまだ受け手が無いので、
**UI を実装するときに足す**（足すまでは起動のたびに「未知のエンドポイント」で `console.error` が出る。
`model_catalog` のときと同じく、受け手が決まるまでは「Not Implemented」欄に `ns: null` の行を置いてもよい）。

| キー | 型 | 中身 |
|---|---|---|
| `/get/data/selectable_speech_weight_type_dict` | object | `{"haas-ja-v1.0": false}`。値は入っているか（起動時に確認した結果。取得が終わると true になる） |
| `/get/data/selected_speech_weight_type` | string | 選んでいるモデル。既定 `"haas-ja-v1.0"` |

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
- `in_use`: 選択が 1 つしか無いので、既定では最初から true。**この間は削除が `WEIGHT_IN_USE` で断られる**。
  エンジンの選択を作るときに、選んでいないときの扱い（削除できるか）を決める。

## 4. 叩けるもの

| エンドポイント | 送るもの | 応答 |
|---|---|---|
| `/run/download_speech_weight` | id（`"haas-ja-v1.0"`） | `true`（始めた。結果は push） |
| `/get/data/selected_speech_weight_type` | なし | id |
| `/set/data/selected_speech_weight_type` | id | 保存した id。カタログに無い id は `VALIDATION_CONFIG_VALUE_INVALID`（400、`data` は送った値） |
| `/get/data/selectable_speech_weight_type_dict` | なし | 3 章の dict |

中止（`/run/cancel_weight_download`）・削除（`/delete/data/model`）・一覧（`/get/data/model_list`）は今のものがそのまま使える（id を送る）。
Whisper・CTranslate2 の id を `/run/download_speech_weight` に送っても、逆も、何も始まらない（ログに出るだけ）。

エンドポイントの名前は Whisper の `selected_whisper_weight_type` に揃えた（`speech_weight_type` ではなく `selected_speech_weight_type`）。

## 5. push

| エンドポイント | 中身 |
|---|---|
| `/run/download_progress_speech_weight` | `{"weight_type": "haas-ja-v1.0", "progress": 0〜1}`（モデル全体、1% ごとか 0.5 秒ごと） |
| `/run/downloaded_speech_weight` | `"haas-ja-v1.0"`（`selectable_speech_weight_type_dict` も true になっている） |
| `/run/error_speech_weight` | エラー応答 |

```json
{"error_code": "WEIGHT_SPEECH_DOWNLOAD", "message": "speech.cpp weight download error", "data": null,
 "details": {"weight_type": "haas-ja-v1.0", "reason": "network"}, "category": "weight", "severity": "error"}
```

`reason` は `network` / `sha256` / `disk_space` / 無し（揃ったのに GGUF として読めなかった）。意味と UI の案は
`docs/model_catalog_ui_handover.md` の 3 章と同じ。中止したときは何も push しない。

## 6. ライセンスの表示

- モデル（Haas-ja v1.0）: **Apache-2.0**（`license` に入っている）。表示だけ（同意は求めない）。
- speech.cpp 本体は MIT。同梱の表記は `_internal/licenses/speech-cpp/`（speech.cpp・ggml・cpp-httplib・miniaudio）。
