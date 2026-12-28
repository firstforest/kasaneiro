# 依存クレートの機能をアプリとテストで揃え、二重のビルドをなくす(2026-12-28。要目視確認: Windows の筆圧・描き味と日本語入力)

ユーザーの「crateを綺麗に分割してビルドとか高速にできない？」から。測ってみると、少し直した後のビルドはすでに短かった(Windows の実機で `cargo build` が 3〜4 秒、`cargo test --workspace --no-run` が 4〜10 秒)。時間の大半は変えた crate に依存する実行ファイルとテストのリンクなので、crate をさらに分けても縮まない。

長かったのは、コマンドを替えた直後の外部クレートの作り直し。Cargo は選んだ package の組ごとに外部クレートの機能を決めるので、アプリ・台本(`-p draw`)・テストで wgpu や windows の機能が違い、同じクレートを何度もビルドしていた。Windows の実機で、アプリの後にテストをビルドすると外部クレート 17 個、続けて台本を動かすと 51 個を作り直していた。

- テストだけが有効にしていた機能(eframe の accesskit、wgpu の noop、macOS の objc2-core-graphics のイベント)を、アプリ側でも有効にした。Web 版は変えていない
- `default-members` に全 crate を入れ、`mise run draw` などは `-p` でなく `--bin` で選ぶ
- 機能がまたずれたら落ちる検査を arch-check に足した

アプリの動きで変わりうるのは accesskit(画面読み上げなどの支援ソフトに部品の名前を渡す仕組み)が入ること。支援ソフトが問い合わせるまでは働かない。

Cargo の `feature-unification = "workspace"` なら設定1行で済むが、まだ nightly だけなので使わない。
