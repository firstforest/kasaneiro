//! 乾いた層の重なり([`LayerStack`]): 重ね順・表示・濃度倍率、層ごとに記録したパレット、下地。
//! 層の中身(顔料濃度のテクスチャ)は GPU のスライスにあり、ここはスロット番号で指す。

use pigment::Palette;
use serde::{Deserialize, Serialize};

/// 乾いた層の上限(GPU の乾燥レイヤーのスライス数。WGSL の LayerUniform の配列長にもなる)
pub const MAX_LAYERS: usize = 8;
const _: () = assert!(MAX_LAYERS.is_multiple_of(4) && MAX_LAYERS <= 32);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DriedLayer {
    /// 中身を置いた GPU のスライス = 記録パレットの添字。使用中は 0..len で、重ね順とは独立
    pub slot: u32,
    pub visible: bool,
    /// 合成時に顔料濃度へ掛ける倍率。中身は書き換えないので戻せる
    pub density: f32,
}

impl DriedLayer {
    pub const DENSITY_RANGE: std::ops::RangeInclusive<f32> = 0.0..=2.0;

    pub fn new(slot: u32) -> Self {
        Self {
            slot,
            visible: true,
            density: 1.0,
        }
    }
}

/// 不変条件: `palettes.len() == layers.len() <= MAX_LAYERS`、各層の slot は 0..len で重複しない
/// (乾かした層ほど上で、乾かした時点の現行パレットを slot の位置に持つ)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerStack {
    /// 先頭が最下層
    layers: Vec<DriedLayer>,
    /// 添字 = slot。名前・物性込みの正典(GPU の latent 枠は色だけの表示用の写し)
    palettes: Vec<Palette>,
    /// 下の層を焼き固めた下地があるか。false の間は合成が紙から始まる
    has_base: bool,
}

/// 層の中身をスロット間で動かす手順(`(from, to)` の順に写す)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlotMoves(pub Vec<(usize, usize)>);

impl LayerStack {
    /// 保存した作品などから組み立てる。不変条件を満たさなければ Err
    pub fn from_parts(
        layers: Vec<DriedLayer>,
        palettes: Vec<Palette>,
        has_base: bool,
    ) -> Result<Self, String> {
        let count = layers.len();
        if count > MAX_LAYERS {
            return Err(format!("乾燥レイヤーが多すぎます({count} > {MAX_LAYERS})"));
        }
        if palettes.len() != count {
            return Err(format!(
                "レイヤーごとパレットの個数が層数と一致しません({} != {count})",
                palettes.len()
            ));
        }
        let mut seen = [false; MAX_LAYERS];
        for l in &layers {
            let slot = l.slot as usize;
            if slot >= count {
                return Err(format!(
                    "レイヤーのスロット番号が層数を超えています(slot={slot} / 層数={count})"
                ));
            }
            if std::mem::replace(&mut seen[slot], true) {
                return Err(format!(
                    "レイヤーのスロット番号が重複しています(slot={slot})"
                ));
            }
            if !(l.density.is_finite() && l.density >= 0.0) {
                return Err(format!("レイヤーの濃度倍率が不正です({})", l.density));
            }
        }
        Ok(Self {
            layers,
            palettes,
            has_base,
        })
    }

    pub fn layers(&self) -> &[DriedLayer] {
        &self.layers
    }

    /// slot の順の記録パレット
    pub fn palettes(&self) -> &[Palette] {
        &self.palettes
    }

    pub fn len(&self) -> usize {
        self.layers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.layers.len() >= MAX_LAYERS
    }

    pub fn has_base(&self) -> bool {
        self.has_base
    }

    pub fn get(&self, index: usize) -> Option<&DriedLayer> {
        self.layers.get(index)
    }

    /// 下から `index` 番目の層を乾かしたときのパレット
    pub fn palette_of(&self, index: usize) -> Option<&Palette> {
        let slot = self.layers.get(index)?.slot as usize;
        self.palettes.get(slot)
    }

    pub fn set_visible(&mut self, index: usize, visible: bool) {
        if let Some(l) = self.layers.get_mut(index) {
            l.visible = visible;
        }
    }

    pub fn set_density(&mut self, index: usize, density: f32) {
        if let Some(l) = self.layers.get_mut(index) {
            l.density = density.clamp(
                *DriedLayer::DENSITY_RANGE.start(),
                *DriedLayer::DENSITY_RANGE.end(),
            );
        }
    }

    /// 重ね順の2枚を入れ替える
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < self.layers.len() && b < self.layers.len() {
            self.layers.swap(a, b);
        }
    }

    /// 重ね順・表示・濃度倍率を `layers` に置き換える(スロットの中身と記録パレットはそのまま)。
    /// 不変条件を満たさなければ Err
    pub fn arrange(&mut self, layers: Vec<DriedLayer>) -> Result<(), String> {
        *self = Self::from_parts(layers, self.palettes.clone(), self.has_base)?;
        Ok(())
    }

    /// 次に乾かす層の中身を置くスロット。満杯なら Err
    pub fn next_slot(&self) -> Result<usize, String> {
        if self.is_full() {
            return Err(format!(
                "乾燥レイヤーの上限({MAX_LAYERS}枚)に達しています。レイヤーパネルで下の層を下地に統合すると空きます"
            ));
        }
        Ok(self.layers.len())
    }

    /// [`Self::next_slot`] へ中身を焼いた層を最上層に積む
    pub fn push_dried(&mut self, palette: Palette) -> Result<usize, String> {
        let slot = self.next_slot()?;
        self.layers.push(DriedLayer::new(slot as u32));
        self.palettes.push(palette);
        Ok(slot)
    }

    /// 下から `count` 枚を下地に焼き固めたことにして、残りの層を重ね順のままスロット 0.. へ詰め直す。
    /// 焼く層(`layers()[..count]`)は呼び出し側がこれより前に読む
    pub fn merge_into_base(&mut self, count: usize) -> Result<SlotMoves, String> {
        if count == 0 || count > self.layers.len() {
            return Err(format!("下地へ統合する層の数が不正です({count})"));
        }
        self.has_base = true;
        let remaining = self.layers[count..].to_vec();
        Ok(self.compact(remaining))
    }

    /// 下から `index` 番目の層を消して詰め直す(下地には焼かない)
    pub fn remove(&mut self, index: usize) -> Result<SlotMoves, String> {
        if index >= self.layers.len() {
            return Err(format!("消す乾いた層がありません({index})"));
        }
        let mut remaining = self.layers.clone();
        remaining.remove(index);
        Ok(self.compact(remaining))
    }

    /// 全部の層と下地を捨てる
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    fn compact(&mut self, remaining: Vec<DriedLayer>) -> SlotMoves {
        let moves = compaction_moves(remaining.iter().map(|l| l.slot as usize));
        let old = std::mem::take(&mut self.palettes);
        self.palettes = remaining
            .iter()
            .map(|l| old[l.slot as usize].clone())
            .collect();
        self.layers = remaining
            .iter()
            .enumerate()
            .map(|(j, l)| DriedLayer {
                slot: j as u32,
                ..*l
            })
            .collect();
        SlotMoves(moves)
    }
}

/// スロット詰め直しのコピー手順。`slots[j]` = 残す層 j の今のスロットで、層 j をスロット j へ
/// 動かす (from, to) の列を返す。同じテクスチャ内のコピーなので、行き先にまだ動かしていない層が
/// いれば先に空きスロットへ逃がす(統合・削除で1枚以上空くので空きは必ずある)
fn compaction_moves(slots: impl Iterator<Item = usize>) -> Vec<(usize, usize)> {
    let mut at: Vec<usize> = slots.collect();
    let mut holder: [Option<usize>; MAX_LAYERS] = [None; MAX_LAYERS];
    for (j, &s) in at.iter().enumerate() {
        holder[s] = Some(j);
    }
    let mut moves = Vec::new();
    for j in 0..at.len() {
        if at[j] == j {
            continue;
        }
        // スロット j にいるのは、まだ動かしていない層(i > j)か、誰もいないか
        if let Some(i) = holder[j] {
            let free = (j + 1..MAX_LAYERS)
                .find(|&f| holder[f].is_none())
                .expect("統合・削除でスロットが空いている");
            moves.push((j, free));
            holder[free] = Some(i);
            at[i] = free;
        }
        moves.push((at[j], j));
        holder[at[j]] = None;
        holder[j] = Some(j);
        at[j] = j;
    }
    moves
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> Palette {
        let mut p = Palette::default_palette();
        p.pigments[0].name = name.to_owned();
        p
    }

    fn stack(names: &[&str]) -> LayerStack {
        let mut s = LayerStack::default();
        for n in names {
            s.push_dried(named(n)).unwrap();
        }
        s
    }

    #[test]
    fn arrange_keeps_palettes_and_rejects_wrong_count() {
        let mut s = stack(&["a", "b"]);
        let mut layers = s.layers().to_vec();
        layers.reverse();
        layers[0].density = 0.5;
        s.arrange(layers).unwrap();
        assert_eq!(order(&s), ["b", "a"]);
        assert_eq!(s.get(0).unwrap().density, 0.5);
        assert!(s.arrange(vec![DriedLayer::new(0)]).is_err());
        assert_eq!(order(&s), ["b", "a"]);
    }

    fn order(s: &LayerStack) -> Vec<String> {
        (0..s.len())
            .map(|i| s.palette_of(i).unwrap().pigments[0].name.clone())
            .collect()
    }

    #[test]
    fn push_fills_slots_in_order_until_full() {
        let mut s = LayerStack::default();
        for k in 0..MAX_LAYERS {
            assert_eq!(s.push_dried(Palette::default_palette()), Ok(k));
        }
        assert!(s.is_full());
        assert!(s.push_dried(Palette::default_palette()).is_err());
    }

    #[test]
    fn merge_keeps_order_and_palettes_of_remaining_layers() {
        let mut s = stack(&["a", "b", "c", "d"]);
        s.swap(0, 3);
        s.set_visible(1, false);
        assert_eq!(order(&s), ["d", "b", "c", "a"]);
        s.merge_into_base(2).unwrap();
        assert!(s.has_base());
        assert_eq!(order(&s), ["c", "a"]);
        assert_eq!(
            s.layers().iter().map(|l| l.slot).collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(s.merge_into_base(3).is_err());
        assert!(s.merge_into_base(0).is_err());
    }

    #[test]
    fn remove_compacts_without_base() {
        let mut s = stack(&["a", "b", "c"]);
        s.set_density(2, 1.5);
        s.remove(0).unwrap();
        assert!(!s.has_base());
        assert_eq!(order(&s), ["b", "c"]);
        assert_eq!(s.get(1).unwrap().density, 1.5);
        assert!(s.remove(5).is_err());
    }

    #[test]
    fn from_parts_checks_invariants() {
        let p = Palette::default_palette;
        let l = DriedLayer::new;
        assert!(LayerStack::from_parts(vec![l(1), l(0)], vec![p(), p()], true).is_ok());
        assert!(LayerStack::from_parts(vec![l(0), l(1)], vec![p()], false).is_err());
        assert!(LayerStack::from_parts(vec![l(0), l(2)], vec![p(), p()], false).is_err());
        assert!(LayerStack::from_parts(vec![l(0), l(0)], vec![p(), p()], false).is_err());
        let mut bad = l(0);
        bad.density = f32::NAN;
        assert!(LayerStack::from_parts(vec![bad], vec![p()], false).is_err());
    }

    #[test]
    fn compaction_moves_place_each_layer() {
        let cases: [&[usize]; 5] = [
            &[3, 4, 5],
            &[1, 0],
            &[7, 2, 0, 5],
            &[0, 1, 2],
            &[2, 0, 1, 6, 5, 4, 3],
        ];
        for slots in cases {
            let mut tex: [Option<usize>; MAX_LAYERS] = [None; MAX_LAYERS];
            for (j, &s) in slots.iter().enumerate() {
                tex[s] = Some(j);
            }
            for (from, to) in compaction_moves(slots.iter().copied()) {
                assert_ne!(from, to);
                tex[to] = tex[from];
            }
            // 未移動の層を潰していれば、その層はどこにも残らず下の一致が崩れる
            let want: Vec<Option<usize>> = (0..slots.len()).map(Some).collect();
            assert_eq!(tex[..slots.len()], want[..], "{slots:?}");
        }
    }
}
