"""Checks each imported part survives small changes to its dimensions.

Opens every test drawing through the plugin (solidcraft-cli plugin test --out keeps the
designs), changes each numeric parameter by 2% up and down, and reports any feature that then
fails (a sketch's extrude whose views no longer agree, or a fillet whose edge is lost). Run from
the repository root after building:  python tools/sweep_parameters.py [path/to/solidcraft-cli]
"""

import json
import os
import subprocess
import sys
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

CLI = sys.argv[1] if len(sys.argv) > 1 else "solidcraft-cli"


def sweep(design, out):
    doc = json.loads(zipfile.ZipFile(design).read("document.json"))
    params = [p for p in doc.get("params", []) if p["expr"].replace(".", "").isdigit() and float(p["expr"]) > 0]
    failing = []
    for p in params:
        for f in (1.02, 0.98):
            result = out / f"{design.stem}.{p['name']}.{f}.json"
            subprocess.run([CLI, "eval", str(design), "--param", f"{p['name']}={float(p['expr']) * f:.4f}", "--json-out", str(result)], capture_output=True)
            try:
                timeline = json.loads(result.read_text())["timeline"]
            except (OSError, ValueError, KeyError):
                failing.append((p["name"], f, "no result"))
                continue
            errors = [t["name"] for t in timeline if t.get("error")]
            if errors:
                failing.append((p["name"], f, errors))
    return design.stem, len(params), failing


def main():
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        subprocess.run([CLI, "plugin", "test", "dist/solidcraft-views", "--out", str(out / "designs")], capture_output=True)
        designs = sorted((out / "designs").glob("*.sc"))
        with ThreadPoolExecutor(os.cpu_count() or 2) as pool:
            results = list(pool.map(lambda d: sweep(d, out), designs))
    bad = 0
    for name, count, failing in results:
        if failing:
            bad += 1
            print(f"FAIL  {name}: {count} parameters, {len(failing)} changes failing: {failing[:4]}")
    print(f"{len(results)} designs, {sum(r[1] for r in results)} parameters, {bad} with failures")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
