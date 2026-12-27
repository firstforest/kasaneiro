# GPU が要るテストをエンジン・操作・画面に分ける(2026-12-27)

ユーザーの「GPUがある時しかやらないテストを明確に分けたい」「別Crateにして変更されてないからテストしないとできないの？」から。e2e はすべてルートの crate にあり、ルートは全部の crate に依存するので、画面だけを変えても、どのテストが無関係かを依存から言えなかった。

エンジンの e2e(`e2e_watercolor`・`e2e_journal`)を `crates/test-engine` へ、画面を使わない操作の e2e(`e2e_studio`・`e2e_draw`・`e2e_video`)を `crates/test-studio` へ移した。テストの中身と、CI で回すものは変えていない。`mise run test:changed` を足し、`origin/main` からの差分に依存が届く e2e だけを回すようにした。

以前、変更に関係するテストだけを回す案は、見落としが増えるので採らなかった([changelog.md](../changelog.md) の 2026-12-26「UI の e2e と画面の撮影で」)。今回は Cargo の依存で選び、CI は毎回すべて回すので、見落としても main には入らない。
