# Web 版(WebGPU)の試作: 詰まった点と残課題

2026-12-21 時点。「Web 化できるか・どこが詰まるか」を確かめる試作の記録。動かした範囲は水彩で1筆描いてにじむところまで(保存・動画・ホットリロードはスコープ外)。現状の要約は [status.md](../status.md) §4、再利用できる知見は [note/04](../note/04-platform-and-references.md) §5。

## 結果

- `wasm32-unknown-unknown` でビルドが通り、Chrome(macOS、WebGPU)でアプリ全体の UI が起動して、塗る・wet-on-wet(黄と青が交差部で緑に馴染み、時間とともに広がる)・筆圧での太さの変化まで確かめた。WGSL は手を入れずに Tint(Chrome の WebGPU)を通った
- 手を入れた所は cfg の切り分けだけで、ドメイン crate は1行も変えていない(ファイル・監視・ブロッキング待ちは store / gpu / app に閉じていたので、そこだけ直せば済んだ)

## 詰まった点(と取った対処)

| 症状 | 原因 | 対処 |
|---|---|---|
| 起動直後に panic「Mismatched pop_error_scope call」 | `rebuild_pipelines` のエラースコープを `pollster::block_on` で待てないので後回しにしたら、本体と混色皿の push / pop が入れ子にならなくなった | `pop()` 自体はその場で呼び、返る future の待ちだけを `spawn_local` へ回す。エラーはログに出るだけで、オーバーレイ表示・直前のパイプラインへの巻き戻しは効かない |
| 30 秒ほどでタブが固まる / 再読み込みで固まる | eframe の定期保存(`App::save`)が混色皿の湿レイヤーを読み戻し、`map_async` のコールバックを `mpsc::recv` で同期に待っていた。ブラウザではイベントループに戻るまでコールバックが来ないので永久に待つ | Web 版は混色皿を保存しない。同期の読み戻し(`recv_mapped`)は Web 版では待たずに Err を返す(固まる代わりに操作が失敗する) |
| 筆の中身の同期(`GpuBrush::sync`)が待てない | 同上 | Web 版は届いている最新の読み戻しを返す(数フレーム遅れうる) |
| ペンの筆圧が届かない | eframe の Web 版は Pointer Events をマウスとして渡し、`pressure` を捨てる(Touch の `force` は渡す) | canvas 要素に capture 段のリスナーを足し、`pointerType == "pen"` の `pressure` だけを覚えて MouseSource が使う(`app::web_pen`)。合成イベントで太さが筆圧に従うことは確かめた。実ペンは未確認 |
| LAN の別端末から WebGPU が使えない | `navigator.gpu` は安全なコンテキスト(https か localhost)にしか出ない | LAN の IP を SAN に入れた自己署名証明書で https 配信する(`mise run web`) |
| trunk serve の TLS でハンドシェイクが落ちる | macOS 版 trunk は native-tls で、自己署名証明書の RSA 鍵は読めるが接続が切れる / EC 鍵は読めない | trunk は `watch` でビルドだけさせ、配信は Python の `ssl` で包んだ静的サーバー(`web/https_server.py`)にした |
| trunk が Rust の変更で作り直さない | 監視の既定が Trunk.toml のあるディレクトリ(`web/`) | `[watch]` に `../src` `../crates` `../assets` を足した |

## 動かない・未確認のもの(残課題)

- **同期の GPU 読み戻しを使う操作が全部失敗する**: スポイト(筆に取る・色を拾う)・PNG 書き出し・スナップショット・作品保存・混色皿の保存。直すには読み戻しを非同期(要求 → 後のフレームで結果を受け取る)に作り直す必要がある。スポイトはコアの道具なので、Web 版を進めるなら最初に手を付ける所
- **保存・読み込み**: ファイルを持てない。既定の顔料・パレット・プリセット・ストロークは埋め込みから読むだけで、保存は「Web 版では保存できません」で失敗する(案は下)
- **動画書き出し**: ffmpeg の子プロセスと別スレッドに依存していて、Web では動かない。動かすなら WebCodecs(`VideoEncoder`)+ mp4 muxer、または MediaRecorder で canvas を録る
- **ホットリロード・UI スクショのトリガー**: ブラウザにファイル監視が無いので無効(シェーダーは常に埋め込み)
- **シェーダーエラーの扱い**: エラースコープを待てないので、壊れた WGSL を読んでも直前のパイプラインに戻らない(埋め込みなので実害は出にくい)
- **筆圧**: 実ペン(Wacom / Apple Pencil)では未確認。`getCoalescedEvents()` を使っていないので、速いストロークでは間引かれた点の筆圧が落ちる。傾き(`tiltX/Y`)も未使用
- **対応ブラウザ**: 確かめたのは macOS の Chrome だけ。WebGPU は Chrome / Edge 113+ 、Safari 26+(iPad 含む)、Firefox 141+(Windows)で入っているが、Safari・Firefox・iPad は未確認。index.html は `navigator.gpu` が無いときに理由(非対応 / 非 https)を表示する
- **自己署名証明書の警告を越えた https で WebGPU が出るか**は未確認(手元の Chrome は localhost の http で確かめた)。出なければ `tailscale serve`(ts.net の正規証明書)で配るのが手軽
- **ファイルサイズ**: リリースビルド(wasm-opt -Oz)で wasm 11.5 MB(gzip 5.1 MB)+ JS 150 KB。開発ビルドは 17 MB。内訳の大きい所は日本語フォント M PLUS 1p(1.7 MB、include_bytes)と egui / wgpu / naga。フォントのサブセット化・別ファイル化と、wgpu の WebGPU バックエンドだけに絞る(eframe の `wgpu` feature が webgl も引いている)のが削れる候補
- **性能**: 512 の既定キャンバスで描いている間に目立つ引っかかりは無かったが、計測はしていない(perf_bench 相当の Web 版は無い)。GPU タイムスタンプが使えないので、測るならフレーム時間を `performance.now()` で取る
- **キー割り当て**: ブラウザが先に取るキー(Ctrl+W / Ctrl+N / F1 など)は app に届かない。未確認
- **localStorage**: eframe の persistence で `dev_mode` / パレット / 筆の中身などは localStorage に残る(デスクトップと同じキー)

## 保存方式の案(未決定)

Web 版を続けるときに決める。どれも読み戻しの非同期化が前提(作品の中身は GPU のテクスチャにある)。

| 案 | やり方 | 良い所 | 気になる所 |
|---|---|---|---|
| A. ダウンロード / アップロード | 作品(.kasane)・PNG・プリセットを Blob にして `<a download>` で落とす。開くは `<input type=file>` | 実装が小さい。デスクトップ版と同じファイルを行き来できる。どのブラウザでも動く | 一覧・上書き保存が無い(毎回ファイルを選ぶ)。自動保存ができない |
| B. OPFS(Origin Private File System) | `navigator.storage.getDirectory()` にデスクトップと同じディレクトリ構成で置き、store の読み書きをそこへ向ける | 一覧・上書き・自動保存がデスクトップと同じ感覚で作れる。容量が大きい(数 GB 単位)。store の関数の形をほぼ保てる(非同期化は要る) | ブラウザの中に閉じ、ユーザーから見えない(書き出しは A が別に要る)。サイトのデータ消去で消える |
| C. File System Access API | `showSaveFilePicker` / `showDirectoryPicker` で選んだ実フォルダへ読み書きする | デスクトップ版の works/ と同じフォルダを直接使える | Chrome / Edge だけ(Safari・Firefox に無い)。起動ごとに権限の再許可が要る |

おすすめは B を土台に A を書き出し口として足す組み合わせ。どの案でも store を「同期の `std::fs`」から「非同期の trait」に変える作業が先に来る。
