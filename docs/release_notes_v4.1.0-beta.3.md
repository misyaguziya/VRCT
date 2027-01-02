# VRCT v4.1.0-beta.3

> これはテスト用のベータ版です。更新する前に、下の「更新する前に」の手順で `config.json` を控えてください。不具合があれば、使っていた設定と再現手順を GitHub Issues または Discord で教えてください。

## v4.0.0 から更新する方へ

- **通常版・CUDA版・AMD版は、1つの統合版になります。** どの版をお使いでも、更新すると同じ VRCT が入ります。ローカル AI の処理デバイス（CPU・GPU）は、アプリの設定で選べます。GPU の処理には Vulkan を使います。
- **ローカル AI の翻訳モデルが置き換わります。** これまでの CTranslate2 用の翻訳モデル（NLLB、M2M100）を選んでいた場合は、新しい NLLB 600M に切り替わります。モデルがなければ、更新後の最初の起動で約 452 MB をダウンロードします。ローカル AI の音声認識（Whisper）のモデルも形式が変わったため、v4.0.0 で入れてあっても、選んでいるモデルを取り直します（例: base は約148 MB）。ダウンロードが5分を超えたときや失敗したときは「モデルなしで開く」が出て、先に画面を開けます。進行中のダウンロードは、画面を開いた後も続きます。使わなくなった v4.0.0 のモデルは、自動では消えずに残ります。
- **v4.0.0 に戻すと、翻訳モデルと処理デバイスの設定は初期値に戻ります。** v4.1.0 で増えた設定も消えます。戻す可能性がある場合は、更新する前に `config.json` を控えてください。

## v4.1.0-beta.2 からの変更点

- インターネットにつながらないときや、翻訳や音声認識のサービスが応答しないときに VRCT を起動しても、保存した API キーが消えないようにしました。新しいキーの保存に失敗したときも、前のキーが残ります。つながらないまま起動すると、翻訳や音声認識のエンジンがローカルに切り替わることがあります。つながるようになったら、VRCT を起動し直し、エンジンを選び直してください。
- VR のキーボード、ランチャー、吹き出しの窓の縁に、白い線や点が出ることがある問題を直しました。
- VRCT の更新ボタンから開いたセットアップが、VRCT の画面と同じ言語で始まり、言語を選ぶ画面が出ないようにしました。セットアップを自分で開いたときは、今までどおり言語を選べます。
- 前の版が入っているときや、版が分からないときに、セットアップに出る案内を自然な文に直しました（日本語、韓国語、中国語）。

## 更新する前に

1. VRCT を終了します。
2. VRCT のフォルダーを開きます。導入先を変えていなければ `%LOCALAPPDATA%\VRCT` です（エクスプローラーのアドレス欄に貼り付けると開けます）。
3. `config.json` を、デスクトップなど別の場所にコピーします。このファイルには登録した API キーも入っているので、他の人に渡さないでください。

## 更新のしかた

- **v4.1.0-beta.2 などのベータ版から:** 設定の「アップデート」を開き、4.1.0-beta.3 が見つかると出る「最新バージョンへ更新」を押します。
- **v4.0.0 から:** 設定の「アップデート」を開き、「別のバージョン・構成を選ぶ」の「リリースチャンネル」で「Beta版」を選びます。「インストールするバージョン」が 4.1.0-beta.3 になっていることを確かめ、「この設定で再インストール」を押します。4.1.0-beta.3 が出ないときは、インターネットにつながっていることを確かめてから、VRCT を起動し直してください。
- **新しく入れる場合:** 下の「Assets」から `VRCT_4.1.0-beta.3_x64-setup.exe` をダウンロードして実行します。Windows x64 向けのセットアップは、この1種類だけです。

## 元に戻すには

1. 設定の「アップデート」で「リリースチャンネル」を「安定版」にし、「インストールするバージョン」で 4.0.0 を選んで「この設定で再インストール」を押します。開いたセットアップの画面で、使っていた版に合うエディション（CPU 版・NVIDIA GPU 版・AMD GPU 版）を選んで進めます。
2. v4.0.0 が起動したら、いったん終了します。
3. 控えておいた `config.json` を VRCT のフォルダーに上書きして、もう一度起動します。

`config.json` を控えていない場合は、翻訳モデルと処理デバイスを設定し直してください。

## ベータ版の注意

- GPU を使った翻訳と音声認識は、対応する GPU とドライバーが必要です。GPU で起動できないときは、処理デバイスを CPU にしてください。
- ベータ版を入れた VRCT は、更新の通知でベータ版だけを探します。正式版の v4.1.0 が出たら、設定の「アップデート」で「リリースチャンネル」を「安定版」にして更新してください。

* * *

# VRCT v4.1.0-beta.3 (English)

> This is a beta version for testing. Before you update, save a copy of `config.json` by following "Before you update" below. If you find a problem, please report it on GitHub Issues or Discord, with the settings you used and the steps to reproduce it.

## If you are updating from v4.0.0

- **The standard, CUDA and AMD editions are now one unified edition.** Whichever edition you use, updating installs the same VRCT. Choose the processing device for local AI (CPU or GPU) in the app's settings. GPU processing uses Vulkan.
- **The local AI translation models are replaced.** If you had selected a CTranslate2 translation model (NLLB or M2M100), VRCT switches to the new NLLB 600M. If the model is not on your PC, the first launch after updating downloads about 452 MB. The format of the local AI speech recognition (Whisper) models has also changed, so the model you have selected is downloaded again even if you already had it in v4.0.0 (for example, about 148 MB for base). If the download takes more than 5 minutes or fails, "Open without models" appears so that you can open the main screen first. A download in progress continues after the screen opens. v4.0.0 models that are no longer used are not deleted automatically and stay on your PC.
- **If you go back to v4.0.0, the translation model and processing device settings return to their defaults.** Settings added in v4.1.0 are also lost. If you might go back, save a copy of `config.json` before you update.

## Changes since v4.1.0-beta.2

- Saved API keys are no longer lost when you start VRCT while you are offline or while a translation or speech recognition service is not responding. If saving a new key fails, the previous key is kept as well. If you start VRCT while offline, the translation or speech recognition engine may switch to a local one. Once you are back online, restart VRCT and select your engine again.
- Fixed white lines or dots that could appear along the edges of the keyboard, launcher and tooltip windows in VR.
- Setup opened from VRCT's update button now starts in the same language as VRCT, without showing the language selection screen. When you open Setup yourself, you can still choose the language as before.
- Reworded the messages Setup shows when an earlier version is installed or the version is unknown, so that they read naturally (Japanese, Korean and Chinese).

## Before you update

1. Close VRCT.
2. Open the VRCT folder. Unless you changed the install location, it is `%LOCALAPPDATA%\VRCT` (you can paste this into the File Explorer address bar).
3. Copy `config.json` somewhere else, such as your desktop. This file also contains the API keys you registered, so do not give it to anyone.

## How to update

- **From v4.1.0-beta.2 or another beta version:** Open "Updater" in the settings and press "Update to Latest Version", which appears when 4.1.0-beta.3 is found.
- **From v4.0.0:** Open "Updater" in the settings. Under "Pick a different version or build", choose "Beta" for "Release channel". Check that "Version to install" is 4.1.0-beta.3, then press "Reinstall with These Settings". If 4.1.0-beta.3 does not appear, check that you are connected to the internet, then restart VRCT.
- **New installation:** Download `VRCT_4.1.0-beta.3_x64-setup.exe` from "Assets" below and run it. This is the only Setup for Windows x64.

## How to go back

1. Open "Updater" in the settings, set "Release channel" to "Stable", choose 4.0.0 for "Version to install" and press "Reinstall with These Settings". In the Setup window that opens, choose the edition that matches the one you used (CPU version, NVIDIA GPU version or AMD GPU version) and continue.
2. When v4.0.0 has started, close it once.
3. Overwrite `config.json` in the VRCT folder with the copy you saved, then start VRCT again.

If you did not save a copy of `config.json`, set the translation model and processing device again.

## Notes on beta versions

- Translation and speech recognition on the GPU need a supported GPU and driver. If they cannot start on the GPU, set the processing device to CPU.
- A beta version of VRCT only looks for beta versions when it notifies you about updates. When the stable v4.1.0 is released, open "Updater" in the settings, set "Release channel" to "Stable" and update.
