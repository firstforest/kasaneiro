# かさねいろ(kasaneiro)

水彩画を描くための、自分用のお絵描きツールです。名前は「色を重ねる」と、平安時代の配色「襲(かさね)の色目」から。

<p align="center">
  <img src="docs/images/ui-screenshot.png" width="700" alt="かさねいろの画面 — 左に水彩ブラシ・色作り・パレット、中央にキャンバス、右にレイヤーパネル">
</p>

## できること

- **にじみ** — 濡れているうちに隣に別の色を置くと、自然に混ざってグラデーションになります
- **重ね塗り** — 乾いた色の上に塗ると、下の色が透けて見えます
- **削り** — 塗った色を水で浮かせて抜いたり、完全に消したりできます

ほかにも、下書き → ペン入れ → 色塗りの流れ、線画の移動・拡大縮小・回転、レイヤー、筆圧対応ペン、紙の質感、絵の具を乾かす操作、元に戻す/やり直しなどに対応しています。描きかけの絵は濡れた状態のまま保存でき、翌日に続きを描けます。PNG 画像としても書き出せます。

## 使い方

Windows で、ペンタブレット(Windows Ink 対応)での利用を想定しています。

1. [Releases](https://github.com/firstforest/kasaneiro/releases) から最新の zip をダウンロードして展開します
2. フォルダの中の `kasaneiro.exe` を起動します
3. 初回に「Windows によって PC が保護されました」と出たら、「詳細情報」→「実行」を押します

### 描くと音が鳴る(かさねおと)

1. 同じフォルダの `kasaneoto.exe` を起動しておきます
2. かさねいろの左下の「🎵 かさねおとへ送る」を入れて描きます

テンポや和音、旋律は `assets/music/default.json` で変えられます。保存すると鳴らしたまま反映されます。

### ブラウザ版(試作)

[https://firstforest.github.io/kasaneiro/](https://firstforest.github.io/kasaneiro/) を WebGPU 対応のブラウザ(Chrome / Edge 113 以降)で開くと、インストールせずに試せます。描いた絵は、作品ファイルや PNG としてダウンロードできます。作品ファイルは開き直して続きを描けます。スポイト、名前を付けた設定プリセット・パレット・色の保存、自動バックアップは使えません。

## ライセンス

無料で使えます。ただし混色に [mixbox](https://github.com/scrtwpns/mixbox)(CC BY-NC)を使っているため非商用で、描いた絵の商用利用は保証しません。

## 開発者向け

[mise](https://mise.jdx.dev/) を入れて `mise run run` で起動します(タスク一覧は `mise tasks`)。`v*` のタグを push すると、配布用の zip を添付した GitHub Release が作られます。実装状況や設計は [docs/status.md](docs/status.md) から辿れます。
