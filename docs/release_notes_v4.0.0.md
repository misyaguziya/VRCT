# [2026/12/18] VRCT v4.0.0 Release 🎉

VRCT の中身（バックエンド）を Python から Rust に全面的に作り替えた、v4.0.0 の正式版です。VR UI・VR キーボード・モデルタブ・AMD GPU 版・speech.cpp による音声認識・マイクとスピーカーで別々の音声認識・アプリ単位の音声取り込み・llama.cpp によるオフライン翻訳など、多くの機能を追加しました。ここでは v3.6.1 からの変更をまとめています（v4.0.0-beta.1〜beta.5 の内容を含みます）。

## ✨ 新機能

  * **VR UI**: VR の中で操作できる画面（ランチャー・ログ窓・設定窓）を追加しました。ログ窓は「履歴」と「字幕」の形を切り替えられ、「字幕（1行）」は従来の一行字幕と同じ見た目です。VR の中でもインストール済みのオフライン翻訳モデルを選べます。
  * **VR キーボード**: VR の中で文字を入力して VRChat に送れます。日本語・英語・韓国語・中国語（簡体・繁体）に対応しています。「キーが反応する深さ」は、設定した位置と現在の押し込みを同じ目盛りで確認できます。
  * **モデルタブ**: 翻訳・音声認識のモデルを一か所で管理できます。検証済みモデルの取得（途中からの再開、SHA-256 による検証）、削除、中止に対応し、用途や重視する点で絞り込めます。各モデルのライセンス・作者・出典も確認できます。
  * **AMD GPU 版（ROCm）**: AMD の GPU で翻訳・音声認識を動かせます。インストーラーとアップデーターも対応しています。
  * **speech.cpp による音声認識**: 「AI音声認識（ローカル）」で、Whisper と同じように speech.cpp のモデルを選べます。Qwen3-ASR（0.6B・1.7B）、Cohere Transcribe 2.0（Q4_K 版・Nano 版あり）、Parakeet v3、Parakeet ja dialogue、Kanaria、KLab-ASR などを使えます。選んだモデルが現在の言語に対応していないときは「予備のエンジン」に切り替わります。
  * **マイクとスピーカーで別の音声認識**: 「スピーカーは別のエンジンにする」をオンにすると、スピーカー用のエンジンを選べます。「今の認識」で、それぞれが実際に使うエンジンやモデルを確認できます。
  * **アプリ単位の音声取り込み**: 「スピーカーの入力元」で「アプリ」を選ぶと、VRChat など特定のアプリの音声だけを文字起こしできます。
  * **オフライン翻訳（llama.cpp）**: 従来のモデルに加えて、Hy-MT3、PLaMo 3 Translate、PLaMo 3 Translate 2B を選べます。
  * **PLaMo の翻訳専用 API**: PLaMo の API キーを設定すると、`plamo-3.0-translate` と `plamo-3.0-translate-trial` を選べます。
  * **翻訳プロンプト**: プロンプトに対応する翻訳サービスでは、システムプロンプトを表示・コピーでき、「翻訳指示を追記」で訳し方（例:「敬語で訳してください。」）をサービスごとに指定できます。
  * **ローマ字・ひらがな表示**: 辞書（約 121 MiB）をダウンロードして、ローマ字・ひらがなを表示できます。
  * **ヒント語**: Whisper の文字起こしに名前などのヒント語を渡せます。
  * **アラビア語のチャットボックス送信**: 文字をつなげ、右から左の順で VRChat のチャットボックスに送れます。（#129）

## 🛠️ 改善

  * バックエンドを Rust にしたことで、起動と待機中の負荷が下がり、Python の実行環境が不要になりました。
  * 文字起こしの区切りの既定を VAD にしました（無音 0.8 秒・最長 10 秒）。
  * 一時的な通信エラーでは文字起こしを止めず、その発話だけを飛ばすようにしました。（#127）
  * Whisper と speech.cpp の処理デバイスを「AI音声認識で使用する処理デバイス」にまとめました。
  * CTranslate2 を 4.9.3（CPU 版・NVIDIA 版）に、同梱の speech.cpp を v0.18.1 に更新しました。
  * メイン画面のサイドバーに、選んでいる翻訳サービスとモデルを表示するようにしました。
  * オフライン翻訳で、モデルが対応していない言語を選択肢から外しました（保存済みの設定は自動で移行されます）。
  * アプリに VC++ ランタイムを同梱し、インストール済みの WebView2 を見つけられるようにしました。
  * チャット読み取り（OCR）の CPU 負荷を抑えるため、既定のスレッド数を減らしました。
  * 利用状況の送信先を Aptabase から PostHog に変えました。
  * VR の画面は、SteamVR の強制終了・再起動に追従します。

## 🐛 バグ修正

  * SteamVR の VR UI のパネルが黒くなる問題を修正しました。（#132）
  * VRCT を複数の場所にインストールしている場合に、インストーラーや更新が別の VRCT のプロセスやファイルを止めたり変更したりすることがある問題を修正しました。
  * レジストリのパスにアポストロフィが含まれているとインストーラーがクラッシュする問題を修正しました。
  * インストーラーで選んだ表示言語が、インストール直後の起動に反映されない問題を修正しました。
  * Whisper のヒント語に登録した名前で話し始めると、冒頭の名前が抜けることがある問題を修正しました。
  * 旧形式のホットキー設定を読み込む際に、チャットのショートカットが消える問題を修正しました。
  * アプリから外部リンクを開けない問題や、「VRCTについて」から同梱ライセンスのフォルダーを開けない問題を修正しました。
  * v3.6.1 までの修正（#121、#124、#125 など）はすべてこの版にも入っています。

## ⚠️ v3.x から更新するときの注意

  * v3.x の設定は初回起動時に引き継がれますが、念のため設定のバックアップをおすすめします。
  * Parakeet v3 は日本語に対応していません。マイクの言語が日本語のときに選ぶと「予備のエンジン」に切り替わります。

## 📜 モデルの帰属表示

VRCT はモデルを同梱せず、使うときに Hugging Face から取得します。詳しくはモデルタブの各モデルのライセンス欄を見てください。

  * Parakeet v3: [nvidia/parakeet-tdt-0.6b-v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)（NVIDIA、CC BY 4.0）。sakasegawa が GGUF に変換。
  * Parakeet ja dialogue: [dena-ai/parakeet-tdt_ctc-0.6b-ja-dialogue](https://huggingface.co/dena-ai/parakeet-tdt_ctc-0.6b-ja-dialogue)（DeNA。元は [nvidia/parakeet-tdt_ctc-0.6b-ja](https://huggingface.co/nvidia/parakeet-tdt_ctc-0.6b-ja)、CC BY 4.0）。sakasegawa が GGUF に変換。
  * KLab-ASR: [TUT-SLP-lab/KLab-ASR-v1.0](https://huggingface.co/TUT-SLP-lab/KLab-ASR-v1.0)（CC BY-NC 4.0、非商用のみ）。sakasegawa が GGUF に変換。
  * PLaMo 3 Translate 2B: [pfnet/plamo-3-translate-2b-GGUF](https://huggingface.co/pfnet/plamo-3-translate-2b-GGUF)（Preferred Networks）
  * CC BY 4.0: https://creativecommons.org/licenses/by/4.0/

* * *

# VRCT v4.0.0 (English)

VRCT v4.0.0 is the stable release of the full rewrite of the VRCT backend from Python to Rust. It adds the VR UI, the VR keyboard, the Models tab, the AMD GPU edition, speech recognition with speech.cpp, separate speech recognition for the microphone and the speaker, per-app audio capture, offline translation with llama.cpp and more. These notes cover the changes since v3.6.1 (including v4.0.0-beta.1 to beta.5).

## ✨ New features

  * **VR UI**: Operate VRCT inside VR with a launcher, a log window and a settings window. The log window switches between a history view and subtitles; "Subtitles (single line)" looks like the classic single-line subtitle. Installed offline translation models can be selected in VR as well.
  * **VR keyboard**: Type in VR and send to VRChat. Supports Japanese, English, Korean and Chinese (Simplified and Traditional). The key trigger depth setting shows the configured position and the current press on the same scale.
  * **Models tab**: Manage translation and speech recognition models in one place: download verified models (resumable, SHA-256 checked), delete, cancel, and filter by purpose and priority. Each model shows its license, authors and source.
  * **AMD GPU edition (ROCm)**: Run translation and speech recognition on AMD GPUs. The installer and the updater support it.
  * **Speech recognition with speech.cpp**: Under "Local AI transcription model", choose speech.cpp models just like Whisper models, including Qwen3-ASR (0.6B / 1.7B), Cohere Transcribe 2.0 (with Q4_K and Nano variants), Parakeet v3, Parakeet ja dialogue, Kanaria and KLab-ASR. When the selected model does not support the current language, the "Fallback engine" is used.
  * **Separate engines for microphone and speaker**: Turn on "Use a different engine for the speaker" to choose a speaker engine. "Current recognition" shows the engine and model each side actually uses.
  * **Per-app audio capture**: Set the speaker input source to "App" to transcribe only one app's audio, such as VRChat.
  * **Offline translation (llama.cpp)**: Hy-MT3, PLaMo 3 Translate and PLaMo 3 Translate 2B are available in addition to the existing models.
  * **PLaMo Translate API**: With a PLaMo API key, `plamo-3.0-translate` and `plamo-3.0-translate-trial` can be selected.
  * **Translation prompt**: For services that use a prompt, view and copy the system prompt, and add per-service instructions with "Append translation instructions" (for example, "Translate politely.").
  * **Romaji / hiragana display**: Download the dictionary (about 121 MiB) to show romaji and hiragana.
  * **Hint words**: Pass hint words such as names to Whisper transcription.
  * **Arabic chatbox messages**: Arabic text is shaped and sent to the VRChat chatbox in right-to-left order. (#129)

## 🛠️ Improvements

  * With the Rust backend, startup and idle load are lower and no Python runtime is needed.
  * Transcription now splits phrases with VAD by default (0.8 s of silence, 10 s at most).
  * Temporary network errors no longer stop transcription; only that utterance is skipped. (#127)
  * Whisper and speech.cpp now share one "Processing Device Used For AI transcription" setting.
  * Updated CTranslate2 to 4.9.3 (CPU and NVIDIA) and the bundled speech.cpp to v0.18.1.
  * The main window sidebar shows the selected translation service and model.
  * Offline translation hides languages the model does not support (saved settings are migrated automatically).
  * The app bundles the VC++ runtime and finds the installed WebView2 runtime.
  * Chat reading (OCR) uses fewer threads by default to reduce CPU load.
  * Usage statistics are now sent to PostHog instead of Aptabase.
  * The VR screens follow SteamVR being killed or restarted.

## 🐛 Bug fixes

  * Fixed the VR UI panel turning black in SteamVR. (#132)
  * Fixed the installer or updater stopping or changing another VRCT's processes or files when VRCT is installed in more than one place.
  * Fixed the installer crashing when a registry path contains an apostrophe.
  * Fixed the display language chosen in the installer not being applied to the first launch.
  * Fixed a leading name being dropped from Whisper transcription when it is registered as a hint word.
  * Fixed chat shortcuts being lost when reading legacy hotkey settings.
  * Fixed external links and the bundled license folder ("About VRCT") not opening.
  * All fixes up to v3.6.1 (#121, #124, #125 and others) are included.

## ⚠️ Notes when updating from v3.x

  * Settings from v3.x are migrated on first launch, but backing them up first is recommended.
  * Parakeet v3 does not support Japanese. If it is selected while the microphone language is Japanese, the "Fallback engine" is used.

Model attributions are listed in the Japanese section above.

* * *

## 🔗 リンク (Link)

  * [Booth](https://misyaguziya.booth.pm/)
  * [GitHub](https://github.com/misyaguziya/VRCT)
  * [Documents](https://misyaguziya.github.io/VRCT-Docs/)
  * [Patreon](https://www.patreon.com/vrct_dev) / [PIXIV FANBOX](https://vrct-dev.fanbox.cc/)
  * [Video](https://youtu.be/rUTad037n8Q)
  * [VRCT Status](https://docs.google.com/spreadsheets/d/1_L5i-1U6PB1dnaPPTE_5uKMfqOpkLziPyRkiMLi4mqU/edit?usp=sharing)
