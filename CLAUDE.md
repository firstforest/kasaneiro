# CLAUDE.md

## プロジェクト概要

**かさねいろ(kasaneiro)** — Rust + wgpu 製の水彩シミュレーションペイントツール(個人用。本体は Windows 版で、WebGPU で動く Web 版の試作がある)。名前は「色を重ねる」+ 襲の色目から。3つのコア要件 = **wet-on-wet**(色が馴染むグラデーション)/ **グレージング**(乾いた色の上に綺麗に重なる)/ **削り**(リフト+完全消去の2ツール)。ドキュメント・コミットメッセージは日本語。

## ドキュメントの役割(作業開始時にまず status.md を確認する)

| ドキュメント | 役割 |
|---|---|
| [docs/status.md](docs/status.md) | **現在の実装状況の正典**(現在地の要約・マイルストーン表・装備表・既知の課題)。作業開始時にまず読む |
| [docs/checks/](docs/checks/) | **まだ済んでいない要目視確認**。まとまりごとに1ファイルで、ファイル名は `YYYY-MM-DD-<内容>.md` |
| [docs/changelog/](docs/changelog/) | 実装の経緯を残す変更ログ。PR ごとに1ファイルで、ファイル名は `YYYY-MM-DD-<内容>.md`。現状の説明は status.md に書き、ここには混ぜない。この方式に変える前の分は [docs/changelog.md](docs/changelog.md) にある |
| [docs/requirements.md](docs/requirements.md) | 要件仕様(3要件の判定基準・ツール構成・UI/入力要件・非機能要件) |
| [docs/design.md](docs/design.md) | **「なぜそうしたか」の正典**(設計原則・試行錯誤ループ H1〜H6 の狙い・サブシステムごとの設計判断と理由・先送り判断 §4) |
| [docs/architecture.md](docs/architecture.md) | **「どうなっているか」の正典**(スタック・モジュール構成・GPU リソースと binding・パス順序・シェーダー一覧・保存形式)。理由は書かず design.md へリンクする |
| [docs/parameters.md](docs/parameters.md) | 全パラメータ(`SimParams`)と顔料個性 ρ/ω/γ/μ のリファレンス(既定値・UI 範囲・意味・実効式) |
| [docs/script.md](docs/script.md) | 台本(`mise run draw` で描く絵の筆の動き)の書き方 |
| [docs/note/00-overview.md](docs/note/00-overview.md) | 技術ノートの起点。再利用できる知見と最新の情報だけを置く(要素技術の調査・実装で確かめた仕組み)。設計判断に迷ったら参照 |
| [docs/memo/](docs/memo/) | 時系列が意味を持つ記録(その時点の検討・比較・試行錯誤の経緯)。ファイル名は `YYYY-MM-DD-<内容>.md` |

**書き方の規則:**

- memo/ と変更ログ(changelog/ と changelog.md)以外は**最新の情報と判断だけ**を書く。古くなった記述は「追記」で書き足さず本文を書き換え、本文を肥大化させない(コードコメントも同じ)
- その時点の検討や経緯として残したいものは memo/ に日付つきの新しいファイルとして置き、note からは必要ならリンクする。memo は書いた時点の記録なので後から現状に合わせて直さない
- note に当時の計画・ロードマップ・「〜に決定」のような判断の経緯を混ぜない。今も通用する結論だけを note に書き、経緯は memo へ

**更新規則(コード変更と同じコミットで):**

- マイルストーン・装備(H1〜H6)を進めたとき、ツール・UI・ファイル形式・主要な仕組みが変わったときは **status.md** の該当節を現状に書き換える(古い記述は併記せず置き換える)
- 要目視確認の項目が増えたら **checks/** に新しいファイルとして足し(1行目は `# <何の変更か>(<日付>)`、続けて確かめることの箇条書き)、確かめた項目は消す。全部済んだらファイルごと消す。並行する PR がぶつかるので、status.md には書かず、一覧も作らない
- 経緯として残したいこと(何を・なぜ変えたか、その時点の要目視確認)は **changelog/** に PR ごとの新しいファイルとして置く(1行目は `# <何を変えたか>(<日付>)`。要目視確認があれば日付の後に書く)。並行する PR がぶつかるので、changelog.md とほかの PR のファイルには書き足さず、一覧も作らない
- `SimParams` のパラメータや顔料を追加・変更したら **parameters.md** を更新する
- パス順序・テクスチャ構成・モジュール構成・シェーダーが変わったら **architecture.md** を更新する
- 設計判断(方式の選択とその理由)を新しく決めた/変えたとき、先送り判断を採った/片付けたときは **design.md** を更新する。architecture.md には M番号などの経緯タグを付けない

## コマンド

- Rust は mise で管理(`mise.toml`、rust 1.96.0)
- ビルド・実行は mise タスク: `mise run run` / `test` / `test:quick` / `test:unit` / `test:engine` / `test:e2e` / `test:changed` / `bench` / `lint` / `release` / `web` / `web:build`(定義は `mise.toml`)
- 直接なら `mise exec -- cargo run` / `cargo test --workspace` / `cargo clippy --workspace`。別の実行ファイルは `cargo run --bin draw` のように `--bin` で選ぶ(`-p` で選ぶと依存 crate の機能の組み合わせが変わり、wgpu などの作り直しが起きる)
- workspace 構成(crate の一覧と依存の向き)は [docs/architecture.md](docs/architecture.md) §2
- **Web 版(試作)**: `mise run web` で wasm にビルドして 0.0.0.0 の https(自己署名証明書)で配信し、LAN の IP の URL を表示する。`mise run web:build` はリリースビルド(`target/web-dist-release/` に静的ファイル一式)で、main への push で GitHub Pages に公開される(`.github/workflows/pages.yml`)。作品・PNG・制作過程の動画はダウンロードで保存し、作品はファイルを選んで開く([crates/app/src/web_files.rs](crates/app/src/web_files.rs))。GPU の読み戻しは同期で待てないので `gpu::Readback` の `poll` で受け取る。動画は画面のキャンバスで記録を流し直して撮り、ブラウザの WebCodecs で作る([crates/app/src/web_video.rs](crates/app/src/web_video.rs))。スポイトは同期の読み戻しのままなので失敗し、ホットリロードも無い。詰まった点と残課題は [docs/memo/2026-12-21-web-prototype.md](docs/memo/2026-12-21-web-prototype.md)
- 絞って回す: `cargo test -p layers` など crate 単位(ドメイン crate と gpu-wire / work / journal / store は wgpu をリンクしないので数秒。まとめて回すのは `mise run test:quick`)/ `cargo test --workspace --test shader_compile` / `cargo test --workspace --test engine_watercolor wet_on_wet`(テスト名の部分一致)。`--test` で絞るときも `--workspace` を付ける(外すと依存 crate の機能の組み合わせが変わり、`mise run test` との間で作り直しが起きる)
- **コードを変えている間のテストは `mise run test:changed`**。画面・エンジン・E2E のうち、`origin/main` から変えた所に関わるものだけを回し、画面だけの変更ならエンジンのテストを飛ばす(`-- --list` で一覧だけ)。CI は毎回すべて回す
- **かさねおと**(描く操作で音を鳴らす別の実行ファイル): `mise run oto` で待ち受け、かさねいろの左下の「🎵 かさねおとへ送る」を入れて描く。音の調整は `mise run oto -- --play two-color-adjacent`(記録を繰り返し流す。`--layers 4` で乾いた層が4枚ある所から始まる)のまま `assets/music/default.json` を保存する(人に見せるときの設定は `--settings live`)。耳で聴けないときは `mise run oto -- --render <記録> <wav>` で書き出して確かめる
- **台本から絵を描く**: 絵を頼まれたら [docs/script.md](docs/script.md) の形で筆の動きを書き、`mise run draw -- <台本.json> --draft` で下描きして画像を Read で見て直し、最後に `--draft` を外して仕上げる。GPU が無いと何分もかかるので裏で走らせる
- リリース配布だけ `cargo build --release -p kasaneiro --features embed-assets`(WGSL と既定 JSON を exe に埋め込み、パス基準が exe 隣になる)。通常ビルドで付けるとホットリロードが無効になるので付けない
- コンパイル時間対策として、ワークスペースルートの Cargo.toml で依存クレートを opt-level 2・自前コードを opt-level 1、デバッグ情報を行番号だけにしている(profile はルートでのみ有効)。デバッガで変数を見るときは `CARGO_PROFILE_DEV_DEBUG=full` を付ける。Windows のリンカは `.cargo/config.toml` で `rust-lld` にしている
- `crates/km`(Kubelka-Munk 純関数)と `crates/mix`(mixbox 混色)は CPU 参照実装 + `cargo test` の対象
- WGSL は `cargo build` では検査されない。[tests/shader_compile.rs](tests/shader_compile.rs) が naga で全シェーダーをパース+検証し、[tests/sim_params_layout.rs](tests/sim_params_layout.rs) が `SimParams` の Rust 定義と `common.wgsl` の struct のフィールド名・順序・型の一致を検査する(uniform は bytemuck で生バイトのまま渡すので、ずれてもコンパイルは通る)
- **性能の計測**(GPU 必須): `cargo test --workspace --test perf_bench -- --ignored --nocapture` でキャンバスの全選択肢のフレーム時間・表示時間と、線画のライブ描画1フレーム・Undo の引き直し・キャンバスの作り直しの時間を表で出す([tests/perf_bench.rs](tests/perf_bench.rs))。性能に効く変更の前後で回す
- **解析用キャプチャ**: 不具合の報告は `mise run run:capture`(= `cargo run -- --capture`)で起動して再現し、閉じてもらう。起動した checkout の `target/capture/<日時>/` に `log.txt`(ストローク・ツール・パラメータ・乾燥操作・表示の変化を刻み番号付きで)・`strokes.json`(起動直後からの全ストローク)・`params_start/end.json`・`session.json`・終了時の `ui.png` / `canvas.png` / `work.kasane`(湿レイヤーを含む全状態)が残る。`mise run replay:capture` でいちばん新しいキャプチャを headless 再生して `replay.png` を書く(別のものは `KASANEIRO_CAPTURE=<dir>`)([crates/app/src/capture.rs](crates/app/src/capture.rs))
- **使い方のログ**: 通常の起動では UI の操作が `usage/<日時>.jsonl` に、F2 の印の画面が `usage/shots/` に残る(git 管理外、`KASANEIRO_USAGE=0` で取らない)。UI の使いにくさを調べるときは `mise run ui:usage` で集計するか、エージェント `usage-analyst` に頼む。キーでもできる操作のボタンを足したら `crates/usage/src/name.rs` の `BUTTONS` にも足す
- **テストは責務で置き場所を分ける**。画面の操作がエンジンへ正しい値を渡すか・部品の状態 = [tests/ui.rs](tests/ui.rs)(**GPU 不要**。計算をしないダミーの GPU で PaintApp を実入力で操作し、`Picture::sent_by` で渡した命令を、`rect_colors` で図形の色を見る)/ うまく描けるか = [crates/test-engine/tests/engine_watercolor.rs](crates/test-engine/tests/engine_watercolor.rs)(GPU 必須。headless でストローク再生 → 3要件を色相・明度の帯で判定)/ 操作の結果の絵 = [crates/test-studio/tests/studio_operations.rs](crates/test-studio/tests/studio_operations.rs)(GPU 必須。画面なしで `Studio` を操作)/ 画面から絵までの通し = [tests/e2e.rs](tests/e2e.rs)(GPU 必須。**最低限の保証だけ。ほかの3つで確かめられることは足さない**)。流体シェーダーの数値は固定せず「体験が壊れていないか」だけを見る回帰検知なので、調整で指標が外れたら `target/tmp/e2e/*.png` を見て、体験として正しければ閾値側を直す。UI 要素は AccessKit の名前で引くので、文字のないウィジェットを足すときは `widget_info` で名前を付ける

## コメント

- **ソースコードのコメントは基本書かない**。メソッド名・変数名・型で分かるように書く。残すのは、コードからは分からず、知らずに直すと不具合になる理由だけ(1〜2行)。設計の理由は design.md に書く
- 既にあるコメントの整理はスキル `tidy-comments`([.claude/skills/tidy-comments/SKILL.md](.claude/skills/tidy-comments/SKILL.md))で行う

## PR の出し方

- **実装の前に完了条件を書く**([.github/pull_request_template.md](.github/pull_request_template.md))。「何をしたら、どうなる」を1行ずつ書き、変更前に失敗し変更後に通るテストを条件ごとに付ける。テストにできない条件は「実機」と書く
- **コミットし終えたら `acceptance-reviewer` エージェントに照らし合わせてもらい**、報告を PR の「照らし合わせ」に貼る。渡すのは完了条件とベースのコミットだけで、実装の説明や結論は渡さない。コミットを足したら取り直す
- CI の後に「自動マージ可」か「要確認」のラベルと、理由のコメントが付く。**アプリの動きが変わらず「自動マージ可」の PR は、返事を待たずに Claude がマージする**(コメントにそう書かれる)。動きが変わる PR と「要確認」の PR は、ユーザーの返事を待つ。「自動マージ可」にするためにテストの期待値や振り分けの規則を緩めない

## 作業の効率化(この環境で詰まりやすい所)

- **Python で日本語を含むファイルを書き換えるとき**は、スクリプトを Write でファイルに書いて `python -X utf8 <file>` で実行する。`python - <<'EOF'` で標準入力から流すと cp932 として読まれ、マルチバイト文字が引用符を飲み込んで構文エラーや文字化けになる
- **整形は hook が行う**([.claude/settings.json](.claude/settings.json))。Edit / Write の後は書き換えたファイル、Bash の後は作業ツリーで HEAD から変更・追加された `.rs` に rustfmt がかかるので、Python や sed で書き換えても整形される
- **線画の確認は2通り**。描き味(手ぶれ補正・筆圧・Undo/Redo など、ポインタ入力から splat への変換を含む)は画面から引く: レイヤー名(「清書(ペン)」など)をクリックしてから `pen_path` で引き、渡した線は tests/ui.rs の `Picture::has_line`、絵は tests/e2e.rs の `canvas_color` の画像(`target/tmp/e2e/ui-*.png`)で見る。ラスタライズそのもの(レンダ格子での太さ・濃さ・縁、bbox dispatch、`line_block`)は headless で見る: `HeadlessCanvas::line_stroke` に splat 列を直接渡し、`read_line` か `export_image`(レンダ格子の書き出し画像)で確かめる。headless はポインタ入力の変換を通らない
- **UI(パネル・モーダル・ラベル・配置)を変えたら `ui-reviewer` エージェントに見せる**。画面だけ欲しいときは `mise run ui:gallery`(`target/tmp/ui-gallery/` に主な画面の PNG と部品表)。画面を足したら [tests/ui_gallery.rs](tests/ui_gallery.rs) にも足す
- **見た目の検査はレンダ格子の書き出し(`export_image`)とシミュ格子のスナップショット(`snapshot`)を使い分ける**。比 ≠ 1 のキャンバス(A6 縦・A4 縦)で線画・乾いた層の縁を見るなら `export_image`、流体の挙動だけなら `snapshot` で足りる
- **ストローク → splat の変換は、水彩が `brush::WetStroke`(本体・混色皿・記録の再生)、線画が `lineart::LineStroke`(ライブ描画と Undo の引き直し)の1か所ずつ**。app や replay に式を書き足さず、この2つを変える。線画を変えたら `pen_undo_redo_restores_same_lines` で引き直しとの一致を確かめる
- **キー・マウスの割り当ては `crates/keymap` の表に足し、app からは `keys::pressed` / `held` / `mouse_mods` で引く**。`egui::Key` や `modifiers.shift` を app に直書きすると操作説明とずれる(arch-check が検査する)

## 設計の核心原則: 試行錯誤の速度を最優先

品質はアルゴリズム選択ではなく**パラメータ調整の反復回数**で決まる。これを支える構造を壊さないこと:

- **仕様に関わるものはすべてドメインモデルの型で扱い、crate を概念ごとに細かく分ける**(design.md §3.1)。ツール・レイヤー・線画・Undo・表示・作品・記録などの状態と規則は各ドメイン crate の型のメソッドに置き、studio(操作の手順)・app(egui)・gpu(wgpu)はそれを呼ぶだけにする。ドメイン crate は wgpu / egui / ファイルに依存させない(GPU に送る形は gpu-wire、ファイル形式は work、置き場所は store)。この制約は `cargo test -p arch-check`([crates/arch-check/tests/architecture.rs](crates/arch-check/tests/architecture.rs))が検査し、crate を足したらその `CRATES` 表に1行足し、`Cargo.toml` に `[lints] workspace = true` を書く。ドメイン crate の構造体は全フィールド非公開が基本で、不変条件のない値だけ `DATA_TYPES` 表に足して公開する。絵・筆・パレットを変える操作は `studio` のメソッドに置き、画面からは1つ呼ぶだけにする(描いている途中の確認は `unless_painting`、絵を変える命令は `change_picture` を通す)。新しい仕様は、まず該当するドメイン crate(なければ新しい crate)に型と単体テストを足してから UI と GPU につなぐ
- **UI に言葉の説明を足さない**。分かりやすさはラベル・並び・色・状態表示・その場の見た目で作り、使い方の案内やおすすめの手順は書かない。文字で出すのは requirements.md §6 に挙げたものだけ
- **WGSL はビルドに埋め込まず `assets/shaders/` から実行時ロード**(ホットリロード H1)。シェーダーのコンパイルエラーでクラッシュさせず、オーバーレイ表示して直前の正常なパイプラインで続行する
- 全シミュレーションパラメータは単一の `SimParams` 構造体に集約し uniform buffer 化。**パラメータ追加 = フィールド1行 + スライダー1行 + WGSL 1行**の定型作業を維持する(手順と 16 バイト整列の保ち方は parameters.md §11)
- シェーダーは「Rust が生成する共有定数(`crates/gpu/src/prelude.rs` の `shader_prelude`)+ `common.wgsl`(`SimParams` / `Splat` の struct)+ 本体」を連結してコンパイルする(display だけ本体の前に混色エンジンの `mix_mixbox.wgsl` が入る)。compute シェーダーの追加は `crates/gpu/src/lib.rs` の `COMPUTE_SHADERS` 表に1行、パスの実行順は `crates/gpu/src/frame.rs` の `encode_frame()` が正典(headless のテストも同じ経路を通る)
- `assets/presets/*.json`(SimParams プリセット)・`assets/palettes/*.json`(パレット=4色一式)・`assets/pigments/*.json`(色単体ライブラリ)・`assets/strokes/*.json`(テストストローク)・`assets/music/*.json`(かさねおとの演奏の設定)・`assets/scripts/*.json`(台本)は **git にコミットする**
- マイルストーンの完了条件は数値ではなく「目で見て判定できる体験」(例: 黄+青を隣接させて緑に馴染むか)

## 先送り済みの判断(再検討トリガーが来るまで蒸し返さない)

design.md §4 の表が正典。要点: 混色は mixbox クレート(CC BY-NC、商用化時にライセンスフリーの混色(スペクトラル WGM / 二定数 K-M など)へ — **mixbox 依存は `crates/mix` と `mix_mixbox.wgsl` に隔離**(arch-check で強制))/ 流体は Curtis 簡略版(不安定なら Stam、表情不足なら LBM)/ 同時顔料数は 4ch のまま(多色化はレイヤーごとパレット記録で)/ ペン入力は Windows Ink のみ(WinTab 非対応)/ Web 版は試作を GitHub Pages で公開するところまで(作品はダウンロードと読み込みで保存する。ブラウザ内の保存は、ファイルを毎回選ぶのが煩わしくなったら。input・保存の trait 抽象は維持)。
