# VRCTビルドガイド

このドキュメントでは、VRCTプロジェクトのビルド方法について説明します。

## 目次

- [必要な環境](#必要な環境)
- [初回セットアップ](#初回セットアップ)
- [ビルドの種類](#ビルドの種類)
- [開発ビルド](#開発ビルド)
- [リリースビルド](#リリースビルド)
- [ビルドプロセスの詳細](#ビルドプロセスの詳細)
- [トラブルシューティング](#トラブルシューティング)

## 必要な環境

### 必須ソフトウェア

- **Node.js** (npm含む)
- **Python 3.x** (Rust のクレートのライセンス表 `tools/collect_rust_licenses.py` の生成用。開発・ビルド・リリースには不要)
- **Rust** (Tauri とバックエンド用。MSVC ツールチェーン)
- **Git**
- **Visual Studio 2022 または Build Tools 2022**（x64 MSVC 14.44、Windows SDK 10.0.26100.0）

### 推奨環境

- Windows 10/11
- メモリ: 8GB以上
- ストレージ: 5GB以上の空き容量

## 初回セットアップ

### 1. リポジトリのクローン

```bash
git clone <repository-url>
cd VRCT
```

### 2. Node.js依存関係のインストール

```bash
npm install
```

### 3. バックエンドの依存

バックエンドは Rust 製 (`native/vrct-backend`) で、`VRCT.exe` に入ります。
DLL (ONNX Runtime・OpenVR など)、Sudachi の辞書、Silero VAD、
RapidOCR のモデルは `native/third_party.toml` に版と SHA-256 が書いてあり、
ビルド時に `cargo xtask fetch-native --desktop` が取得・検証して `native/third_party/` に置きます
（`build-sidecar` の中で自動実行。手動の準備は不要）。

VRCT は共通の配布物を使います。ローカルモデルは CPU または Vulkan で動作します。
`build-sidecar` は [nllb.cpp と whisper.cpp の固定 ZIP](../native/README.md#nllbcpp-と-whispercpp-の取得)も取得します。

### バックエンドの入れ方

バックエンドは `VRCT.exe` の中で動きます (`src-tauri` の既定の feature `backend`)。
環境変数 `VRCT_SIDECAR=1` を付けると、バックエンドを入れず、`VRCT-sidecar.exe` を起動する版になります。
下のコマンドはどれも、どちらの版でも同じです。画面のコードも同じで、どちらの版かは起動のときに `VRCT.exe` へ聞きます。

```powershell
$env:VRCT_SIDECAR = "1"; npm run build
```

`VRCT-sidecar.exe` は、`VRCT_SIDECAR=1` で作った配布物（インストーラーと `VRCT.zip`）にだけ入ります。
同梱と起動の許可は `src-tauri/sidecar.conf.json` にあり、`VRCT_SIDECAR=1` のときだけ使います。`npm run release` の間は付けたままにします。
配布の CI では、統計の鍵 `VRCT_TELEMETRY_APP_KEY` は環境変数のまま、`VRCT.exe` のビルドにも同じように届きます。

## 開発ビルド

開発中にアプリケーションを実行・テストするためのビルドです。


```bash
npm run dev
```

このコマンドは以下を実行します:
1. 実行中のプロセスを終了 (`task-kill`)
2. ビルドファイルのクリーンアップ (`clean`)
3. バックエンドが読む DLL とデータの配置 (`build-sidecar`)
4. ViteとTauriの開発サーバー起動

### UIのみの開発

バックエンドのビルドをスキップして、UIのみを開発する場合:

```bash
npm run dev-ui
```

### 高速開発ビルド（推奨: 日常検証用）

インストーラー用の配置を毎回作らない高速ループです。

- 統合版: バックエンドは `VRCT.exe` と一緒にビルドされます。`native/` で配置した `_internal` を使います。
  設定ファイルとログは `src-tauri/target/debug/` に書かれます。
- `VRCT_SIDECAR=1`: dev 用 sidecar ラッパーから、`native/` に配置したバックエンド
  （`native/target/sidecar-stage/VRCT-sidecar.exe`）を直接起動します。作り直したときは、配置し直して
  アプリを再起動するだけで反映されます。設定ファイルとログは `native/target/sidecar-stage/` に書かれます。

```bash
npm run dev-fast
```

`dev-fast` の前に、`native/` でバックエンドをビルドして配置しておきます。

```bash
cd native
cargo xtask fetch-native --desktop
cargo build -p vrct-backend --no-default-features --bin VRCT-sidecar
cargo xtask stage-sidecar --out target\sidecar-stage
```

`dev-fast` は以下を実行します:

1. 実行中のプロセスを終了 (`task-kill`)
2. dev 用 sidecar ラッパー（`utils/dev_sidecar/`, Rust 製の薄いバイナリ）を
   ビルドして `src-tauri/bin/` に配置 (`sidecar-dev`)。統合版では `_internal` も写す
3. Vite と Tauri の開発サーバー起動 (`dev-ui`)

配布形式そのものを確認したい場合は `npm run dev` / `npm run build` を使ってください。

## リリースビルド

配布用のインストーラーを作成するビルドです。
`_internal` の配置前に、nllb.cpp と whisper.cpp の Windows x64 ZIP を取得し、固定した SHA-256 と照合します。

```bash
npm run build
```

または、ZIP形式でパッケージング:

```bash
npm run release
```

生成されるファイル:
- インストーラー: `src-tauri/target/release/bundle/nsis/`
- ZIPファイル: `VRCT.zip` (releaseコマンド使用時)

## ビルドプロセスの詳細

### バージョン管理

バージョンは `package.json` の `version` だけで決まります。書き写す手順はありません。

- Tauri（アプリ・NSISインストーラーの表示とメタデータ）: `src-tauri/tauri.conf.json` の `version` が `"../package.json"` を指していて、ビルド時に読む
- バックエンド: ビルド時に `package.json` を読む (`native/vrct-backend/build.rs`)
- CI: タグの版と `package.json` の版が違えばリリースを止める

### どこにバージョンを設定すればReleaseに反映されるか

- **設定箇所**: `package.json` の `version` だけ。
- **成果物への影響**:
	- インストーラー（NSIS）は `package.json` の `version` をプロダクトバージョンとして反映。
	- 配布 ZIP の名前はインストーラーとリリースワークフローで共通です（`VRCT.zip`）。

### バックエンドが読むファイルの配置


```bash
npm run build-sidecar
```

実行内容 (`bat/build.bat`、`native/` で):

- `cargo xtask fetch-native --desktop` — nllb.cpp と whisper.cpp の ZIP、DLL・辞書・モデルなどを取得し、SHA-256 を検証して実行物とライセンスを配置
- `VRCT_SIDECAR=1` のとき: `cargo build --release -p vrct-backend --no-default-features --bin VRCT-sidecar`
- `cargo xtask stage-sidecar --release` — `_internal/` を `src-tauri/bin/` に配置（`VRCT_SIDECAR=1` のときは exe も）

`_internal/` の中身:

- DLL (onnxruntime・openvr_api・`rime.dll` など)
- `translation_settings/`, `fonts/`, `sudachi/` (system.dic), `silero/`, `speech/` (speech.cpp — `speech.exe` と、その隣で読む `ggml*.dll`), `ocr/` (YOLOX と RapidOCR のモデル)
- `nllb/` と `nllb/cpu/` — nllb-server.exe と各版の ggml DLL
- `whisper/` — whisper-server.exe と CPU／Vulkan の ggml DLL
- `rime/opencc/` — VR キーボードの繁体字・簡体字の変換データ (辞書は同梱せず、VR UI を初めて ON にしたときに `ime/` へ取得)
- `licenses/` — 同梱物のライセンス。`VRCT.exe` の Rust のクレートの分は `src-tauri/THIRD_PARTY_LICENSES.txt`、
  `VRCT-sidecar.exe` の分は `native/vrct-backend/THIRD_PARTY_LICENSES.txt`
  （依存を変えたら `python tools/collect_rust_licenses.py src-tauri` と `... native/vrct-backend` で作り直す）

### フロントエンドのビルド

```bash
npm run vite-build
```

Viteを使用してフロントエンド（React）をビルドし、`dist/` ディレクトリに出力します。

### Tauriアプリケーションのビルド

```bash
npm run tauri build
```

Tauriを使用して最終的なデスクトップアプリケーションをビルドします。

## GitHub ActionsでのRelease自動化

Windows用のReleaseをGitHub Actionsで自動生成・公開する例です。`package.json` のバージョンをタグ・リリース名に使い、TauriのNSISインストーラーとZIPを添付します。

### 推奨トリガー

- タグプッシュ（例: `v*`）または手動実行（`workflow_dispatch`）

### サンプルワークフロー（Windows）

```yaml
name: Release (Windows)

on:
  workflow_dispatch: {}
  push:
    tags:
      - 'v*'

jobs:
  build-release-windows:
    runs-on: windows-2022

    steps:
      - name: Checkout
        uses: actions/checkout@v6

      - name: Setup Node
        uses: actions/setup-node@v6
        with:
          node-version: '22.15.0'

      - name: Setup Rust
        run: |
          rustup toolchain install stable --profile minimal --no-self-update
          rustup default stable

      - name: Install dependencies
        run: npm install

      - name: Fetch and stage what the backend reads (DLLs, data, models)
        run: |
          npm run clean-soft
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          npm run build-sidecar
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

      - name: Build the desktop app and installer
        run: |
          npm run vite-build
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
          npm run tauri build
          if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

      - name: Package the update ZIP
        working-directory: native
        run: cargo run -q --release -p xtask -- release-zip --out ../VRCT.zip

      - name: Read version from package.json
        id: pkg
        shell: pwsh
        run: |
          $version = (Get-Content package.json | ConvertFrom-Json).version
          echo "version=$version" >> $env:GITHUB_OUTPUT

      - name: Upload artifacts
        uses: actions/upload-artifact@v4
        with:
          name: VRCT-windows-${{ steps.pkg.outputs.version }}
          path: |
            src-tauri/target/release/bundle/nsis/**/*
            VRCT.zip

      - name: Create GitHub Release
        uses: softprops/action-gh-release@v2
        with:
          tag_name: v${{ steps.pkg.outputs.version }}
          name: VRCT v${{ steps.pkg.outputs.version }}
          files: |
            src-tauri/target/release/bundle/nsis/**/*
            VRCT.zip
        env:
          GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
```

### ポイント
- バージョンは `package.json` だけを変えます（`tauri.conf.json` とバックエンドはビルド時にそこから読む）。
- アーティファクトのパスは既定構成に合わせています：
	- インストーラー: `src-tauri/target/release/bundle/nsis/`
	- ZIP: ルート直下の `VRCT.zip`
- 実際の `.github/workflows/release.yml` は `windows-2022` でサイドカーのビルドと配置、アプリとインストーラーのビルド、更新 ZIP の作成を順に行います。Hugging Face には共通 ZIP と `.sha256`、インストーラーを同じリビジョンに公開します。GitHub Release には共通インストーラーとその `.sha256` を添付します。

## ユーティリティコマンド

### クリーンアップ

```bash
npm run clean
```

以下のディレクトリを削除します:
- `build/`
- `dist/`
- `src-tauri/bin/`
- `src-tauri/target/`

Rust のインクリメンタルビルド結果 (`src-tauri/target/`) を残したい場合は
`--soft` 版を使ってください:

```bash
npm run clean-soft
```

こちらは `build/`, `dist/`, `src-tauri/bin/` のみを削除します。

### プロセスの強制終了

```bash
npm run task-kill
```

この作業ツリーで作った `VRCT.exe`（`src-tauri/target/` の `debug` と `release`）と、`VRCT_SIDECAR=1` の版の
`VRCT-sidecar.exe` を終了します。別の作業ツリーやインストールした VRCT には触れません。

## ディレクトリ構成

```
VRCT/
├── bat/                    # バッチスクリプト
│   ├── build.bat          # バックエンドのビルドと配置
│   └── sidecar_dev.bat    # dev-fast用sidecarラッパービルド
├── native/                # Rust バックエンド (vrct-backend) とその部品、xtask
│   ├── data/             # 配布に入れるデータ (翻訳設定・フォント・OCR モデルなど)
│   └── third_party.toml  # 同梱する DLL・辞書・モデルの版と SHA-256
├── src-tauri/             # Tauriアプリケーション設定
│   ├── bin/              # ビルド済みバックエンドと _internal（生成）
│   └── target/           # Tauriビルド出力（生成）
├── src-ui/               # Reactフロントエンドソースコード
├── utils/                # ユーティリティスクリプト
│   ├── clean.js         # クリーンアップスクリプト
│   ├── dev_sidecar/     # dev-fast用の、配置済みバックエンドを起動するラッパー(Rust)
└── package.json          # Node.js設定とバージョン管理 (版はここだけ)
```

## トラブルシューティング

### ビルドが失敗する

1. クリーンアップを実行:
```bash
npm run clean
```

2. Node.js依存関係を再インストール:
```bash
npm install
```

3. 再度ビルド:
```bash
npm run build
```

### プロセスが残っている

```bash
npm run task-kill
```

を実行して、この作業ツリーの VRCT を終了してください。

## 参考情報

### バージョン管理フロー

1. `package.json` のバージョンを更新
2. ビルドすれば、アプリ・インストーラー・バックエンドのすべてに反映される

## β版リリース

実際のリリースは `.github/workflows/release.yml` が `v*` タグのpushで自動実行しますが、
タグ名に `-beta` または `-rc` を含めることで、公開先を本番と分離したβ版として配布できます。

### リリース手順

1. `package.json` の `version` を `3.5.0-beta.1` のようなpre-release識別子付きの値にする
2. `v3.5.0-beta.1` のようなタグを打ってpush

```bash
git tag v3.5.0-beta.1
git push origin v3.5.0-beta.1
```

### 本番版との違い

| 項目 | 本番版 (`v3.5.0`) | β版 (`v3.5.0-beta.1`) |
|---|---|---|
| GitHub Release | `prerelease: false` | `prerelease: true` |
| Hugging Face公開先 | `ms-software/VRCT` | `ms-software/VRCT-beta` |
| インストーラー(setup.exe)の既定ダウンロード元 | `ms-software/VRCT` | `ms-software/VRCT-beta`(バージョン文字列の `-beta`/`-rc` から自動判定、または `/CHANNEL=` 指定) |

> **事前準備**: β用のHugging Faceリポジトリ `ms-software/VRCT-beta` は
> CIでは自動作成されないため、初回は手動で作成しておく必要があります。

### チャンネル切り替え・旧バージョンへのロールバック

GitHub Releasesで配布されるsetup.exeは、実行時にHugging Faceから本体一式を
ダウンロードするダウンローダー形式です。そのため、通常はGitHub Releasesの
古いバージョンのsetup.exeを取得しても、その時点の最新版がインストールされてしまいます。

チャンネル・バージョンの指定はGUI画面ではなく `/CHANNEL=` `/VERSION=` の
CLI引数でのみ行えます(setup.exe自体はどのバージョン・チャンネルのものでも
構いません)。setup.exeを単体でダブルクリックした場合はこれらの引数が付かない
ため、ビルド元チャンネルの最新版がインストールされます
(GUI上に選択肢を増やさないための意図的な設計です)。VRCT本体のUpdaterタブ
からの更新はこれらの引数を自動的に付与して起動します。

```bash
VRCT_setup.exe /CHANNEL=beta
VRCT_setup.exe /VERSION=3.4.2
```

`/VERSION=` を指定した場合は、そのバージョン文字列に `-beta` または `-rc` が
含まれるかどうかで自動的にダウンロード元リポジトリ(`ms-software/VRCT` /
`ms-software/VRCT-beta`)を判定します(`/CHANNEL=` の指定より優先されます)。
`/VERSION=` を指定しない場合は `/CHANNEL=`(省略時はこのsetup.exe自身が
ビルドされたチャンネル)の最新版をダウンロードします。指定したバージョンが
Hugging Face上に存在しない場合はダウンロードに失敗し、インストールが
中断されます。

### リリースパッケージの内容

ZIPファイルには以下が含まれます:
- `VRCT.exe` - メインアプリケーション (バックエンドを含む)
- `msvcp140.dll`、`msvcp140_1.dll`、`vcruntime140.dll`、`vcruntime140_1.dll` - Visual C++ のランタイム（インストーラーと同じもの。`_internal/llama/` にも、`msvcp140_1.dll` のほかの 3 つが入る）
- `_internal/` - 必要な依存ファイル
- `VRCT-sidecar.exe` - `VRCT_SIDECAR=1` で作った版だけに入るバックエンド

## ライセンス

プロジェクトのライセンスについては、`LICENSE` ファイルを参照してください。
