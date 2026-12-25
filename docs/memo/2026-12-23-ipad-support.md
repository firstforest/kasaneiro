# Web 版を iPad + Apple Pencil で使うための調査

2026-12-23 時点。前提は [2026-12-21-web-prototype.md](2026-12-21-web-prototype.md)。コードは変えていない。iPad 実機は触っておらず、「実測」は Mac Studio(M2 Ultra、macOS 27.2)で確かめたこと、「資料」は公開情報、「推定」はコードと計算からの見込み。

## 結論

- **描くだけなら、いまのビルドのまま iPad で動く見込みが高い**。Mac の Safari 27.2 で、WGSL と wgpu の設定を変えずに起動し、筆圧による太さの変化と、黄と青が緑に混ざるところまで動いた
- **道具として使うには「入力」と「読み戻し・保存」の2つが要る**。指でも線が出る、手のひらが先に触れるとペンが効かない、拡大・移動の手段が無い、スポイトと保存が失敗する
- **配信は Tailscale が一番楽**。いまの `mise run web` の証明書は、iPad に入れて信頼しても Apple の要件を満たさない
- **キャンバスは 512・A6・1024 から始める**。2048 と A4 はテクスチャだけで約 1.3〜1.4 GiB あり、タブごと落ちるおそれがある
- **iPad の Chrome でもよいが、近道にはならない**。中身は Safari と同じ WebKit で、制限も同じと見ておく(推定)
- **iPad を MacBook Air の Sidecar につなぐ案は、先に試す価値がある**。証明書・メモリ・iPad 版 Safari の問題を避けられる。筆圧がブラウザに届くかが分かれ目(→ [代替案](#代替案-macbook-air-につなぐsidecar))

| 観点 | 結論 | 確度 |
|---|---|---|
| 1. WebGPU | 使っている機能・上限・形式はすべて通る。長時間使用時のメモリ増加だけ注意 | Mac の Safari で実測 |
| 2. https | Tailscale > mkcert > 自作 CA。いまの自己署名証明書は作り直しが要る | 証明書の検証は実測、iPad の操作は資料 |
| 3. Pencil・タッチ | 筆圧は届く見込み。ペンと指の区別・間引かれた点・2本指操作は自前で足す | 合成イベントで実測 |
| 4. メモリ | 1024 までは現実的。2048 / A4 は確保量を減らしてから | 確保量は実測と計算、上限は実機次第 |
| 5. 保存 | OPFS を土台に、書き出しはダウンロードか共有シート | API の有無は実測 |

## 1. WebGPU の対応状況

iPadOS 26 の Safari から既定で有効([WebKit](https://webkit.org/blog/17333/webkit-features-in-safari-26-0/))。それより前の iPadOS では使えない。

**コードとの照合**(Safari 27.2 / Mac で実測)

| 使っているもの | Safari |
|---|---|
| 必須 feature | 要求は空。`CLEAR_TEXTURE` は wgpu の WebGPU バックエンドが報告しないので、ゼロ埋めの `write_texture` に回る |
| limits(wgpu の既定値 + `max_texture_dimension_2d` 8192) | device の作成に成功(Mac のアダプタは 16384) |
| `rgba32float` / `rgba16float` の書き込み、`r32float` の読み書き storage texture | 成功 |
| compute 32 本 + render 5 本のパイプライン | 全部できた。検証エラーなし |

`r32float` の読み書きと 8192 は WebGPU の標準の範囲なので、iPad でも通る見込み。

**既知の不具合**

- **長く使うと GPU プロセスのメモリが増え続ける**([329399](https://bugs.webkit.org/show_bug.cgi?id=329399))。同じ `TextureView` を多数の command encoder で使い回すと起きる。かさねいろは起動時に作った view を毎フレーム使うので当てはまる。修正は 2026-11-04 に WebKit 本体へ入ったが、どの Safari に載ったかは確認できていない。Mac での試験は 30 秒弱・約 1,000 フレームと短く、増加は見えなかった
- 表示のちらつき([301627](https://bugs.webkit.org/show_bug.cgi?id=301627))は 26.4 で解消。複数の command buffer を同時に流すと詰まる件([311598](https://bugs.webkit.org/show_bug.cgi?id=311598))は 26.3.1 で起き、26.4 で安定したと報告がある。**iPadOS は 26.4 以降、できれば最新にする**

**試験の限界**: Safari のウィンドウが非表示扱いだったので、`requestAnimationFrame` をタイマーに差し替えて描かせた。画面への表示と、本来のフレームレートは確かめていない。30 秒ほどで止まったが、アプリを含まない対照ページも同じように絞られたので、非表示タブの制限とみている。

**iPad の Chrome**: WebKit の WebView にも WebGPU は 26 から入っている([MDN の互換データ](https://raw.githubusercontent.com/mdn/browser-compat-data/main/api/GPU.json))。Chrome で動くと明記した資料は見つからなかった。自分で入れた証明書を Chrome が信頼するかも未確認。

## 2. https と証明書

**いまの証明書はそのままでは使えない**。`serve.sh` と同じコマンドで作った証明書を、それ自体をルートとして macOS の `security verify-cert` にかけると `Invalid Extended Key Usage for policy` になった。Apple は TLS サーバー証明書に `serverAuth` の EKU と 825 日以内の有効期間を求める([Apple](https://support.apple.com/en-us/103769))。CA を作り、EKU 付きのサーバー証明書に署名させる形なら検証を通った。

| 方法 | iPad 側の手間 | 評価 |
|---|---|---|
| **Tailscale Serve** | Tailscale を入れてログインするだけ | **おすすめ**。正規の証明書が付き、プロファイルが要らない。IP が変わっても URL が同じ。[tailnet の中だけに公開される](https://tailscale.com/kb/1312/serve) |
| mkcert | CA の導入と信頼設定を1回 | Tailscale を入れたくないときの次点。証明書の要件は mkcert が満たす。IP が変わったら証明書だけ作り直す |
| 自作 CA(openssl) | mkcert と同じ | 道具は増えないが、`serve.sh` に書く量が増える |
| 警告を越えて開く | 警告で「このWebサイトを閲覧」 | 設定は要らないが、`navigator.gpu` が出るか未確認 |

mkcert・自作 CA を使う場合の iPad の手順([mkcert](https://github.com/FiloSottile/mkcert)、[Apple](https://support.apple.com/102390)):

1. CA の証明書(mkcert なら `mkcert -CAROOT` のフォルダの `rootCA.pem`)を AirDrop で送る。**`rootCA-key.pem` は渡さない**
2. 設定 →「プロファイルがダウンロードされました」→ インストール
3. 設定 → 一般 → 情報 → 証明書信頼設定 で、その CA を有効にする。2 だけでは信頼されない

## 3. Apple Pencil とタッチ

**API**([MDN の互換データ](https://raw.githubusercontent.com/mdn/browser-compat-data/main/api/PointerEvent.json)): `pressure`・`tiltX/Y` は Safari 13 から、`getCoalescedEvents`・`getPredictedEvents`・`altitudeAngle` は 18.2 から。`pointerrawupdate` は無い。

**いまの入力経路**: iPad の Safari は1回の接触で Pointer Events と Touch Events の両方を出す。eframe は `touchstart` などを筆圧(`Touch.force`)付きで egui に渡すので、Mac の Chrome と違い、`web_pen` ではなく Windows と同じ `PenSource` が主に働く。

iPad と同じ順(pointer → touch)の合成イベントを headless Chrome に流した結果:

| 操作 | 結果 |
|---|---|
| ペンで1本 | 筆圧どおりに太さが変わる |
| 指で1本 | 最も細い線が出て、描き始めに最大の太さの丸い跡が付く |
| 手のひらが触れたままペンで1本 | **ペンの線が出ない**。手のひらの位置に丸い跡が付く |

- 丸い跡は、eframe が `pointerdown` の処理中に UI を1回動かすのが原因とみられる。その時点では touch が届いておらず、`MouseSource` が筆圧 1.0 で描き始める
- 手のひらでペンが消えるのは、`PenSource` が最初に触れた1本だけを追い、ペンか指かを見ないため。egui の Touch には種類の情報が無いので、`pointerType` を自分で読む必要がある。iPadOS が手のひらをどこまで弾くかは実機で見る
- 間引かれた点を拾っていないので、速い線は角ばりうる。Pencil は最大 240Hz で取れるという報告がある([Apple Developer Forums](https://developer.apple.com/forums/thread/689375))

**ブラウザの既定動作**

- スクロール・ズーム: canvas の `touch-action: none` と、eframe が touch / gesture イベントで呼ぶ `preventDefault` で止まる見込み
- 長押しメニュー・選択: `contextmenu` は eframe が止めるが、iPadOS の吹き出しと文字選択には CSS の `-webkit-touch-callout: none` と `-webkit-user-select: none` を足すのが安全
- 画面の端からのスワイプ(戻る・Dock)はページから止められない。ホーム画面に追加して全画面で開くと減らせる
- スクリブルが描き始めを取ることがある。設定 → Apple Pencil で切れる

**キーボードが無いと使えない操作**: 表示の回転(Shift+ホイール)・移動(Space+ドラッグ)・太さの変更(Ctrl+Alt+ドラッグ)・**色の持ち替え(Shift+スウォッチ)**・早送り(F)。拡大もホイールだけで、2本指の操作は無い。

## 4. メモリ

乾いた層 8 枚分の `rgba32float` などを、キャンバスを作った時点で全部確保する。シミュ格子は 1 テクセル 292 B、レンダ格子は 40 B。

| キャンバス | テクスチャ | うち乾いた層 | iPad での見込み |
|---|---|---|---|
| 正方形 512 | 83 MiB | 32 MiB | 問題なし |
| A6 縦 | 304 MiB | 102 MiB | 使える見込み |
| 正方形 1024 | 332 MiB | 128 MiB | 使える見込み |
| 正方形 2048 | 1,328 MiB | 512 MiB | 落ちるおそれ |
| A4 縦 | 1,426 MiB | 478 MiB | 落ちるおそれ |

混色皿の約 21 MiB が別に加わる。既定の 512 の実測は合計 104.75 MiB で、計算と合う。wasm のファイルは 11.6 MB、実行時の wasm メモリは 13.4 MiB で、**問題になるのは wasm ではなくテクスチャ**。

- iPad の上限は公開された固定値が無い。iPhone では 1 プロセス 1.5 GB 前後の目安や、[2 GB で落ちた記録](https://discourse.threejs.org/t/memory-limit-crash-on-ios-26/86978)があり、iPad は機種ごとにそれより高いとされる
- wasm メモリは一度増えると縮まない。2048 では紙の生成(64 MiB)やゼロ埋め(64 MiB)のバッファで増える
- 減らすなら乾いた層から。使う枚数だけ確保すれば、2048 で最大 512 MiB 減る

## 5. 保存方式

Safari には `showSaveFilePicker` が無い。OPFS と `createWritable`、`navigator.share`、`VideoEncoder` は有った(Safari 27.2 / Mac で実測)。

| 方式 | iPad での向き |
|---|---|
| **OPFS** | **土台にする**。上書き・一覧・自動保存ができる。容量は[ディスクの最大 60%](https://webkit.org/blog/14403/updates-to-storage-policy/) |
| **ダウンロード / 共有シート** | **書き出し口として併用**。「ファイル」アプリや iCloud Drive に出せ、Windows 版と `.kasane` を行き来できる。読み込みは `<input type=file>` |
| IndexedDB | OPFS で足りるので使わない |
| File System Access API | 使えない |

- **7 日ルール**: Safari は、7 日間操作の無いサイトの保存データを消す。ホーム画面に追加した Web アプリは対象外([WebKit](https://webkit.org/tracking-prevention/))。OPFS は対象の一覧に名前が無いが、消える前提で考える。**ホーム画面に追加して使い、大事な絵は書き出す**
- ホーム画面版と Safari のタブではデータが別になる
- どの方式でも、**GPU からの読み戻しの非同期化が先に要る**。いまは作品保存も PNG 書き出しも失敗する

## 代替案: MacBook Air につなぐ(Sidecar)

iPad を Mac の2枚目の画面にし、アプリは Mac 側で動かす。

- **良い所**: iPad 側に証明書もアプリの対応も要らない。メモリは Mac のものを使える。キーボードのショートカットもそのまま使える
- **Mac のネイティブ版では筆圧が出ない**。winit 0.30 の macOS 版が拾うのはトラックパッドの押し込みだけで、ペンの筆圧は egui に届かない。**Web 版を Mac の Chrome で開く**なら `web_pen` が筆圧を拾える可能性がある
- **未確認**: Sidecar の Pencil がブラウザに `pointerType: "pen"` と筆圧付きで届くか。資料は見つからなかった
- **条件**([Apple](https://support.apple.com/en-us/102597)): MacBook Air は 2018 年以降、同じ Apple Account でのサインイン。無線でも USB でもよい。指での操作は iPadOS 27 と macOS 27 の組み合わせで大きく広がった
- **弱点**: 2台要る。無線では遅延が出うる

## 必要な変更の一覧

規模は、小 = 1ファイル程度、中 = 1つの crate の中、大 = 複数の crate と設計判断にまたがる。

| # | 変更 | 規模 | 主な場所 | いつ要るか |
|---|---|---|---|---|
| 1 | 証明書: Tailscale の手順を案内する。または CA + EKU 付き証明書に作り替える | 小 | `web/serve.sh` | 実機で試す前(Tailscale なら変更なしでよい) |
| 2 | 長押し・選択の抑止 CSS、ホーム画面用の meta / manifest / アイコン、非対応時の案内文に Safari 26 を足す | 小 | `web/index.html` | 最初 |
| 3 | Web 用の入力を作る: `pointerType` でペンと指を分け、`getCoalescedEvents` の点と筆圧を使い、ペンだけで描く | 中 | `crates/app/src/input.rs` | 最初 |
| 4 | 2本指で拡大・移動・回転 | 中 | `crates/app/src/ui/canvas.rs`、`crates/canvas` | 最初 |
| 5 | キーが要る操作のボタン(色の持ち替え・早送り・太さ) | 小〜中 | `crates/app/src/ui/`、`crates/keymap` | 最初 |
| 6 | iPad では 2048 / A4 を選ぶ前に警告する | 小 | `crates/app/src/ui/` | 最初 |
| 7 | GPU 読み戻しの非同期化(スポイト → PNG → 作品保存の順) | 大 | `crates/gpu`、`crates/app` | スポイトを使うとき。8・9 の前提 |
| 8 | PNG・`.kasane` の書き出しと読み込み(ダウンロード / 共有 / ファイル選択) | 中 | `crates/store`、`crates/app` | 絵を残すとき |
| 9 | OPFS への保存・一覧・自動保存(store の非同期化) | 大 | `crates/store`、`crates/app` | 続けて使うとき |
| 10 | 乾いた層を使う枚数だけ確保する | 中〜大 | `crates/gpu/src/init.rs` ほか | A4 / 2048 を使うとき |
| 11 | リーク対策(view を定期的に作り直す) | 中 | `crates/gpu` | 実機で増加が見えたときだけ |
| 12 | 傾きで筆の当たり方を変える | 中 | `crates/brush`、`crates/app` | 任意 |

進める順は、実機確認 → 1〜6(描ける)→ 7・8(残せる)→ 9・10(普段使い)。Sidecar で筆圧が出て使い心地もよければ、2〜6 と 9〜11 は急がなくてよい。

## 実機で確かめる手順

結果は OK / NG と、NG なら画面の文言を控える。

### 準備

1. iPad の 設定 → 一般 → 情報 で、機種と iPadOS のバージョンを控える(26.4 以降が望ましい)
2. iPad に Tailscale を入れ、Mac Studio と同じアカウントでログインする
3. Mac Studio で配信する

   ```sh
   mise run web
   # 別の端末で。ポートは tailscale serve status で空きを確かめる
   tailscale serve --bg --https=8445 https+insecure://localhost:8743
   ```

4. 終わったら `tailscale serve --https=8445 off` で止める

### A. Safari(20 分)

`tailscale serve` が表示した `https://<Mac の名前>.<tailnet>.ts.net:8445/` を開く。

1. **起動**: 画面が出るか。出なければ表示された文言
2. **筆圧**: 黄の四角をタップし、弱 → 強で1本引く。だんだん太くなるか
3. **にじみ**: 青の四角もタップし、黄の線に交差させる。緑に混ざるか
4. **速い線**: 素早く円を描く。角ばらないか、遅れないか
5. **手のひら**: 手を画面に置いて描く。線が出るか、丸い跡が付かないか
6. **指**: 指でなぞる、2本指で広げる、長押しする。画面のスクロール・ズーム、メニューや虫めがねが出ないか
7. **大きさ**: 「ファイル」の新規キャンバスで A6 → 1024 → 2048 → A4 の順に作り、それぞれ1本描く。どこで落ちるか・重くなるか。落ちるとページが再読み込みされる
8. **長時間**: 512 で 20〜30 分描く。だんだん重くなる・再読み込みされることがないか
9. **ホーム画面**: 共有 →「ホーム画面に追加」から開き、1〜3 が同じように動くか

### B. Chrome(5 分)

同じ URL を iPad の Chrome で開き、A の 1〜3 を見る。

### C. MacBook Air + Sidecar(10 分)

1. MacBook Air のコントロールセンター → 画面ミラーリング で iPad を選ぶ
2. MacBook Air を Tailscale につなぎ、Chrome で A と同じ URL を開いて iPad の画面へ移す
3. Pencil で A の 2〜4 を見る。**太さが変わらなければ、筆圧は届いていない**
4. 有線と無線で遅れを比べる

### D. 証明書の警告を越える方法(任意、3 分)

Tailscale を使わず `https://<Mac の LAN の IP>:8743/` を開き、警告で「詳細を表示」→「このWebサイトを閲覧」と進む。起動すれば、試すだけなら証明書の準備は要らない。
