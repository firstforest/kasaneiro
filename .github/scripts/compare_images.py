"""e2e と ui:gallery が書いた画像を、main の同じ画像と比べる。

    python3 compare_images.py <main の画像> <この PR の画像> <出力先>

描画は同じ入力・同じ GPU ならビット単位で一致するので、中身が1バイトでも違えば「変わった」とする。
出力先に、結果の visual.json と、変わった画像の前後(<名前>.before.png / .after.png)を書く。
main の画像が無いときは compared を false にする(振り分けは「確認が要る」に倒す)。
"""

import json
import shutil
import sys
from pathlib import Path


# 撮るたびに中身が変わる画像(バックアップを取った時刻が写る)
VOLATILE = {"e2e/ui-restore.png"}


def images(root: Path) -> dict[str, Path]:
    found = {p.relative_to(root).as_posix(): p for p in root.rglob("*.png")}
    return {name: path for name, path in found.items() if name not in VOLATILE}


def compare(base: Path, head: Path, out: Path) -> dict:
    before, after = images(base), images(head)
    result = {
        "compared": bool(before) and bool(after),
        "same": 0,
        "changed": [],
        "added": sorted(after.keys() - before.keys()),
        "removed": sorted(before.keys() - after.keys()),
    }
    for name in sorted(before.keys() & after.keys()):
        if before[name].read_bytes() == after[name].read_bytes():
            result["same"] += 1
            continue
        result["changed"].append(name)
        flat = name.replace("/", "_").removesuffix(".png")
        shutil.copy(before[name], out / f"{flat}.before.png")
        shutil.copy(after[name], out / f"{flat}.after.png")
    return result


def main() -> None:
    base, head, out = map(Path, sys.argv[1:4])
    out.mkdir(parents=True, exist_ok=True)
    result = compare(base, head, out)
    (out / "visual.json").write_text(json.dumps(result, ensure_ascii=False, indent=1), "utf-8")
    print(json.dumps(result, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
