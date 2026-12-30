# VRCT-Server のリリース

VRCT-Server のリリースは VRCT のリポジトリ（misyaguziya/VRCT）に、タグ `server-v<版>` で置きます。
VRCT 本体のタグ `v<版>` とは別のワークフローで動きます（`.github/workflows/release-server.yml` は `server-v*`、`release.yml` は `v*` だけ）。

## 版番号

- 元は `server-tauri/src-tauri/Cargo.toml` の `version` だけです。`tauri.conf.json` には書きません（Tauri が Cargo.toml の版を使います）。
- `server-tauri/package.json` の `version` も同じ値にします。食い違うと `npm test`（`src/update.test.js`）とワークフローが失敗します。
- ベータは `0.1.0-beta.1` のように付けます。ベータは GitHub でプレリリースになります。
- インストーラーは NSIS だけです（MSI は版に `-beta` を入れられないので作りません）。

## 手順

1. `Cargo.toml` と `package.json` の版を上げ、`npm test` を通して commit します。
2. タグを切って push します。

   ```sh
   git tag server-v0.1.0-beta.1
   git push origin server-v0.1.0-beta.1
   ```

3. Actions の「Release VRCT-Server」が、テスト → インストーラーのビルド → GitHub のリリース作成まで行います。
   - リリースの名前は `VRCT-Server <版>`、添付は `VRCT-Server_<版>_x64-setup.exe` です。
   - 版に `-` があればプレリリースです。どの版も「Latest」にはしません（`--latest=false`）。
4. 必要ならリリースの説明文を GitHub で書き足します。

必要な Secret はありません（ワークフローの `GITHUB_TOKEN` だけを使います）。

## 確認

- リリースのページで、インストーラーの横に `sha256:` が出ていることを確かめます（アプリの自動更新はこの値で検証します）。
- VRCT 本体の「Latest」が VRCT のリリースのままであることを確かめます。
- 前の版の VRCT-Server を起動して、メイン画面の上に「新しいバージョン … があります」が出ること、「今すぐ更新」で入れ替わって再起動し、フッターの版が新しくなることを確かめます。

## 自動更新のしくみ（`src-tauri/src/update.rs`）

VRCT-TTS と同じ流れです。

- 起動したときに 1 回、GitHub の API でリリースの一覧（`/repos/misyaguziya/VRCT/releases?per_page=100`）を読み、タグが `server-v` で始まるものだけを見ます。`/releases/latest` は VRCT 本体のものなので使いません。
- ベータ版を使っているときはベータ版と正式版の両方を、正式版を使っているときは正式版だけを候補にします。下書きは見ません。
- 新しい版があれば、`*-setup.exe` をダウンロードし、GitHub がアセットに付ける SHA-256 と一致したときだけ、インストーラーを `/P /R /UPDATE` で起動してアプリを終えます（入れ替わったあと自動で再起動します）。
- 確認に失敗したとき（オフラインなど）は何も出しません。

VRCT 本体の更新確認がこのリリースを拾わない理由:

- 正式版チャンネルは `/releases/latest` を見ます。VRCT-Server のリリースは「Latest」にしません。
- ベータ版チャンネルと版の一覧は、名前が版番号として読めるリリースだけを使います。VRCT-Server のリリース名は `VRCT-Server <版>` なので読めません。
