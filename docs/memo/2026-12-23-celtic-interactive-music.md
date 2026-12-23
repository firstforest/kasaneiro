# ケルト音楽とインタラクティブミュージックの調査(2026-12-23)

かさねおとにケルト風の要素と、描く動きへの自然な反応を入れるための Web 調査(エージェント2つによる)と、入れた対応。リンクのある行はページを開いて確認した内容。「入れた値」の数値は、とくに断りがなければ推測で決めたもので、耳での確認はしていない。

## ケルト

| 手法 | 根拠 | 入れた値 |
|---|---|---|
| 拍子とテンポ。ジグは 80〜126 | [テンポの表](https://mjphillips74.blogspot.com/2013/10/traditional-irish-folk-music-12-song.html)、6/8 のラメントは付点4分 30 [Pearlman](https://epearlman.substack.com/p/playing-faster-3) | 6/8、付点4分 48(ジグとラメントの間)。本来のスローエアは厳格な拍を持たない([Wikipedia](https://en.wikipedia.org/wiki/Slow_air)) |
| ジグの長短の揺れ | 1つ目が2つ目から時間を借り、3つ目はほぼ 1/3 [Larsen](https://greylarsen.com/revisions/minorchanges/p.41.pdf) | 0.37 : 0.30 : 0.33 |
| 8小節の中で 1・2・4 が 5・6・8 に反響し、3・7 が自由 | [4万曲の分析](https://arxiv.org/pdf/2607.12673) | 5・6小節目は1・2の反復。4小節目は問い、8小節目は主音の答え |
| AABB、根音と5度だけの和音 | [Wikipedia](https://en.wikipedia.org/wiki/Irish_traditional_music) | 32小節 = 80 秒。主和音は A D E、低音に D と A |
| 主音を3度打って終わる | [Grattan Flood](https://libraryireland.com/IrishMusic/IV.php) | 32小節目だけ |
| 1音違いの2和音の往復 | [Double tonic](https://en.wikipedia.org/wiki/Double_tonic) | D と C。C は続けて1小節まで |
| 3度と6度を抜いた音階 | [Larsen](https://greylarsen.com/revisions/minorchanges/p.26.pdf)(厳密に守る曲は少ない) | F と B は弱い所で 35% |
| 装飾音の頻度: cut 8.5%、roll 3.9%、strike 1.5% | [ISMIR 2014](https://archives.ismir.net/ismir2014/paper/000203.pdf) | cut だけ、強拍の 15%・50 ms |
| はじいた弦の合成 | [EKS](https://ccrma.stanford.edu/~jos/SimpleStrings/Extended_Karplus_Strong_EKS_Algorithm.html)、[減衰フィルタ](https://ccrma.stanford.edu/realsimple/faust_strings/Two_Zero_String_Damping_Filter.html) | はじく位置 0.15〜0.45、減衰は設定の `secs` |
| 笛のビブラート 5〜6 Hz | [STK](https://raw.githubusercontent.com/thestk/stk/master/src/Flute.cpp)、[Faust](https://sources.debian.org/src/faust/0.9.46-2/examples/faust-stk/flute.dsp) | 5 Hz・±6 セント、0.3 秒後から |

最初は主和音をすべて3度抜きにしたが、書き出した音の音名を測ると F がほとんど無くなった(いちばん強い D より約 27 dB 小さい)ので、要所を A D F の Dm に戻した。

## インタラクティブミュージック

いちばんの発見は、旋律が筆の触れている間しか鳴らなかったこと。同梱の記録では 52 本中 45 本が 1.25 秒未満で、その多くで旋律が鳴らない。

| 手法 | 根拠 | 入れた値 |
|---|---|---|
| 音楽の切れ目でだけ曲を替える | iMUSE の[特許](https://patents.google.com/patent/US5315057) | 筆を離して 1.7 秒続け、次の拍で閉じる。節は小節の頭で替える |
| 強さを1つの値にし、交戦中は下げない | [Left 4 Dead](https://cdn.fastly.steamstatic.com/apps/valve/2009/ai_systems_of_l4d_mike_booth.pdf)、[FMOD](https://d1s9dnlmdewoh1.cloudfront.net/2.02/studio/parameters-reference.html) | 上がり 4 秒・下がり 12 秒。分散和音は 0.55 で入り 0.40 で抜ける |
| 節目の大きさで返事を変える | [Tetris Effect](https://gamedeveloper.com/audio/game-audio-analysis---tetris-effect) | 乾かす = 1音 + 上行 + 次の節、止める = 下行、濡らす = 深い残響 |
| 短時間に受ける数を絞る | [Mini Metro](https://designingsound.org/2016/02/18/the-programmed-music-of-mini-metro-interview-with-rich-vreeland-disasterpeace) | 0.4 秒以内は 0.6 倍、0.08 秒未満は鳴らさない |
| 打つ音の遅れは 10 ms まで | [Jack ら](https://andrewmcpherson.org/instrumentslab-data/data/andrew/jack_am2016.pdf) | 筆の音は拍を待たない。`--buffer` は実機で決める |
| 間と沈黙 | [BotW の分析](https://gamedeveloper.com/audio/breaking-the-loop-a-look-at-the-cinematic-music-of-breath-of-the-wild)、[Bernardi](https://pmc.ncbi.nlm.nih.gov/articles/PMC1860846) | 無操作 60 秒から8小節で土台を消す |
| 動作と音の因果が見えるほうが観客の評価が高い | [Emerson ら](https://eprints.whiterose.ac.uk/id/eprint/108925/1/Emerson_2016_Preprint.pdf) | 筆の音と旋律を大きくした `live` |

## 入れなかったこと

- roll・cran・親指の滑り(cut が心地よいと分かってから)
- 筆の音を遠い音の輪に取り込んで繰り返す(Bloom 風。描いた跡が音に残るので次の候補)
- 描いている最中の長い休み(32小節に4小節)

## 確認できなかったこと

- アイルランドのジグの揺れ・装飾音・ハープの分散和音を実測した値
- 筆を下ろしてから音が出るまでの端から端までの遅れ(実機での録音が要る)
- Wwise の公式文書(取得を断られた)
