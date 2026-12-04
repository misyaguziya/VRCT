# VRCT のテレメトリーで集めるもの

VRCT（Rust 版）がアプリの改善のために送る匿名のデータの一覧です（2026-11-27 時点）。
送る項目を変えるときは、この文書・`native/README.md` の「テレメトリー」・公開用 README（`docs/readmes/README.*.md`）を同時に直します。

## 基本の方針

- **設定でいつでも OFF にできる。** OFF のときは何も送らず、未送信の分と集計も捨てる（初期値は ON）。
- **個人を特定できるものは送らない。** 会話の中身、名前、パス、機種名、ずっと同じ ID は送らない。
- **送り先は PostHog（US クラウド）。** 公式の `posthog` クレートで送る。プロジェクトキー（`phc_` で始まる）を埋め込んだ配布ビルドだけが送り、フォークやローカルのビルドは何も送らない。
- **利用人数は ID を使わずに数える。** 起動ごとに「その日・週・月で最初の起動か」の印を付ける。

## 送るイベント

### 1. `app_started`（起動のたび）

| 項目 | 内容 | 値の例 |
|---|---|---|
| `first_run` | 初めての起動（状態ファイルがまだ無い） | true / false |
| `first_today` | その日で最初の起動 | true / false |
| `first_this_week` | その週（ISO 週）で最初の起動 | true / false |
| `first_this_month` | その月で最初の起動 | true / false |
| `device` / `transcription_device` | 翻訳・文字起こしの計算デバイス | cpu / nvidia / amd |
| `vram` | GPU の専用メモリの段階（機種名は送らない） | none / <8 / 8-11 / 12+ |
| `translation_engine` | 翻訳エンジン | Google、DeepL_API など |
| `transcription_engine` | 文字起こしエンジン | Whisper、Google など |
| `ui_language` | 画面の言語 | ja、en など |
| `source_language` | 翻訳元の言語 | Japanese |
| `target_languages` | 有効な翻訳先の言語（カンマ区切り） | English,Korean |
| `whisper_weight` / `ctranslate2_weight` | Whisper・翻訳モデルの種類 | base、large-v3 など |
| `vr_overlay` | いずれかの VR 表示が有効か | on / off |
| `overlay_small` / `overlay_large` / `overlay_vr_panel` | 字幕ごとの ON/OFF | true / false |
| `vr_panel_form` | VR UI の字幕の形 | history / multi_line / single_line |
| `obs_browser_source` / `websocket_server` | OBS・WebSocket 連携の ON/OFF | true / false |
| `send_to_vrchat` | VRChat のチャットボックスへ送るか | true / false |
| `hint_words` | ヒント語を使っているか（有無だけ。中身は送らない） | true / false |

設定値は短いラベル（英数字・空白・`()-_.`、40 文字まで）だけを送り、それ以外は `unknown` にする。

### 2. `session_summary`（正常に終了した次の起動時に1回）

| 項目 | 内容 |
|---|---|
| `mic_count` / `speaker_count` / `ocr_count` / `chat_count` | 経路ごとの処理件数 |
| `*_translated` | そのうち訳が出た件数 |
| `*_translate_ms_p50` | 翻訳時間の中央値（ミリ秒） |
| `mic_asr_ms_p50` / `speaker_asr_ms_p50` | 文字起こし時間の中央値（ミリ秒） |
| `keyboard_count` | VR キーボードで送った・貼り付けた件数 |
| `startup_ms` | 起動にかかった時間（ミリ秒） |
| `session_minutes` | 使っていた時間（分） |

中央値は各系列の直近 500 件から出す。サンプルがない項目は送らない。

### 3. `error`（同じ内容は1日1回）

| 項目 | 内容 |
|---|---|
| `error_code` | エラーの種類（下の表） |
| `engine` | エンジン名（ある場合） |
| `reason` | 失敗の種類（ある場合） |
| `source` | mic / speaker、またはモデルの取得元 huggingface / hf-mirror（ある場合） |
| `stage` | どの処理の段階か（ある場合） |
| `weight_type` | モデルの種類（ある場合） |
| `location` | `PANIC` のときだけ。ソースのファイル名と行番号（例: `lib.rs:84`） |

| `error_code` | いつ |
|---|---|
| 画面に出るエラーの各コード | 認証の失敗、ポートが使えない、モデル取得の失敗（`reason`: network / disk_space / sha256 など）など |
| `TRANSLATION_FAILED` | 翻訳エンジンの失敗。`reason` はエラー文から推定（timeout / auth / rate_limit / server / network / other） |
| `ASR_ERROR` などの停止コード | 文字起こしが止まったとき |
| `TRANSCRIPTION_RECOGNITION_FAILED` | 文字起こしの一時的な失敗 |
| `UNCLEAN_EXIT` | 前回が正常に終了しなかった |
| `INIT_FAILED` | 初期化の失敗 |
| `PANIC` | 内部のクラッシュ |

詳細として送れるのは上の5つの項目の短いラベルだけで、エラー文やパスは送らない。

### すべてのイベントに付くもの

| 項目 | 付けるもの | 内容 |
|---|---|---|
| `$app_version` | VRCT | VRCT の版（例: 3.6.0-beta.2） |
| `distinct_id` | VRCT | セッションごとの乱数。1時間操作がないと作り直す |
| 時刻・イベントの ID | VRCT | 送った時刻と、イベントごとの乱数 |
| `$os` / `$os_version` | SDK | OS とビルド番号（例: Windows / 10.0.26300） |
| `$lib` / `$lib_version*` | SDK | 送信ライブラリの名前と版 |
| `$geoip_country_code` / `$geoip_country_name` | PostHog | 送信元の IP から推定した国だけ |

## 送らない・残さないもの

- メッセージ・会話の本文、音声、画面の内容
- ユーザー名、PC 名、ファイルのパス、GPU・マイクなどの機種名
- ヒント語・単語登録の中身、API キー、カスタム URL
- ずっと同じ ID（起動をまたいで同じ人だと分からない）
- 個人プロファイル（`process_person_profile: false`）
- IP アドレス（PostHog 側で捨てる）
- 国より細かい位置情報（都市・地域・郵便番号・緯度経度・タイムゾーン）

## PostHog 側の設定（プロジェクト「VRCT」）

アプリからは強制できないので、PostHog のプロジェクトで設定している。変えた場合はここを直す。

| 設定 | 値 | 目的 |
|---|---|---|
| Discard client IP data（`anonymize_ips`） | ON | IP アドレスを保存しない |
| 変換「GeoIP」（標準） | 無効 | 都市・緯度経度まで付くため使わない |
| 変換「GeoIP (country only)」（自作） | 有効 | IP から国（`$geoip_country_code` / `$geoip_country_name`）だけを付ける |
| autocapture・セッション録画 | 使わない | アプリから送っていない |

2026-11-27 にテストのイベントで、IP が残らないこと、位置情報が国だけになること、個人プロファイルが作られないことを確認した。
この設定より前に送ったテストの2件（`0.0.0-livetest`）には IP と緯度経度が残っている。個人プロファイルが無いため PostHog では消せず、そのまま残している。

## 件数の目安

1人1日あたり約4〜6件（起動のたびの `app_started` と `session_summary`、まれに `error`）。
毎日使う人が 1,500 人なら月に約 22 万件で、PostHog の無料枠（月 100 万件）に収まる。

## 実装の場所

- 送信・集計: `native/vrct-backend/src/telemetry.rs`
- `app_started` の項目: `native/vrct-backend/src/app/features.rs` の `telemetry_start_props`
- エラーの詳細: `native/vrct-backend/src/errors.rs`（エラー応答）、`app/pipeline.rs`（翻訳）、`app/audio.rs`（文字起こし）
- テスト: `native/vrct-backend/tests/telemetry.rs`（送る `$` 項目を完全一致で確認）
