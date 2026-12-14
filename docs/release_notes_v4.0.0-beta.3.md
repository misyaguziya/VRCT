# [2026/12/14] VRCT v4.0.0-beta.3 Release 🎉

speech.cpp に新しい音声認識モデルを追加し、モデルタブでモデルごとのライセンスを確認できるようになりました。音声認識と翻訳のエンジン（speech.cpp v0.18.0、CTranslate2 4.9.3）も新しくしました。

> ⚠️ これはベータ版です。不具合を見つけたら、使ったモデルや設定とあわせて GitHub の Issue や Discord で教えてください。

## ✨ 新機能

  * **新しい音声認識モデル**　「AI音声認識（ローカル）」の speech.cpp に、次のモデルを追加しました。
    * Qwen3-ASR 0.6B（日本語を含む多言語。1.7B 版より軽く速いモデル）
    * Parakeet v3（英語・ドイツ語・フランス語など欧州 24 言語。日本語には対応していません）
    * Parakeet ja dialogue（日本語の会話向け）
    * Kanaria、KLab-ASR（日本語）
  * **モデルのライセンス表示**　モデルタブで各モデルを開くと、ライセンス、作者、変更内容、再配布するときに必要な表示、出典を確認できます。
  * **ローマ字・ひらがな表示**　設定の「ローマ字・ひらがな用の辞書」で表示を選ぶと、辞書（約 121 MiB）をダウンロードし、検証後に有効になります。取得の進み具合もその場に表示されます。

## 🛠️ 改善

  * speech.cpp を v0.18.0 に、CTranslate2 を 4.9.3（CPU 版・NVIDIA 版）に更新しました。
  * speech.cpp のモデルは、選択欄とモデルタブで短い名前（例: Qwen3-ASR 0.6B）で表示します。対応言語が 6 つ以上のモデルは言語の数で表示します。
  * メイン画面のサイドバーに、選んでいる翻訳サービスとモデルを表示するようにしました。エンジン名は中央に、ローカルのモデル名は 2 行目に表示します。
  * 狭い翻訳エンジンの選択欄でも、エンジン名を読めるようにしました。
  * オフライン翻訳で、モデルが対応していない言語を選択肢から外しました。保存済みの設定（プリセットを含む）は自動で移行されます。
  * アプリに VC++ ランタイムを同梱し、インストール済みの WebView2 を見つけられるようにしました。VC++ ランタイムが入っていない PC でも起動しやすくなります。

## 🐛 バグ修正

  * VRCT を複数の場所にインストールしている場合に、インストーラーや更新が選んだ VRCT 以外のプロセスやファイルを止めたり変更したりすることがある問題を修正しました。
  * インストーラーで選んだ表示言語が、インストール直後の起動に反映されない問題を修正しました。
  * SteamVR への入力の登録がタイムアウトしたときに、再試行するようにしました。

## ⚠️ ベータ版の注意

  * beta.2 の設定はそのまま引き継がれます。
  * Parakeet v3 は日本語に対応していません。マイクの言語が日本語のときに選ぶと、「予備のエンジン」に切り替わります。

## 📜 モデルの帰属表示

VRCT はモデルを同梱せず、使うときに Hugging Face から取得します。詳しくはモデルタブの各モデルのライセンス欄を見てください。

  * Parakeet v3: [nvidia/parakeet-tdt-0.6b-v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)（NVIDIA、CC BY 4.0）。sakasegawa が GGUF に変換。
  * Parakeet ja dialogue: [dena-ai/parakeet-tdt_ctc-0.6b-ja-dialogue](https://huggingface.co/dena-ai/parakeet-tdt_ctc-0.6b-ja-dialogue)（DeNA。元は [nvidia/parakeet-tdt_ctc-0.6b-ja](https://huggingface.co/nvidia/parakeet-tdt_ctc-0.6b-ja)、CC BY 4.0）。sakasegawa が GGUF に変換。
  * KLab-ASR: [TUT-SLP-lab/KLab-ASR-v1.0](https://huggingface.co/TUT-SLP-lab/KLab-ASR-v1.0)（CC BY-NC 4.0、非商用のみ）。sakasegawa が GGUF に変換。
  * CC BY 4.0: https://creativecommons.org/licenses/by/4.0/

* * *

## 🔗 リンク (Link)

  * [Booth](https://misyaguziya.booth.pm/)
  * [GitHub](https://github.com/misyaguziya/VRCT)
  * [Documents](https://misyaguziya.github.io/VRCT-Docs/)
  * [Patreon](https://www.patreon.com/vrct_dev) / [PIXIV FANBOX](https://vrct-dev.fanbox.cc/)
  * [Video](https://youtu.be/rUTad037n8Q)
  * [VRCT Status](https://docs.google.com/spreadsheets/d/1_L5i-1U6PB1dnaPPTE_5uKMfqOpkLziPyRkiMLi4mqU/edit?usp=sharing)
