# Rust 版の残タスク一覧（2026-11-26、Codex への引き継ぎ）

Rust 化（`rust-full-backend`）で、まだ手を付けていない／完了していないものをまとめる。
詳細な設計と経緯は `docs/rust_next_design_2026-11-15.md`（以下「次期設計書」）、実機の確認項目は
`docs/rust_next_device_checklist.md`、作業規則と検証コマンドは `AGENTS.md` と `native/README.md`。

## 前提

- ブランチ: `rust-full-backend`（HEAD 909f0855）。worktree は `.claude/worktrees/rust-vr-ui-text-scale`。
  本体の checkout（`D:/WORKSPACE/WORK/VRChatProject/VRCT`）は master なので、そこで作業・ビルドしない。
- `origin/rust-full-backend` より 25 コミット先行、**未 push**。push・マージ・リリースはユーザーの指示があるまでしない。
- 取り込み済みのブランチ: `claude/rust-p3-amd-spike`（AMD 版）、`feature/rust-telemetry-usage`、P4 のモデルカタログ、issue #124。
- 完了条件（AGENTS.md）: `cargo clippy --workspace --all-targets -- -D warnings`、変更した crate の `cargo test --release`、
  契約テスト（`vrct-contract`、無ければ BLOCKED と報告）、UI を触ったら `npm run vite-build`、独立レビュー。
  実機・GPU・外部回線が要るものは「未確認」と書いて返す。
- UI（`src-ui`）のデザイン・実装は別の設計者の担当。Codex はバックエンド（endpoint）と引き継ぎ文書までにする。仮の UI を作らない。

## 1. 実装が残っているもの（Codex が着手できる）

| # | 内容 | 状態・参照 | 備考 |
|---|---|---|---|
| 1 | OCR の行のつなぎ方の残り: 折り返した行どうしの空白が ASCII のときだけで、キリル文字・ハングルは行の境目で単語がつながる | 次期設計書 P6「評価の結果」の「残り」。`ocr_pipeline::merge_lines` | 909f0855 の続き。評価スクリプトで CER と見た目を確認 |
| 2 | OCR: アラビア語（右から左）が枠に分かれたとき、行の中を左から並べてしまう | 同上 | 評価の組にアラビア語が無い。素材を足すところから |
| 3 | 16 kHz への変換を `rubato` に載せ替える | `docs/p5_capture_eval_2026-11-22.md`「48 kHz の声でのアンチエイリアス」 | **低優先・保留扱い**。効果が小さいので今は ratecv のまま（2026-11-25 判断）。着手前にユーザー確認 |

### 1-A. テレメトリーを Aptabase から PostHog へ移す（2026-11-26 追加、ユーザー決定）

**2026-11-27 実装済み**: `posthog` クレートで US クラウドへ送信、GeoIP は国だけ（PostHog の自作変換「GeoIP (country only)」、IP は破棄。2026-11-27 設定・確認済み）、実送信で Activity に届くことを確認。
あわせてイベントを拡張（起動ごとの `app_started` と first_* の印で利用人数、機能・言語・モデル・VRAM 段階、エラー詳細）。
詳細は `native/README.md` の「テレメトリー」。残りはユーザー作業: GitHub secrets（`TELEMETRY_KEY_STABLE` / `TELEMETRY_KEY_BETA` に同じ `phc_` キー）と
（PostHog 側の IP 破棄と国だけの GeoIP は設定済み）。実機では DXGI 列挙の起動時間への影響を確認する。以下は着手時のメモ。

理由: PostHog は月 100 万イベントまで無料。匿名性は設定を正しく行えば運用できるとユーザーが判断した。
外部サービスの現在の仕様が関係するので、着手前に PostHog の公式ドキュメントで送信 API・匿名化の設定を確かめる。

触る場所（Aptabase を使っている箇所）:

| 場所 | 内容 |
|---|---|
| `native/vrct-backend/src/telemetry.rs` | 送信先（キーの `A-EU` / `A-US` から `eu/us.aptabase.com` を選ぶ部分）、送信の形（`sdkVersion: aptabase-python@0.1.0` を含む本文）、`app_key` |
| `native/vrct-backend/tests/telemetry.rs`・`native/testdata/telemetry/telemetry.json` | 送信内容の基準データ。PostHog の形で作り直す |
| `.github/workflows/release.yml` 49〜61 行 | `TELEMETRY_KEY_STABLE` / `TELEMETRY_KEY_BETA` → `VRCT_TELEMETRY_APP_KEY`（ビルド時に `option_env!` で埋め込み）。PostHog のプロジェクトキー（と送信先ホスト）に置き換える。secrets の登録はユーザーが行う |
| `native/README.md` 82 行付近 | 送るイベントの説明 |
| `docs/readmes/README.*.md`（ja/en/ko/zh-Hant） | Aptabase の名前・プライバシーポリシーのリンク |
| `locales/*.yml` の `aptabase_privacy_policy_label`、`src-ui/.../others/Others.jsx` 275〜276 行 | 設定画面のリンク。**UI は別設計者の担当**なので、キー名・URL の差し替え案を引き継ぎ文書にするか、ユーザーに確認してから最小の差し替えだけ行う |

守ること（匿名性）:

- 送るイベントと項目は今と同じ（起動・エラー・前回セッションの要約、および `feature/rust-telemetry-usage` で足した利用状況・性能・安定性）。項目を増やさない。
- `distinct_id` は今の匿名の識別子（`telemetry_state.json`）を使い、ユーザー名・PC 名・デバイス名・パスを入れない。
- PostHog 側の個人化を切る: `$process_person_profile: false`（個人プロファイルを作らない）、IP を保存しない（`$ip` を送らない＋プロジェクト設定の「Discard client IP data」）。GeoIP は国・地域を見るために有効にする（2026-11-27 ユーザー決定）。自動収集（autocapture・セッション録画）は使わない。**SDK は公式の `posthog` クレートを使う（2026-11-26 ユーザー決定）**。送信だけに使い、キューと送信スレッドは今のものを残す。
- 送信先は EU / US のどちらかを決めて固定（ユーザーに確認）。キーが無いビルド（fork・ローカル）は今と同じく何も送らない。
- テレメトリー OFF のときは送らない・溜めない、の今の挙動を保つ。

確認: `cargo test --release -p vrct-backend`（telemetry の基準データ更新を含む）、clippy `-D warnings`。
実送信は PostHog のプロジェクトとキーが要るので、ユーザーの環境で 1 回送って Events 画面と「IP・個人プロファイルが記録されていないこと」を確かめるまで未確認とする。
これに伴い、下の 3 の「テレメトリー拡張の実送信の確認」は PostHog での確認に置き換わる。

## 2. 方針は決まっているが、着手の時期がユーザー判断待ちのもの

| # | 内容 | 参照 |
|---|---|---|
| 4 | P2.5 段階 3: small / large 字幕の廃止の版で、今の設定（位置・大きさ・秒数・不透明度・ロック）を VR UI の字幕の形へ移す（small → 1 行、large → 複数行、幅は large のみ 0.25 倍） | 次期設計書 P2.5「移し方」 |
| 5 | P2.5 段階 4: small / large の endpoint・設定・画像描画（`image.rs`）を消す。デスクトップの設定画面は引き継ぎ文書で渡す。endpoint の削除なので `useReceiveRoutes.js`・`baseline.json`・付録の endpoint 表も同時に | 同上。廃止時期は未定 |
| 6 | サイドカーをやめる全体移行（バックエンドを Tauri と同じプロセスへ） | 次期設計書 P2.5「サイドカーをやめる移行で行うこと」 |
| 7 | 6 と同時に、VR 画面の描き方を MSKB 方式（窓なし WebView2 の CompositionController → Windows.UI.Composition の visual を撮る）に変える。それまでは「SteamVR に一度つながったら窓を作り、VR UI を OFF にするまで残す」折衷のまま | 同上 |

## 3. リリースまでの作業（ユーザーの指示があるまで実行しない）

| # | 内容 |
|---|---|
| 8 | `rust-full-backend` の push |
| 9 | beta タグでの CI ビルド（CPU / CUDA / AMD の 3 エディション）と配布物の確認 |
| 10 | インストーラーの上書きインストール（既存の Python 版・v3.6.x からの更新）の確認 |
| 11 | beta → stable → develop への合流。develop と master は版の管理が別（develop=beta、master=stable）なので混ぜない |
| 12 | テレメトリー: ローカルからの実送信は確認済み（2026-11-27）。CI の secrets を PostHog のキーに差し替え、配布ビルドで IP・個人プロファイルが残らないことを確認する |

## 4. 実機・実回線での確認が残っているもの（Codex では実行できない。手順だけ整える）

一覧は `docs/rust_next_device_checklist.md` の未チェック項目すべて。大きな塊は次のとおり。

- P0: システムのプロキシ設定下でのインストーラ取得（#124）、アンインストールで `ime` フォルダが残らないこと。
- P1: 文字起こし API の回線断（5 回連続失敗で停止、401/403/429 は 1 回で停止、回線復帰で継続）（#127）。
- P2: VR UI の入力（指している間 VRChat に入力が届かない、振動、SteamVR 強制終了からの復帰、貼り付け先のアプリ名、
  日本語ユーザー名での librime、書記素単位の操作）、辞書取得のタイミング、表示倍率 125% / 150% と複数モニター、候補の帯の操作。
- P2.5: 字幕の形（履歴 / 複数行 / 1 行）の切り替え・見た目・A−/A＋・消える秒数・ロック・長押しでの呼び戻し。
- P3（AMD）: RDNA4・RX 7800 XT の製品版、VRChat と同時・長時間の動作。
- P4（モデルカタログ）: huggingface.co / hf-mirror.com からの実取得、途中で切っての再開（206）、プロキシ・中国の回線、
  3.3B の取得と照合時間、ウイルス対策ソフト下での名前の付け替え、空き容量不足の通知、既存の weights で取り直しが起きないこと、削除。
- 音声: 音量方式の 3 秒ごとの文切れ修正（a100e0f7 / f7fccf9b）の実機確認、ステレオマイク（Rust はモノラル化しているが実機未確認）。

## 5. 未決の確認事項（ユーザーに聞く）

次期設計書「残っている確認」より。

1. CPU だけで使っている利用者の割合がテレメトリーで分かるか（おすすめのモデルを決める材料）。
2. YomiToku・Indra のライセンス確認を誰が行うか（P6 では採用しなかったので、現時点では不要の可能性が高い）。
3. small / large 廃止の版（上の 4・5）。

## 6. 終わったもの・やめたもの（再着手しない）

- P0〜P4 の実装、P5 の評価（llama.cpp・speech.cpp の追加は 2026-11-19 にやめた。speech.cpp 風の VAD 区切り・ヒント語は取り込み済み）、
  P6 の評価（RapidOCR より良いエンジンは無く差し替えない）。
- 無音での誤出力（「ご視聴ありがとうございました」）は対応済み扱い。報告があればその音で調べ直す。
- 待機 CPU の削減（残りは VRChat からの OSC 受信で、VRChat 側の修正待ち）。
- master に未追跡で残る `docs/overlay_restructure_design.md` は Python 版（`src-python`、削除済み）の設計で、Rust 版には当てはまらない。
