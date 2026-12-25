"""作品ファイル(.kasane)を KSN1 から KSN2 に変換する。元のファイルは <名前>.kasane.ksn1 に残す。

python -X utf8 scripts/kasane_ksn1_to_ksn2.py works/*.kasane works/backup/*.kasane
"""

import glob
import json
import os
import shutil
import sys

LATENT_BYTES = 78 * 16


def convert(data: bytes) -> bytes:
    if data[:4] != b"KSN1":
        raise ValueError("KSN1 の作品ではありません")
    meta_end = 8 + int.from_bytes(data[4:8], "little")
    meta = json.loads(data[8:meta_end])
    has_latent = meta.pop("latent_blob", True)
    sim = meta["width"] * meta["height"] * 16
    render = meta["render_width"] * meta["render_height"]
    base_at = meta_end + sim * (3 + meta["layer_count"]) + render * 4 * 3
    after = base_at + (LATENT_BYTES if has_latent else 0)
    if len(data) != after + (render * 8 * 2 if meta.get("has_base") else 0):
        raise ValueError("データの長さがメタ情報と合いません")
    head = json.dumps(meta, ensure_ascii=False, separators=(",", ":")).encode()
    return b"".join(
        [b"KSN2", len(head).to_bytes(4, "little"), head, data[meta_end:base_at], data[after:]]
    )


def convert_file(path: str) -> str:
    with open(path, "rb") as f:
        data = f.read()
    if data[:4] == b"KSN2":
        return "変換済み"
    kept, tmp = path + ".ksn1", path + ".tmp"
    if os.path.exists(kept):
        raise ValueError(f"{kept} がすでにあります")
    out = convert(data)
    with open(tmp, "wb") as f:
        f.write(out)
    # 更新日時は、自動バックアップが保存済みの作品より新しいかの判定に使われる
    shutil.copystat(path, tmp)
    os.rename(path, kept)
    os.rename(tmp, path)
    return "変換しました"


failed = False
for path in [p for arg in sys.argv[1:] for p in (glob.glob(arg) or [arg])]:
    try:
        print(f"{path}: {convert_file(path)}")
    except (OSError, ValueError, KeyError) as e:
        failed = True
        print(f"{path}: {e}", file=sys.stderr)
sys.exit(failed)
