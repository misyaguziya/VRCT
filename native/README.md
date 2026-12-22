# native/

Rust バックエンドのワークスペース（設計: `docs/rust_backend_design_2026-10-11.md`）。
`poc-oscquery` はワークスペースの外（単独でビルドする）。

Python 版のコードは削除した。基準データ（`testdata/`）は、削除の前に Python 版から書き出したもの。書き出したスクリプトは git の履歴にある（Python のコードが残っている最後のコミットは `6c68cfd6`。ただし配布用のデータは `c71c465d` で `native/data/` へ移したので、Python 版を動かすならその前の `051aed5d`）。契約テストの基準（`vrct-contract/baseline.json`）は Rust 版の確認済みの応答。

### 基準データの扱い（Python 版を消した後）

- 今の仕様は Rust 版。`testdata/` は「Python 版と同じに作った」証拠として残し、書き出し直さない（書き出し直すと、Rust で意図して変えた仕様が Python の仕様へ戻る）。
- Rust 側で挙動を意図して変えたときは、その分だけ `testdata/` の値を手で直し、コミットメッセージに理由を書く（例: 9c78ee27 の `config/checks.json`、VR UI の初期値）。
- Python 版の挙動を確かめたいときは、上のコミットのコードを読む（動かすなら別の worktree で）。
- 画面からの操作の回帰は契約テスト（下）で見る。

| 場所 | 中身 |
|---|---|
| `third_party.toml` | 同梱するネイティブ DLL（CTranslate2・onnxruntime・OpenBLAS・CUDA・ROCm・speech.cpp）と辞書・モデルの版と SHA-256 |
| `xtask/` | `cargo xtask fetch-native [--cuda \| --amd]` で DLL と CTranslate2 のヘッダーを `third_party/`（git 管理外）に置く |
| `vrct-contract/` | IPC の契約テスト。バックエンドを stdin / stdout だけで動かし、確認済みの応答 (`baseline.json`) と比べる |
| `vrct-ct2/` | CTranslate2（wheel の `ctranslate2.dll`）の受け口。C の shim と安全な Rust の型 |
| `vrct-whisper/` | faster-whisper 1.1.1 の `transcribe`（VRCT が通る経路）。メル特徴量は numpy と同じ計算 |
| `vrct-ocr/` | 吹き出し検出（YOLOX）と RapidOCR 3.9.2 の移植（OpenCV / numpy の該当処理、Clipper、bidi） |
| `vrct-backend/` | バックエンド本体。今は翻訳（NLLB / M2M100・LLM・DeepL・Web 翻訳の入口）、音訳（Sudachi + ヘボン式）、文字起こしの API、重みとトークナイザーの取得、ソフトの更新、テレメトリー、WebSocket・OBS のサーバー |
| `vrct-ime/` | VR キーボードの入力。日本語・中国語は librime（`rime.dll` を実行時に読み込む）、韓国語はハングルの合成、英語はそのまま。辞書は VR UI を初めて ON にしたときにバックエンドが取得する |
| `vrct-translator-engines/` | Web 翻訳（Google / Bing / Papago）。`bin/translator_engines.dll`（VRCT 専用ライセンスのバイナリ、ソースは非公開）を最初の翻訳で読み込む |
| `data/` | 配布に入れるデータ（翻訳設定・フォント・OCR のモデル・Sudachi のリソース）と、Python 版から書き出した表（エラーコード・設定のスキーマ・文字起こしの言語） |
| `reference/` | 照合用の文（`corpus/`）と、照合用の音声を作るスクリプト |
| `testdata/` | 基準データ（Python 版の出力）と照合用の音声・画像。音声と画像は合成したもの |

## ネイティブ DLL

```powershell
cd native
cargo xtask fetch-native          # CPU 版の分
cargo xtask fetch-native --cuda   # cuBLAS / cuDNN も (約 1.3 GB のダウンロード)
cargo xtask fetch-native --amd    # ROCm 版 CT2 と AMD 公式の BLAS・カーネルも

# AMD 版を組み立てる（exe は全版共通）
cargo xtask build-nllb --work <ビルド用フォルダー>
cargo build --release -p vrct-backend
cargo xtask stage-sidecar --out target\sidecar-stage-amd --release --amd
```

AMD 版は CPU 版の `_internal/` に `ct2-rocm/` を加える。中身は `ctranslate2.dll`、`hipblas.dll`、`rocsolver.dll`、`rocblas.dll`、`libhipblaslt.dll` と、DLL からの位置を保った `rocblas/library/`・`hipblaslt/library/`（RDNA3・3.5・4 用）。ライセンスは `_internal/licenses/ctranslate2-rocm/` と `_internal/licenses/rocm-libraries/` に置く。`--amd` と `--cuda` はどちらか一方を指定する。

サイドカーは起動直後に自身の環境変数 `AMD_COMGR_CACHE` を `0` にする。`ct2-rocm/ctranslate2.dll` があれば、System32 の HIP ランタイム（Adrenalin ドライバ）を確認して ROCm 版 CT2 を読み込む。失敗した場合は理由を `process.log` に記録し、共通の `_internal/ctranslate2.dll` で CPU を使う。

ROCm 版 CT2 を読み込むと、`ROCBLAS_TENSILE_LIBPATH` と `HIPBLASLT_TENSILE_LIBPATH` をそれぞれ exe からの相対パス `_internal\ct2-rocm\rocblas\library` と `_internal\ct2-rocm\hipblaslt\library` に設定する。両方に対応するカーネルがある Radeon だけを元の HIP デバイス番号で表示する。各 GPU の gfx 名と採否は `process.log` に記録し、該当する GPU がなければ CPU を使う。

版を上げるときは `third_party.toml` の `version` / `wheel` / `sha256`（PyPI の JSON の `digests.sha256`）を書き換え、取り直してビルドし、回帰テストを流す。

### nllb.cpp のビルドと検証用モデル

x64 の Visual Studio Developer PowerShell で CMake、Ninja、Vulkan SDK の `glslc` を使えるようにし、`VULKAN_SDK` を設定する。`find_package(SPIRV-Headers CONFIG)` に必要な CMake パッケージも SDK または `CMAKE_PREFIX_PATH` から見えるようにする。

`cargo xtask build-nllb --work <ビルド用フォルダー>` は `third_party.toml` に固定した nllb.cpp と ggml を SHA-256 で照合し、Release の Vulkan 版と CPU 専用版を作る。`stage-sidecar` は両方を `_internal/nllb/` に置き、ライセンスを `_internal/licenses/nllb-cpp/` に入れる。CPU 専用版は Vulkan ローダーがない場合にも起動できる。

モデルを試すには、[固定リビジョンの F32 GGUF](https://huggingface.co/JaydeepGupta/nllb-200-distilled-600M-GGUF/tree/eb4d39d703ff068fbee364b55890ed093ef6fe75) の `nllb-600M-f32.gguf` を取得する。サイズは 2,471,191,040 B、SHA-256 は `150f7eab66d6a7e469930a4ab66835277a0635868f6cc4d19b62723d6fe6aa5e`。`<ビルド用フォルダー>/cpu/bin/nllb-quantize.exe <F32> <出力 GGUF> q4_k_m` を実行し、生成物を配信用ルートの `local/nllb-200-distilled-600M-GGUF/resolve/7a2f48a6b513f28010bd58cde3c57d71cda1ed2d/nllb-600M-Q4_K_M.gguf` に置く。配信用ルートから `python -m http.server 18741 --bind 127.0.0.1` を実行すると、既存のモデル選択で取得できる。生成物のサイズと SHA-256 は `data/model_catalog.json` にある。

## 推論の照合（P1）

VRCT 自身の処理（翻訳のトークン化・ターゲット接頭辞・デコード、Whisper の抑制トークン・メル特徴量など）は、Python 版の基準（`testdata/`）と照合する。CT2 の翻訳結果と文字起こし結果は、各クレートの `tests/*-ct2-<ver>/` にある Rust 版の基準と照合する。重み・辞書・モデルは環境変数で場所を渡す（無ければそのテストは「SKIPPED」と出して飛ばす）。

```powershell
cd native
$env:VRCT_WEIGHTS_ROOTS = "<weights を置いたフォルダの親>;<M2M100 を置いた weights の親>"
$env:VRCT_SUDACHI_DICT = "<venv>\Lib\site-packages\sudachidict_full\resources\system.dic"
$env:VRCT_RAPIDOCR_MODELS = "<venv>\Lib\site-packages\rapidocr\models"
$env:VRCT_OCR_DATASET_REF = "<repo>\tmp\ocr-dataset-cpu.json"   # 実際のスクリーンショットの基準 (任意、リポジトリに置かない)
cargo test --release -p vrct-whisper -p vrct-ocr -p vrct-backend -- --nocapture
```

- `VRCT_TEST_CUDA=1` で `*-cuda.json` も比べる。cuBLAS / cuDNN（`fetch-native --cuda`）を PATH に入れておく。
- CT2 を更新したら、まず旧版の基準でテストを実行して差分を読む。出力を確認したら、両テストの `CT2` を `third_party.toml` の版に合わせ、`VRCT_TEST_ACCEPT=1` で再実行して基準を保存する（保存した回は失敗として終わる。Python 版の基準との差があると保存しない）。その後は変数を外して照合する。
- Python 版の基準を足す・作り直すときは、Python 版が残っているコミット（上）を別の worktree に出し、そこの `reference/export_*.py` を使う。音声は `reference/make_audio_corpus.ps1` で作る（声は PC で違うので、作り直したら基準も作り直す）。
- 数値の一致は AVX2 / FMA を持つ x64 CPU が前提（numpy・OpenBLAS が CPU で計算方法を変えるため）。

## 外部 API・ファイルの照合（P2）

Python 版が送った HTTP の要求を、送る直前（httpx / requests / urllib）で横取りして記録したもの（`testdata/{llm,deepl,transcription,update,weights,telemetry,obs}/`）と、Rust 版がローカルの模擬サーバーへ送った要求を比べる。外部へは何も送らない。

```powershell
cd native
cargo test -p vrct-backend -p vrct-translator-engines
```

- 基準の作り直しは P1 と同じく、Python 版が残っているコミットの `reference/export_*.py` で（記録の仕組みは `reference/http_capture.py`）。記録に秘密を残さない: `export_weights.py` は `HF_HUB_DISABLE_IMPLICIT_TOKEN=1` で動かし、鍵は偽物を使う。

## テレメトリー

送る項目と送らないもの、PostHog 側の設定の一覧は [docs/telemetry.md](../docs/telemetry.md)。

有効な場合に PostHog（US クラウド、`posthog` クレート）へ送るイベントは次の3種類。状態は `config.json` と同じ場所の `telemetry_state.json` に保存する。

- `app_started` は起動ごと。利用回数はその件数で、利用人数は ID を使わずに次の印で数える: `first_run`（状態ファイルがまだ無い: 初回のほか、状態ファイルを消した場合や、ずっと無効だった人が有効にした場合も含む）、`first_today`・`first_this_week`・`first_this_month`（その日・ISO 週・月で最初の起動。`telemetry_state.json` の `last_app_started_date` / `_week` / `_month` と比べる）。同じプロセスでテレメトリーを OFF から ON に戻したときも1件送る。v3.6.x は週・月の欄を保存しないので、v3.6.x と交互に使うと週・月の印が立ち直る。設定からは次を送る。
  - 計算デバイス（`device`、`transcription_device` は cpu / nvidia / amd）、VRAM の段階（`vram` は none / <8 / 8-11 / 12+、GiB 単位に丸めた専用メモリの最大値。内蔵 GPU は none か <8。機種名は送らない）。
  - 選択タブの `translation_engine`、`transcription_engine`（マイクのもの。以前の版との連続のため）、マイク・スピーカーそれぞれの音声認識のエンジンとモデル `mic_transcription_engine`・`mic_transcription_model`・`speaker_transcription_engine`・`speaker_transcription_model`（モデルは Whisper の重み・speech.cpp のモデル id・API のモデル名。Custom は `custom` に丸め、URL・モデル名・キーは送らない。Google は空）、`ui_language`、翻訳元 `source_language`、有効な翻訳先 `target_languages`（カンマ区切り）、`whisper_weight`、`ctranslate2_weight`。
  - 機能: `vr_overlay`（on / off）、`overlay_small`・`overlay_large`・`overlay_vr_panel`、`vr_panel_form`（history / multi_line / single_line）、`obs_browser_source`、`websocket_server`、`send_to_vrchat`、`hint_words`（ヒント語があるかだけ。中身は送らない）。
  - 設定値は短いラベル（英数字・空白・`()-_.`、40 文字まで）だけを送り、それ以外は `unknown` にする。
- `session_summary` は正常終了時に集計を保存し、次の有効な起動時に1回送る。mic / speaker / ocr / chat ごとの処理件数（`*_count`）、1件以上の訳が得られた件数（`*_translated`）、翻訳時間（`*_translate_ms_p50`）、mic / speaker の認識時間（`*_asr_ms_p50`）に、VR キーボードから送れた・貼り付けた件数 `keyboard_count`（チャットボックスへ送った分は `chat_count` にも入る）、初期化時間 `startup_ms` と利用時間 `session_minutes` を加える。中央値は各系列の直近500件を使い、サンプルがない項目は省く。
- `error` は `error_code` と詳細の値の組ごとに1日1回。詳細はラベルの `engine`・`model`・`reason`・`source`・`stage`・`weight_type` だけを送る（メッセージやパスは送らない）。
  - エラー応答・エラー push になる全コード（`errors::error_response` を通るもの。モデル取得の失敗は `weight_type`・`reason`・取得元 `source` 付き）。
  - 文字起こしの停止・失敗（`ASR_ERROR` などの停止コードと、一時的な失敗の `TRANSCRIPTION_RECOGNITION_FAILED`。`source` は mic / speaker、`stage`、その側の `engine` と `model`）。
  - 翻訳エンジンの失敗 `TRANSLATION_FAILED`（`engine` と、エラー文から推定した `reason`: timeout / auth / rate_limit / server / network / other。CTranslate2 への切り替えで訳が出た場合も送る）。
  - 前回の異常終了は `UNCLEAN_EXIT`（`/run/shutdown` を通らない終了: クラッシュのほか、kill や `/run/shutdown` を呼ばない閉じ方も含む）、初期化失敗は `INIT_FAILED`、panic は `PANIC`。panic の発生位置が分かる場合だけ、`location` にソースのファイル名と行番号を入れる。

無効化すると未送信のキューとセッション集計を破棄する。メッセージ本文、音声、フルパス、ユーザー名、機器のモデル名、IP アドレスをイベントに含めない。

匿名の送り方: `distinct_id` はセッションごとの乱数（1時間操作がないと作り直す）、`process_person_profile: false` で個人プロファイルを作らない。GeoIP は有効で、国だけを残す（2026-11-27 ユーザー決定）。PostHog プロジェクトの変換（Data pipelines → Transformations）で標準の GeoIP を無効にし、国（`$geoip_country_code` / `$geoip_country_name`）だけを付ける自作の変換「GeoIP (country only)」を有効にしている（2026-11-27、テスト送信で国以外の位置情報と `$ip` が残らないことを確認）。この設定はクライアントからは強制できない。SDK が付けるのは `$os`・`$os_version`（例: Windows / 10.0.26300）と `$lib`・`$lib_version*` だけ（テストで完全一致を確認）。PostHog が再送を求めたイベントと、通信・5xx で失敗したバッチは同じ uuid で再送し、401・402・400 は捨てる。送信元の IP はクライアントからは消せないので、PostHog のプロジェクト設定「Discard client IP data」を必ず有効にする。鍵は `phc_` で始まるプロジェクトキーをビルド時に `VRCT_TELEMETRY_APP_KEY` で埋め込み、鍵のないビルドは何も送らない。

## 契約テスト

Rust 版をいつもの UI と同じく stdin / stdout だけで動かし、確認済みの応答 `vrct-contract/baseline.json` と比べる
（画面からの操作の回帰テスト）。最初の 216 件は Python 版の応答と一致を確かめたもの、残りは Rust 版の応答を読んで
確かめたもの。

```powershell
cd native
cargo build --release -p vrct-contract
# 配布と同じ形 (exe の隣の _internal に DLL・データ・モデル・ライセンス) に並べる
# DLL・Sudachi の辞書・Silero・RapidOCR のモデルは third_party.toml から (fetch-native が SHA-256 を確かめて取る)
cargo xtask fetch-native
cargo xtask build-nllb --work <ビルド用フォルダー>
cargo xtask stage-sidecar --out target\sidecar-stage --release
.\target\release\vrct-contract.exe run --exe target\sidecar-stage\VRCT-sidecar.exe --weights <weights のフォルダ> --name rust --out target\contract\rust.json --against vrct-contract\baseline.json
```

- 差が無ければ終了コード 0。差があれば `DIFF` に、ケース名と基準・今回の応答が出る。
- 重みは CPU 版の `nllb-200-distilled-600M-ct2-int8` が要る（チャットの翻訳の結果を完全一致で比べる。CUDA 版では訳が変わりうる）。
- 挙動を意図して変えたときは、差が意図どおりか読んでから、基準を取り直す: `.\target\release\vrct-contract.exe accept target\contract\rust.json`（問題のある記録は受け付けない）。
- 基準には規則で比べるものだけが残る（`shape` の値は形を保って空にし、`status` の結果は捨てる）。デバイス名・GPU・トークンは入らないのでコミットしてよい。
- バックエンドは `target/contract-run/<name>/` にコピーして動かす（`config.json` やログはそこに書かれ、本物には触れない）。重みはジャンクションで本物を読む。
- 外部ネットワークは存在しないプロキシで止める（毎回同じ「オフライン」の起動になる）。API キーのケースは、通信できないときの判定を見る。
- テストの組は `vrct-contract/cases/*.toml`（ファイル名の順に、上から順に送る。状態は前のケースから続く）。
  - `rule` は `exact`（既定）/ `shape`（起動ごと・PC ごとに変わる値。空の一覧はどの一覧とも一致）/ `status`。
  - `expect_status` は毎回確かめる status。500 は「問題」として扱うが、`expect_status = 500` のケース（検証の例外を捕まえない handler。Python 版と同じ）は除く。
  - `pushes = true` のケースは、応答の前に届いた push（endpoint・status・結果）も完全一致で比べる。
- 機器・外部を動かすもの（録音の開始、更新のインストーラ、エクスプローラーを開く、VRChat へのチャット送信など）は入れない。チャットの送信は、先に VRChat への送信を OFF にしてから。
- 録音デバイス・計算デバイス・重みの有無・版は PC や時期で変わるので `shape` で比べる（どの PC でも同じ基準で回せる）。
