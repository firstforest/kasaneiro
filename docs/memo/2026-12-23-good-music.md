# 「いい音楽」の知見の調査と、かさねおとの測定(2026-12-23)

曲作りと音の仕上げの2つに分けて調べ、その時点の出力を測って、足りない所から直した。耳での評価はしていない。

## 旋律

その時点の規則で1000曲ずつ生成し、[Nottingham の 6/8 の曲](https://github.com/jukedeck/nottingham-dataset)333曲の統計と比べた(「直した後」は200節を単体テストで測った値)。

| 指標 | 直す前(筆が動くとき) | 実際の曲 | 直した後 |
|---|---|---|---|
| 同じ音の連続 | 25% | 12% | 12% |
| 2度の動き | 30% | 52% | 52% |
| 4度以上の跳躍 | 27% | 13% | 11% |
| 5・6小節目が1・2小節目と同じ | 6% | 43% | 100% |
| 節末の主音へ2度で入る | 27% | 80% | 100% |

直した後の値は採点に使った指標そのものなので、好まれる証拠にはならない。

| 知見 | 出典 | 取り込み |
|---|---|---|
| 骨格の旋律とリズムを先に作ると聴取評価が上がる | [arXiv 2109.00663](https://arxiv.org/pdf/2109.00663) | 節を先に作り、64候補から選ぶ |
| 民謡は半数超が2半音以内で動き、音域は平均13.6半音 | [ISMIR 2006](https://archives.ismir.net/ismir2006/paper/000030.pdf) | 採点の目標 |
| 聴き流しでは接触回数とともに好みが上がる | [Szpunar ら](https://sites.utm.utoronto.ca/sites/sites.utm.utoronto.ca.glenn_website/files/download/Szpunar.pdf) | 初めの曲へ戻る並び |
| 好みは予測可能性が中程度で最大(差は小さい) | [Sci. Rep. 2019](https://discovery.ucl.ac.uk/10087105/1/s41598-019-53510-w.pdf) | 変奏は3・7小節目だけ |
| 涙を誘う箇所は倚音が最多(Sloboda の引用) | [Frontiers 2014](https://www.frontiersin.org/articles/10.3389/fpsyg.2014.00790/full) | 3小節目の頭で50% |
| 高い音ほど強く、句末をのばす | [KTH の演奏規則](https://www.continuum-hypothesis.com/music/Friberg-GenerativeRulesMusic-1991.pdf) | +3dB/オクターブ、4小節の弧、曲の終わりの減速 |
| 声どうしの連続5度・8度を避ける | [対位法の教材](https://www.uvm.edu/~dfeurzei/109_old/assignments/ctrpt/1st_sp.pdf) | 層の声は上下の声と同じ音名を避け、近い音へ動く(連続5度は見ていない) |

倚音の確率、強弱の弧の深さ、減速の量、採点の重みは推測。

## 音の仕上げ

同じ記録(dark-pool-notches、層3枚から)の書き出しを測った。帯域は全体に対する dB。

| 項目 | 直す前 | 直した後 | 目安 |
|---|---|---|---|
| 統合ラウドネス | -21.1 LUFS | -19.7 | 携帯のゲーム [-18±2](https://voxbooster.com/blog/game-loudness-lufs-compliance-statistics-2026/) |
| ピーク(標本値) | -5.5 dB | -3.5 | -1 以下 |
| 旋律・筆の音と残りの差(描いている間の中央値) | -0.9 dB | +0.1〜+2.1 | 歌もの [+1〜+5](https://uol.de/en/news/article/singing-has-become-quieter) |
| 60〜120Hz | -4.5 | -6.7 | |
| 2〜5kHz | -17.5 | -11.6 | |
| 5〜10kHz | -38.4 | -26.0 | |

差は主役と伴奏を別々に書き出して測った。幅は、土台を引かない場合と最大まで引いた場合。

| 知見 | 出典 | 取り込み |
|---|---|---|
| 弦は強くはじくほど明るい | [CCRMA](https://ccrma.stanford.edu/realsimple/faust_strings/Dynamic_Level_Lowpass_Filter.html) | 励起のローパスを強さに連動 |
| 笛は弱いほど正弦波に近い | [UNSW](https://newt.phys.unsw.edu.au/jw/fluteacoustics.html) | 倍音を強さに連動 |
| ハープは 140〜230Hz を強く放射する | [Le Carrou ら](https://www.lam.jussieu.fr/Membres/LeCarrou/Articles/A2_LeCarrou_IdentificationA0T1modes.pdf) | 150 / 220Hz の胴の響き |
| 伴奏を 1〜2dB 引くだけで主役が明瞭になる | [SOS](https://www.soundonsound.com/techniques/duck-tales) | 土台を最大 3dB 引く |
| 残響は 0.15×T60 本/Hz の密度が要る | [CCRMA](https://ccrma.stanford.edu/~jos/pasp/Mode_Density_Requirement.html) | 合計 0.48 秒の FDN |
| 遅延を揺らすと耳につく共鳴が崩れる | [Dattorro 1997](https://ccrma.stanford.edu/~dattorro/EffectDesignPart1.pdf) | 0.7Hz、±8サンプル |

## 入れなかったもの

- 数分単位で土台の音量や低音を動かす弧。低音は D と A のまま動かさない判断を保つため
- コンプレッサー。音量の起伏は曲の抑揚なので潰さない
