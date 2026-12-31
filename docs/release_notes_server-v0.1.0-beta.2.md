# VRCT-Server v0.1.0-beta.2 Release

VRCT-Server の2つ目のベータ版です。モデルの保存先を選べるようになり、設定の保存と、壊れたリクエストを受け取ったときの動きを直しました。

## ✨ 新機能

  * **モデルの保存先を選べます。** 「モデル管理・設定」→「モデル」の「モデルの保存先」でフォルダーを選ぶと、その中の `weights` フォルダーにモデルを保存します。変更は、トレイから VRCT-Server を終了して起動し直した後に使われます。既存のモデルは元の場所に残り、自動では移動しません。

## 🛠️ 修正と改善

  * 入れ子が極端に深い JSON のリクエストを受け取ると VRCT-Server が異常終了する問題を直しました。
  * 設定の保存に失敗しても、それまでの設定が失われないようにしました。
  * コマンドで API キーを作り直した後に、開いたままの画面の操作で古いキーに戻る問題を直しました。
  * ログは新しい行が一番下に表示されるようになりました。

## 📥 更新とインストール

  * **v0.1.0-beta.1 から:** VRCT-Server を起動し、更新の案内が出たら「今すぐ更新」を押します。設定とダウンロード済みのモデルは引き継がれます。
  * **新しく使う方:** このリリースの「Assets」から `VRCT-Server_0.1.0-beta.2_x64-setup.exe` をダウンロードして実行します。初回設定と VRCT 側の設定は、[v0.1.0-beta.1 の説明](https://github.com/misyaguziya/VRCT/releases/tag/server-v0.1.0-beta.1)と同じです。

## ⚠️ ベータ版の注意

  * AMD GPU での動作は実機未確認です。
  * 別の PC との通信には HTTP を使います。音声・テキスト・API キーが暗号化されないため、自宅など信頼できる LAN 内で使ってください。

* * *

# VRCT-Server v0.1.0-beta.2 (English)

This is the second beta of VRCT-Server. You can now choose where models are stored. This version also fixes problems with saving settings and handling malformed requests.

## ✨ New feature

  * **Model storage folder.** Open “Models and settings” → “Models” and choose a folder under “Model storage folder”. Models are stored in its `weights` subfolder. Quit VRCT-Server from the system tray and reopen it to use the new folder. Existing models stay where they are and are not moved.

## 🛠️ Fixes and improvements

  * Fixed a crash when VRCT-Server received a request with extremely deeply nested JSON.
  * If saving the settings fails, your previous settings are no longer lost.
  * Fixed a problem where an open window could restore the old API key after a new one was created from the command line.
  * The newest log line now appears at the bottom.

## 📥 Update and installation

  * **From v0.1.0-beta.1:** Start VRCT-Server and choose “Update now” when the update appears. Your settings and downloaded models are kept.
  * **New users:** Download and run `VRCT-Server_0.1.0-beta.2_x64-setup.exe` from this release’s Assets. First-time setup and the settings in VRCT are the same as in [v0.1.0-beta.1](https://github.com/misyaguziya/VRCT/releases/tag/server-v0.1.0-beta.1).

## ⚠️ Beta notes

  * AMD GPU operation has not been tested on hardware.
  * The connection uses HTTP. Use a trusted LAN such as your home network, as audio, text and the API key are sent unencrypted.

* * *

## 🔗 リンク (Link)

  * [GitHub](https://github.com/misyaguziya/VRCT)
  * [不具合の報告 / Report an issue](https://github.com/misyaguziya/VRCT/issues)
  * [VRCT ドキュメント / VRCT documentation](https://misyaguziya.github.io/VRCT-Docs/)
