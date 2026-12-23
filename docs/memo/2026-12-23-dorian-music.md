# ドリアンで心地よい BGM を自動生成する手法の調査(2026-12-23)

かさねおとの音楽を「ドリアンで、長く聴いても疲れない」ものにするための Web 調査(エージェントによる)と、入れた対応。出典つきはページを開いて確認した値、それ以外は一般論からの推測で、耳での確認はしていない。

## 調べたことと対応

| 手法 | 根拠 | 入れた値 |
|---|---|---|
| 長6度が特性音。i–IV が最短でドリアンらしくなる | [Hooktheory](https://www.hooktheory.com/blog/dorian-mode/) | 音階 0,2,3,5,7,9,10。Dm7 → G/D → Em/D → Am/D |
| 主音の持続低音の上で鳴らす | [My New Microphone](https://mynewmicrophone.com/dorian-mode/) | 低音は D2 固定、上3声は G3 以上 |
| 旋律は同音と2度が大半 | [ポーランド民謡の分析](https://muzykologia.uj.edu.pl/documents/6464892/14863844/12PRZEREMBSKI.pdf/f89a7981-6855-4fbb-840b-c8db9cde4c50)(ある様式で平均 82.4%) | 同音 10% / 2度 65% / 3度 17% / 4度 8%。跳んだら 80% で逆の2度 |
| 反復は楽しさを増す(やり過ぎは逆効果) | [OUP](https://blog.oup.com/2014/01/music-repetition-neuroscience/) | A–A–A'–休みの4小節、8小節ごとに新しい動機 |
| 均等に散らしたリズム | [Toussaint](https://cgm.cs.mcgill.ca/~godfried/publications/banff.pdf) | 遅い筆 E(3,8)、普通 ボサノヴァ、速い筆 E(7,16) |
| スウィング 54% で硬さがほぐれる。時刻の乱数ずらしより強弱 | [Roger Linn](https://www.attackmagazine.com/features/interview/roger-linn-swing-groove-magic-mpc-timing/) | 0.54、強弱だけ ±12% |
| 周期のそろわないループを重ねる | [Brian Eno](https://inmotionmagazine.com/eno1.html) | 7・11・13拍(一巡 1001拍 ≒ 72 BPM で 13.9 分) |
| ±3 セントのデチューン | [Sound on Sound](https://www.soundonsound.com/techniques/creating-analogue-sounds-digital-synths-part-2) | 片耳3本(0, +3, −3) |
| 2〜5 kHz は不快に感じやすい | [Newcastle 大学](https://www.ncl.ac.uk/press/articles/archive/2012/10/nastynoiseswhydowerecoilatunpleasantsounds.html) | 旋律の上限 D6、高い音ほど変調を浅く、全体のローパス 8 kHz |
| テープの揺れは 0.08〜0.2% | [Lindos](https://lindos.co.uk/articles/wow-and-flutter-measurement) | 0.5 Hz・±1.5 セント |

BPM 72・残響(帰還 0.93)・付点8分のこだま・土台のカットオフ 300〜1200 Hz・クロスフェード 2.4 秒・無操作で 8 小節かけて半分の音量は推測の値。

## 入れなかったこと

- 3 kHz の帯域だけを削るイコライザー(ローパスと変調の深さで足りるかを先に聴く)
- 非整数比の鐘の音・エレピの打音(音色の違いが物足りなければ足す)
- 色による和音の配置替え(m6・sus4・四度堆積)

## 確認できなかったこと

- 「C メジャーに聞こえてしまう進行」を直接扱う出典は見つからなかった。C や F の和音に長く留まらない、という判断は推測
