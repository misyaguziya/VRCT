# speech.cpp（言語ごとの音声認識）の UI の引き継ぎ資料

VRCT は speech.cpp v0.18.1 を同梱し、以下の7モデルをカタログに収録している。本資料の言語ごとの割り当て手順と API 例は、2026-12-09 時点の `rust-full-backend` の仕様に基づく。

モデル管理の共通仕様は[モデルカタログの引き継ぎ資料](model_catalog_ui_handover.md)、採用までの調査は[設計資料の P5 節](rust_next_design_2026-11-15.md)と[音声認識の比較結果](p5_engine_eval_vrchat_2026-12-01.md)を参照。

## 1. 対応モデルと設定手順

| モデル | カタログ ID | VRCT で割り当てられる言語 | ダウンロード容量 | VRAM 増分の目安 |
|---|---|---|---|---|
| Haas-ja v1.0 | `haas-ja-v1.0` | 日本語 | 約 626 MiB | — |
| Qwen3-ASR 1.7B | `qwen3-asr-1.7b` | 日本語・英語を含む 28 言語 | 約 2.18 GB | — |
| Cohere Transcribe 2.0 Q8_0 | `cohere-transcribe-2.0` | 日本語・英語を含む 14 言語 | 約 2.29 GB | 約 2.9 GB |
| Cohere Transcribe 2.0 Q4_K | `cohere-transcribe-2.0-q4k` | 日本語・英語を含む 14 言語 | 約 1.22 GB | 約 1.8 GB |
| Cohere Transcribe 2.0 Nano Q8_0 | `cohere-transcribe-2.0-nano` | 日本語・英語を含む 14 言語 | 約 493 MB | 約 1.0 GB |
| Kanaria v1.0 | `kanaria-v1.0` | 日本語 | 約 282 MB | — |
| KLab-ASR v1.0 | `klab-asr-v1.0` | 日本語 | 約 653 MB | — |

Kanaria は発話の前後にそれぞれ 320 ms の無音を加える。10 ms の無音を送った場合も、文字列が空の正常応答が返る。

VRAM は `docs/p5_engine_eval_cohere_2026-12-09.md` で測った、モデル起動直前との差分の目安。

Cohere の対応言語は Arabic、German、Greek、English、Spanish、French、Italian、Japanese、Korean、Dutch、Polish、Portuguese、Vietnamese、Chinese Simplified。短い発話の精度を保つため、割り当て先の言語をリクエストに送る。

1. **設定 → 音声認識 →「言語ごとの認識エンジン（speech.cpp）」** を開く。現在のプリセットで使う言語や割り当て済みの言語が表示される。他の対応言語は「言語を追加」で表示できる。
2. 言語の行でモデルを選ぶ。例えば日本語には Haas-ja、英語には Qwen を割り当てられる。取得済みならその場で割り当て、未取得ならダウンロード完了後に割り当てる。中止・失敗した場合は元の割り当てが残る。
3. マイクでは「あなたの言語」、スピーカーでは「相手の言語」を確認する。対象の言語が唯一の候補のとき、最初の発話でモデルの起動が始まる。言語の行に「使用できます」と表示されてから、その後の発話をモデルが認識する。
4. 割り当てを外すには、その言語の行で「（上で選んだエンジン）」の選択肢に戻す。モデルの取得・中止・削除は **設定 → モデル →「speech.cpp のモデル」** で行える。音声認識タブの「speech.cpp のモデル」行からもモデルタブを開ける。

## 2. モデルの取得と配置

- speech.cpp 本体（`speech.exe`・`speech.dll` と、`speech.exe` が隣から読み込む ggml の DLL 一式）は `_internal/speech/` に同梱する。モデルは各 1 ファイルの GGUF で、ユーザーが取得を指示したときに `/run/download_speech_weight` でダウンロードする。起動時は取得状況を確認する。
- 「入っている」の確かめ方が違う: ファイルがカタログの大きさどおりにあり、先頭が `GGUF` であること
  （途中で切れたものは入っているとみなさない）。SHA-256 は取得のときだけ照合する。
- 言語表・トークナイザーは無い。代わりにカタログの `languages` が、そのモデルが認識できる言語（VRCT の言語名）。

## 3. 起動時に一括で届く（6 件）

他の設定とまとめて `/run/initialization_complete` に入る。フロント側の受信設定は [ui_config_setter.js](../src-ui/logics/configs/config_page_setter/ui_config_setter.js) の `Transcription` にある。

| キー | 型 | 中身 |
|---|---|---|
| `/get/data/selectable_speech_weight_type_dict` | object | 両方とも未取得の場合は `{"haas-ja-v1.0": false, "qwen3-asr-1.7b": false}`。取得したモデルは true になる |
| `/get/data/speech_language_models` | object | 言語 → モデル id の割り当て。既定 `{}`。例 `{"Japanese": "haas-ja-v1.0"}` |
| `/get/data/selectable_speech_language_models` | object | 言語 → 対応モデル id の配列（カタログ順）。抜粋 `{"Japanese": ["haas-ja-v1.0", "qwen3-asr-1.7b"], "English": ["qwen3-asr-1.7b"]}` |
| `/get/data/speech_server_state` | object | サーバーの状態（5 章）。割り当てが空の起動直後は `{"state": "stopped", "reason": null, "models": {}}`。保存済みの割り当てがあれば、そのモデルも `stopped` で入る |
| `/get/data/selectable_speech_device_list` | list | `["auto", "cpu"]` |
| `/get/data/selected_speech_device` | string | 選んでいるデバイス。既定 `"auto"` |

`selectable_speech_language_models` はカタログ全体から作る。UI は `selectable_speech_weight_type_dict` と組み合わせて取得済みを先に並べ、未取得の選択肢に容量と「選ぶと取得」を表示する。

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
- カタログの `takes_language` はバックエンド内部の項目。認識リクエストには、Qwen では割り当てた言語を指定し、Haas-ja では言語指定を省く。
- `family`: 新しく `speech`（speech.cpp のモデル）。UI は「文字起こし（Whisper）」「翻訳」と分けて出す。
- `in_use`: speech.cpp のモデルは、`SPEECH_LANGUAGE_MODELS` のどれかの言語に割り当てられている間だけ true。
  **その間は削除が `WEIGHT_IN_USE` で断られる**。割り当てを外せば削除できる（Whisper・CTranslate2 は今までどおり、選択中は断る）。
  モデルタブには割り当て先の言語が表示される。削除するには、そのモデルを使っているすべての言語の割り当てを外す。

## 4. 取得・設定の API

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
（`selectable_speech_language_models` に無い組み合わせ）、object 以外。**API は未取得モデルの割り当ても受け付ける**。音声認識タブから選ぶ場合は、取得が完了してから割り当てを送る。

中止（`/run/cancel_weight_download`）と削除（`/delete/data/model`）にはモデル id を送る。一覧は `/get/data/model_list` で取得する。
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
- 動いているものが無く、失敗したものがあれば `unavailable`。各モデルの失敗理由は `models` で確認する。
- 動いているものが無く、`model_missing` の状態なら `unavailable / model_missing`。それ以外は `stopped`。
- 例えば Haas-ja が稼働中に、未取得の Qwen を割り当てた英語の発話が来ると、全体は `ready` のまま、Qwen の値が `unavailable / model_missing` に変わる。この変化も push される。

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

`reason` は `network` / `sha256` / `disk_space` / 無し（揃ったのに GGUF として読めなかった）。モデルの行には理由に応じたエラーが表示される。ユーザーが取得を中止した場合、完了・失敗の push は届かない。

### error_speech_server

```json
{"error_code": "TRANSCRIPTION_SPEECH_UNAVAILABLE", "message": "speech.cpp could not be used; the selected transcription engine is used instead",
 "data": null, "details": {"reason": "model_missing"}, "category": "transcription", "severity": "warning"}
```

エラー応答の status は 400。UI は `details.reason` に対応する通知を表示し、選択中のエンジンで文字起こしを続ける。
未取得（`model_missing`）の通知は、そのモデルが必要になり、起動中・稼働中のサーバーがないときに 1 回届く。起動失敗とクラッシュの通知は該当モデルごとに届く。

| reason | 確認すること |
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

## 8. ライセンス

- Haas-ja v1.0 と Qwen3-ASR 1.7B はいずれもカタログの `license` が **Apache-2.0**。モデル取得時の同意操作はない。
- speech.cpp 本体は MIT。同梱の表記は `_internal/licenses/speech-cpp/`（speech.cpp・ggml・cpp-httplib・miniaudio）。

## 9. API の使用例

日本語に Haas-ja、英語に Qwen を割り当てる例。既存の割り当てがある場合は、それも含めて送る。

```text
/run/download_speech_weight  "haas-ja-v1.0"
/run/download_speech_weight  "qwen3-asr-1.7b"
```

各モデルの `/run/downloaded_speech_weight` を受信したら、`/set/data/speech_language_models` に割り当てを送る。

```json
{"Japanese": "haas-ja-v1.0", "English": "qwen3-asr-1.7b"}
```

英語だけを認識する設定で発話すると、`/run/speech_server_state` の `models["qwen3-asr-1.7b"].state` が `starting`、続いて `ready` になる。その後の英語の発話は、`[ASR-stats]` の `@speech.cpp:qwen3-asr-1.7b` で確認できる。
