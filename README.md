# GuitarPhys

[![Release](https://img.shields.io/github/v/release/puchinya/soraoto_dsp_guitar_phys)](https://github.com/puchinya/soraoto_dsp_guitar_phys/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Rust](https://img.shields.io/badge/Rust-no__std-orange?logo=rust)
![WebAssembly](https://img.shields.io/badge/WebAssembly-simd128-654FF0?logo=webassembly&logoColor=white)

Rust で書かれた、6 弦アコースティックギターの物理モデリング音源です。

録音サンプルを使わず、弦の振動・ボディの共鳴・部屋の響きをすべて計算で合成します。soraotoDSL Plugin ABI 1.0 (`soraoto.plugin.v1`) に準拠した WebAssembly プラグインとして、`soraoto_dsl` と `vscode-guitar-dsl` で動作します。

## 特徴

- **物理モデルによる発音**: デジタルウェーブガイドによる弦振動、弦同士の共鳴、ボディとの相互作用を再現
- **4 種類のギターモデル**: Dreadnought / Fingerstyle OM / Bright Pick / Nylon Classical
- **木材と弦の切り替え**: Rosewood / Mahogany、Phosphor Bronze / 80/20 Bronze
- **豊富な表現**: 10 プリセット、37 パラメータ、15 アーティキュレーションと、人間らしいコードストローク
- **組み込みやすい設計**: `#![no_std]`・ヒープ不使用・ホストインポート 0 で、同じ入力からは常に同じ音を出力

## インストール

ビルド済みの `guitar-phys.wasm` を [Releases](https://github.com/puchinya/soraoto_dsp_guitar_phys/releases/latest) からダウンロードできます。

## クイックスタート

手元で音を確認するには、[Rust](https://www.rust-lang.org/tools/install) をインストールして次を実行します。

```bash
git clone https://github.com/puchinya/soraoto_dsp_guitar_phys.git
cd soraoto_dsp_guitar_phys
cargo run --release -p guitar-phys-cli
```

デモ演奏の WAV ファイル（48 kHz / 16-bit ステレオ）が `samples_out/` に出力されます。

### 曲を指定してレンダリングする

`.guitardsl` ファイルを指定すると、その曲だけをレンダリングします。

```bash
cargo run --release -p guitar-phys-cli -- --song samples/sample_gozen0jino_page.guitardsl
```

| オプション | 内容 |
| --- | --- |
| `--song <path>` | 指定した `.guitardsl` のみレンダリング |
| `--electric` | エレキギターのデモのみレンダリング |
| `--acoustic-bass` | アコースティックベースのデモのみレンダリング |
| `--upright-bass` | ウッドベースのデモのみレンダリング |
| `--ukulele` | ウクレレのデモのみレンダリング |
| `--mandolin` | マンドリンのデモのみレンダリング |
| `--twelve-string` | 12弦ギターのデモのみレンダリング |
| `--banjo` | バンジョーのデモのみレンダリング |
| `--bass` | エレキベースのデモのみレンダリング |
| `--eval-songs` | 評価用サンプル曲のみレンダリング |
| `--strum-speed <value>` | ストロークの速さ |
| `--strum-tempo-sync <value>` | ストローク速度のテンポ追従量 |
| `--strum-vel-speed <value>` | ベロシティによるストローク速度の変化量 |
| `--strum-curve <value>` | ストロークの加減速カーブ |
| `--strum-up-strings <count>` | アップストロークで鳴らす弦数 |
| `--strum-humanize <value>` | ストロークの揺らぎ |
| `--chord-change-gap <value>` | コードチェンジ時の音の切れ目 |

各パラメータの詳細は[音源仕様書](docs/specs/audio-engine-spec.md)を参照してください。

## WebAssembly のビルド

Rust に加えて Python 3 が必要です（追加パッケージは不要）。

```bash
# 初回のみ: ビルドターゲットを追加
rustup target add wasm32-unknown-unknown

# メタデータと Body IR を生成
python3 tools/generate_metadata.py
python3 tools/generate_body_irs.py

# ビルドしてカスタムセクションを埋め込む
cargo build -p guitar-phys-wasm --target wasm32-unknown-unknown --release
python3 tools/append_custom_sections.py \
  --input target/wasm32-unknown-unknown/release/guitar_phys_wasm.wasm \
  --output dist/guitar-phys.wasm \
  --descriptor target/generated/guitar-phys_descriptor.cbor \
  --interface metadata/interface.soraoto
```

`dist/guitar-phys.wasm` が生成されます。

## テスト

```bash
# ユニットテスト・音響回帰テスト
cargo test -p soraoto-plugin-abi -p plucked-string-core -p acoustic-guitar-core -p electric-guitar-core -p electric-bass-core -p acoustic-bass-core -p upright-bass-core -p ukulele-core -p mandolin-core -p twelve-string-core -p banjo-core

# ABI 適合テスト（Node.js が必要。先に WebAssembly をビルドしてください）
node tests/wasm/abi-conformance.test.mjs

# 出力 WAV のノイズ検査（先にデモをレンダリングしてください）
python3 tools/analyze_samples.py --check
```

## ディレクトリ構成

```text
crates/
  plucked-string-core/   撥弦楽器に共通の物理モデル（弦・胴・ブリッジ・ストローク）
  acoustic-guitar-core/  アコースティックギターの音源エンジン（ABI 非依存）
  electric-guitar-core/  エレキギターの音源エンジン（ABI 非依存、アンプは含まない）
  electric-bass-core/    エレキベースの音源エンジン（ABI 非依存、アンプは含まない）
  acoustic-bass-core/    フレット付きアコースティックベースの音源エンジン（ABI 非依存、部屋の響きは含まない）
  upright-bass-core/     ウッドベース（ピチカート）の音源エンジン（ABI 非依存、部屋の響きは含まない）
  ukulele-core/          ウクレレの音源エンジン（ABI 非依存、部屋の響きは含まない）
  mandolin-core/         マンドリンの音源エンジン（ABI 非依存、部屋の響きは含まない）
  twelve-string-core/    12弦ギターの音源エンジン（ABI 非依存、部屋の響きは含まない）
  banjo-core/            バンジョーの音源エンジン（ABI 非依存、部屋の響きは含まない）
  guitar-phys-wasm/      WebAssembly プラグイン
  guitar-phys-cli/       WAV レンダラ
  soraoto-plugin-abi/    Plugin ABI 1.0 の型定義と CBOR コーデック
metadata/              パラメータ・プリセット・インターフェースの定義
samples/               サンプル曲（.guitardsl）
tools/                 生成・検査用スクリプト
tests/wasm/            ABI 適合テスト
docs/                  仕様書・設計書
```

## ドキュメント

- [ドキュメント目次](docs/README.md)
- [音源仕様書](docs/specs/audio-engine-spec.md): プリセット、パラメータ、アーティキュレーション
- [物理モデル・数理仕様書](docs/specs/physical-model-spec.md): 合成アルゴリズムと数式
- [実装・最適化設計書](docs/design/dsp-architecture.md): クレート設計、メモリ管理、SIMD 最適化
- [v1.0.0 完了仕様書](docs/specs/v1-finish-line.md): v1.0.0 の対象範囲と完了基準

## コントリビューション

不具合の報告や提案は [Issues](https://github.com/puchinya/soraoto_dsp_guitar_phys/issues) へ、修正は Pull Request でお送りください。パラメータやプリセットを変更する場合は、`metadata/` の定義を編集してから生成スクリプトを再実行してください。

## ライセンス

[MIT License](LICENSE)
