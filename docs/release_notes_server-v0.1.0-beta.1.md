# [2026/12/21] VRCT-Server v0.1.0-beta.1 Release 🎉

VRCT-Server の最初のベータ版です。VRChat と VRCT はいつもの PC で使いながら、同じ LAN にある別の Windows PC に音声の文字起こしや翻訳を任せられます。VRCT の「音声認識」では「Custom」、「翻訳」では「OpenAI 互換」を使って接続します。

## ✨ 新機能

  * **認証に必要なのは API キー 1 つです。** サーバーが発行するキーを文字起こしと翻訳の両方に使えます。
  * **「モデル」タブ**で対応言語やライセンスを確認し、モデルをダウンロード・削除できます。CTranslate2（CT2）では、文字起こしに Whisper、翻訳に M2M100 と NLLB を使えます。
  * **CT2 モデルは CPU で利用できます。** GPU を使いたい場合は、「処理の設定」から NVIDIA 用または AMD 用の部品を追加でダウンロードできます。
  * **初回は画面上の案内に沿って設定できます。** 待ち受けアドレスの選択から、VRCT に入力する URL とキーの確認まで順に案内します。
  * **起動時に更新を自動で確認します。** 新しい版が見つかったら「今すぐ更新」を押すと、インストール後に自動で再起動します。現在のバージョンはメイン画面の右下で確認できます。

## 📥 インストールと初回設定

1. サーバーにする Windows PC（x64）で、このリリースの「Assets」から `VRCT-Server_0.1.0-beta.1_x64-setup.exe` をダウンロードして実行します。旧「VRCT Server」をお使いの方は、先に下の「ベータ版の注意」をご覧ください。
2. VRCT-Server を起動し、「待ち受けアドレスとポート」でサーバー PC の LAN アドレスを選び、「保存して再起動」を押します。同じ PC で試す場合は、既定の「この PC だけ」のままで使えます。
3. 「モデル管理・設定」→「モデル」で、使いたい文字起こしモデルや翻訳モデルをダウンロードします。完了したらメイン画面に戻り、「VRCT に入れる値」を開いたままにします。

## 🔌 VRCT 側の設定

1. **文字起こし**を使うには、VRCT の設定 →「音声認識」で「Custom」の「接続を設定」を開きます。サーバーが表示する文字起こし用 URL（末尾が `/asr/v1`）を「サーバーの URL」に貼り付けて保存し、API キーも貼り付けて保存します。「Custom」を選び、一覧から文字起こしモデルを選びます。
2. **翻訳**を使うには、「翻訳」タブで「OpenAI 互換」の設定を開きます。翻訳用 URL（末尾が `/mt/v1`）を「OpenAI 互換エンドポイント URL」に貼り付けて保存し、同じ API キーを保存します。翻訳モデルを選んだら、VRCT のメイン画面で翻訳エンジンを「OpenAI Compatible」に切り替えます。

## ⚠️ ベータ版の注意

  * 旧名の「VRCT Server」（スペース付き）をインストールしていた方は、新版を入れる前に Windows の「インストールされているアプリ」から旧版を手動でアンインストールしてください。
  * AMD GPU での動作は実機未確認です。試す場合は AMD Adrenalin ドライバーが必要です。AMD 用の部品をダウンロードした後、トレイから VRCT-Server を終了して起動し直してください。
  * 別の PC との通信には HTTP を使います。音声・テキスト・API キーが暗号化されないため、自宅など信頼できる LAN 内で使ってください。

* * *

# VRCT-Server v0.1.0-beta.1 (English)

This is the first beta of VRCT-Server. You can keep running VRChat and VRCT on your usual PC and use another Windows PC on the same LAN to transcribe speech or translate text. VRCT connects through “Custom” for transcription and “OpenAI Compatible” for translation.

## ✨ New features

  * **One API key.** The server generates a single key. It is all you need to authenticate both transcription and translation requests.
  * **Model management.** In the Models tab, check supported languages and licenses, download models, or delete them. CTranslate2 (CT2) models include Whisper for transcription and M2M100 and NLLB for translation.
  * **CPU and GPU processing.** CT2 models can run on the CPU. To use a GPU, open Processing and download the optional NVIDIA or AMD components.
  * **First-use guide.** The guide walks you through choosing a listen address and finding the URLs and key to enter in VRCT.
  * **Automatic updates.** When the app finds an update at startup, choose “Update now” to install it and restart automatically. The bottom-right corner of the main window shows the installed version.

## 📥 Installation and first-time setup

1. On the Windows x64 PC that will run the server, download and run `VRCT-Server_0.1.0-beta.1_x64-setup.exe` from this release’s Assets. If you have the older “VRCT Server” installed, see “Beta notes” below first.
2. Start VRCT-Server. Under “Listen address and port”, choose the server PC’s LAN address and click “Save and restart”. To try it on the same PC, keep the default “This PC only” setting.
3. Open “Models and settings” → “Models” and download the transcription or translation models you want to use. Return to the main window and keep “Values to enter in VRCT” in view.

## 🔌 Connect from VRCT

1. **Transcription.** In VRCT’s Transcription settings, click “Set up” on the “Custom” card. Paste the transcription URL (ending in `/asr/v1`) into “Server URL” and save it. Paste and save the server’s API key, then select “Custom” and choose a transcription model from the list.
2. **Translation.** In the Translation tab, choose “Open OpenAI Compatible settings”. Paste the translation URL (ending in `/mt/v1`) into “OpenAI-Compatible Endpoint URL” and save it. Save the same API key and choose a translation model. In VRCT’s main window, select “OpenAI Compatible” as the translation engine.

## ⚠️ Beta notes

  * If you installed the previous app named “VRCT Server” (with a space), manually uninstall it from Windows Settings → Installed apps before installing this version.
  * AMD GPU operation has not been tested on hardware. To try it, install the AMD Adrenalin driver. After downloading the AMD components, quit VRCT-Server from the system tray and start it again.
  * The connection uses HTTP. Use a trusted LAN such as your home network, as audio, text and the API key are sent unencrypted.

* * *

## 🔗 リンク (Link)

  * [GitHub](https://github.com/misyaguziya/VRCT)
  * [不具合の報告 / Report an issue](https://github.com/misyaguziya/VRCT/issues)
  * [VRCT ドキュメント / VRCT documentation](https://misyaguziya.github.io/VRCT-Docs/)
