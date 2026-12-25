// splat.wgsl — ブラシ入力。params.tool で4分岐する:
//   0 = 描画: 筆の穂先(binding 12)と紙が濡れ具合の差で水を受け渡す。受け渡した量は binding 13 に集計し、
//       brush.wgsl がフレームの最後に穂先へ反映する
//   1 = リフト(削り): 濡らして沈着顔料を浮遊層へ戻し、浮いた色ごと水を吸い取る
//   2 = 消去: 湿レイヤーの水・速度・顔料・濡れマスクをゼロへ
//   3 = 吸い取り: 自由水と浮遊顔料を同率で取り除く(沈着顔料は残る)

@group(0) @binding(0) var src_water: texture_2d<f32>;
@group(0) @binding(1) var dst_water: texture_storage_2d<rgba32float, write>;
@group(0) @binding(2) var src_susp: texture_2d<f32>;
@group(0) @binding(3) var dst_susp: texture_storage_2d<rgba32float, write>;
@group(0) @binding(4) var src_dep: texture_2d<f32>;
@group(0) @binding(5) var dst_dep: texture_storage_2d<rgba32float, write>;
@group(0) @binding(6) var<uniform> params: SimParams;
@group(0) @binding(7) var<storage, read> splat_buf: SplatBuffer;
@group(0) @binding(8) var paper_tex: texture_2d<f32>;
// [i] = (密度 ρ, ステイニング ω, 粒状感 γ, 粒の細かさ μ)
@group(0) @binding(9) var<uniform> pigment: array<vec4f, 4>;
@group(0) @binding(11) var<storage, read> tile_active: array<u32>;
// 筆の中身はフレーム頭の値で、このパスでは穂先を読むだけ
@group(0) @binding(12) var<storage, read_write> brush: Brush;
@group(0) @binding(13) var<storage, read_write> flow: BrushFlow;

fn pigment_omega() -> vec4f {
    return vec4f(pigment[0].y, pigment[1].y, pigment[2].y, pigment[3].y);
}

fn pigment_gamma() -> vec4f {
    return vec4f(pigment[0].z, pigment[1].z, pigment[2].z, pigment[3].z);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) gid: vec3u) {
    let dims = textureDimensions(src_water);
    if (gid.x >= dims.x || gid.y >= dims.y) {
        return;
    }
    // COPY のタイルは書くテクスチャを素通しで揃え、COLD は何も書かない
    let tile = tile_active[tile_index_of(gid.xy, dims)];
    if (tile != TILE_ACTIVE) {
        if (tile == TILE_COPY) {
            let cp = vec2i(gid.xy);
            textureStore(dst_water, cp, textureLoad(src_water, cp, 0));
            textureStore(dst_susp, cp, textureLoad(src_susp, cp, 0));
            textureStore(dst_dep, cp, textureLoad(src_dep, cp, 0));
        }
        return;
    }

    let p = vec2f(f32(gid.x) + 0.5, f32(gid.y) + 0.5);
    let ip = vec2i(gid.xy);
    let cell = textureLoad(src_water, ip, 0);
    var susp = textureLoad(src_susp, ip, 0);
    var dep = textureLoad(src_dep, ip, 0);
    var water = cell.r;
    var vel = cell.gb;
    var wet = cell.a;
    let h = textureLoad(paper_tex, ip, 0).r;
    // このセルと筆が受け渡した量(筆へ入った向きが正)。最後にまとめて集計へ足す
    var flow_water = 0.0;
    var flow_pigment = vec4f(0.0);

    for (var i = 0u; i < splat_buf.count; i++) {
        let s = splat_buf.splats[i];
        // CPU 側の SimParams::radius_at と同じ式(サンプル間隔の算出に使う)
        let press = pressure_curve(s.pressure);
        let radius = max(params.brush_radius * mix(1.0, press, params.pressure_radius), 0.5);
        let dist = distance(p, s.pos);
        let coverage = 1.0 - smoothstep(radius * 0.6, radius, dist);
        // 塗る筆の穂先が紙に触れる範囲: 円の内側は一様に触れ、端の 1px だけで切れる。
        // coverage の柔らかい減衰で受け渡すと、水の少ない筆では往復の縁どうしが触れ合う所が白い筋になる
        let contact = clamp(radius - dist + 0.5, 0.0, 1.0);
        // 筆跡の縁のセルほど弦が短く、1回なぞる間に触れる splat の数が中心の √(1−(u/r)²) 倍しかない
        // (u = 中心線からの横方向の距離)。その分を掛け戻し、筆跡の幅のどこでも受け渡しの合計を同じにする。
        // 縁で発散するので CHORD_MAX で頭打ち。止まっている splat は向きがないので掛けない
        let rel = p - s.pos;
        let lateral = abs(rel.x * s.vel.y - rel.y * s.vel.x);
        let chord = inverseSqrt(max(1.0 - lateral * lateral / (radius * radius), 1e-4));
        let touch = contact * select(1.0, min(chord, CHORD_MAX), dot(s.vel, s.vel) > 0.5);

        if (params.tool == 2u) {
            let keep = clamp(1.0 - coverage, 0.0, 1.0);
            water *= keep;
            vel *= keep;
            susp *= keep;
            dep *= keep;
            // 濡れマスクを落とすセルは乾いたセル扱いになり残りが居座るので、keep で残る分もゼロにする
            if (coverage > 0.9) {
                wet = 0.0;
                water = 0.0;
                vel = vec2f(0.0);
                susp = vec4f(0.0);
                dep = vec4f(0.0);
            }
        } else if (params.tool == 1u) {
            // ステイニング ω が大きいほど剥がれず、紙の凸部(h→1)ほど剥がれ、粒状顔料(γ大)は凹部に残る
            water += coverage * params.brush_water * mix(1.0, press, params.pressure_water);
            if (dist < radius) {
                wet = 1.0;
            }
            // vec4 の成分を動的インデックスで書くと FXC が外側ループの展開を試みて失敗するので、ベクトル演算で書く
            let peak_gate = max(vec4f(1.0) + pigment_gamma() * (2.0 * h - 1.0), vec4f(0.0));
            let frac = clamp(params.lift_strength * coverage * press * (vec4f(1.0) - pigment_omega()) * peak_gate, vec4f(0.0), vec4f(1.0));
            let lifted = dep * frac;
            dep -= lifted;
            susp += lifted;
            // 浮かせるだけだと色は周りへ移るだけなので、吸い取ってその場から色を抜く。吸い取り tool=3 と同じ式
            let blot = clamp(params.lift_blot * coverage * press, 0.0, 1.0);
            water *= 1.0 - blot;
            vel *= 1.0 - blot;
            susp *= 1.0 - blot;
        } else if (params.tool == 3u) {
            // 浮遊顔料は水に乗っているだけなので水と同率で取れる。濡れマスクは立てたまま(周囲から水が戻るのは物理に任せる)
            let frac = clamp(params.absorb_rate * coverage * press, 0.0, 1.0);
            water *= 1.0 - frac;
            vel *= 1.0 - frac;
            susp *= 1.0 - frac;
        } else {
            // 濡れ具合は穂先が s_b = 穂先の水(1 = 満タン)、紙が s_p = 水位 ÷ w_sat(= brush_water × SAT_RATIO)。
            // 1 splat で動く水は f = brush_exchange × touch × 筆圧 × (s_b − s_p) × w_sat。
            // 穂先の水には s.scale(CPU の BrushFrame::drag の予測)を掛けるので、フレームの中で穂先に残っている以上は出ない。
            // 置いたまま(feed)の splat も同じ式で、紙と釣り合うまで出た水を毛細管拡散が外へ運ぶ。
            // 空の筆は濡れた所の色水を吸うだけ(紙へは何も出さず、濡らさず、溶かし戻しもしない)
            let feed = s.feed > 0.5;
            let s_b = max(brush.tip_water * s.scale, 0.0);
            let empty = s_b <= 0.0;
            let w_sat = params.brush_water * SAT_RATIO;
            if (w_sat > 0.0 && contact > 0.0) {
                let rate = clamp(params.brush_exchange * touch * mix(1.0, press, params.pressure_water), 0.0, 1.0);
                // 接触で移る顔料: 濡れた紙に触れている間は水の向きに依らず、穂先の色水が紙より濃い分だけ紙へ移る。
                // 触れ合う水の量は min(s_b, s_p) で決まり、紙の水より多くは混ぜない
                let s_p = water / w_sat;
                if (params.brush_contact > 0.0 && !empty && water > 0.0) {
                    let tip_conc = brush.tip_pigment * (params.brush_pigment / (params.brush_water * brush.tip_water));
                    let paper_conc = susp / water;
                    let mixed = min(rate * params.brush_contact * min(s_b, s_p) * w_sat, water);
                    let moved = mixed * max(tip_conc - paper_conc, vec4f(0.0)) * mix(1.0, press, params.pressure_pigment);
                    susp += moved;
                    flow_pigment -= moved;
                }
                let f = rate * (s_b - s_p) * w_sat;
                if (f > 0.0) {
                    // 穂先 → 紙: 顔料は穂先の濃さで一緒に出る(出した分だけ穂先から引くので量は釣り合う)
                    let conc = brush.tip_pigment * (params.brush_pigment / (params.brush_water * brush.tip_water));
                    let out_pigment = f * max(conc, vec4f(0.0)) * mix(1.0, press, params.pressure_pigment);
                    // 初速は出た水が持ち込み、紙の水と運動量で混ぜる(足し込みにしないので splat 数で勢いが変わらない)。
                    // 速さは穂先の濡れ具合の3乗: 少ない水が勢いを持つと前縁へ寄って粒の列を残す
                    // (濡れ具合 0.3 で、比例では粒が見え、2乗でもうっすら残る)
                    let v_brush = params.brush_velocity * s_b * s_b * s_b * s.vel;
                    vel = (vel * water + v_brush * f) / (water + f);
                    water += f;
                    susp += out_pigment;
                    flow_water -= f;
                    flow_pigment -= out_pigment;
                } else if (f < 0.0 && params.brush_hold > 0.0 && params.brush_tip > 0.0) {
                    // 紙 → 穂先: 吸った水の濃さ = セルの濃さ。満タンに近い穂先ほど入る余地がないので (1 − s_b) を掛ける。
                    // 減らない筆(brush_hold = 0)は容量が無限なので吸わない
                    let take = -f * clamp(1.0 - s_b, 0.0, 1.0);
                    let ratio = take / water;
                    let taken = susp * ratio;
                    water -= take;
                    vel *= 1.0 - ratio;
                    susp -= taken;
                    flow_water += take;
                    flow_pigment += taken;
                }
            }
            if (empty) {
                continue;
            }
            // 濡らす範囲は受け渡しの範囲(contact > 0)と一致させる。マスク外に置かれた色水は
            // 乾いたセルとして全パスから外れ、筆跡の縁に点で居座る
            if (contact > 0.0) {
                wet = 1.0;
            }
            // 色の溶かし戻し(リフトの弱い版): 下の色と同じ浮遊層で混ざるので、置いた境界が濁らず馴染む。
            // 置いたままの splat は毎フレーム来るので弱める(そのままだと1秒で筆の下が全部剥がれる)
            if (params.paint_pickup > 0.0 && coverage > 0.0) {
                let pickup_k = params.paint_pickup * select(1.0, 0.1, feed);
                let frac = clamp(pickup_k * coverage * press * (vec4f(1.0) - pigment_omega()), vec4f(0.0), vec4f(1.0));
                let picked = dep * frac;
                dep -= picked;
                susp += picked;
            }
        }
    }

    // 足し算の順序に依らない整数で集計する
    if (flow_water != 0.0) {
        atomicAdd(&flow.amount[0], i32(round(flow_water * FLOW_SCALE)));
        let q = vec4i(round(flow_pigment * FLOW_SCALE));
        atomicAdd(&flow.amount[1], q.x);
        atomicAdd(&flow.amount[2], q.y);
        atomicAdd(&flow.amount[3], q.z);
        atomicAdd(&flow.amount[4], q.w);
    }

    water = max(water, 0.0);
    let speed = length(vel);
    if (speed > params.vel_max) {
        vel *= params.vel_max / speed;
    }

    textureStore(dst_water, ip, vec4f(water, vel, wet));
    textureStore(dst_susp, ip, max(susp, vec4f(0.0)));
    textureStore(dst_dep, ip, max(dep, vec4f(0.0)));
}
