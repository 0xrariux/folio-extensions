"""Generate the public catalog from the individual, reviewed definitions."""
import argparse
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]


def build():
    modules = []
    ids = set()
    for path in sorted(ROOT.glob("extensions/*/module.json")):
        raw = path.read_bytes()
        module = json.loads(raw)
        identifier = module["id"]
        if not re.fullmatch(r"[a-z][a-z0-9_-]*(\.[a-z][a-z0-9_-]*)+", identifier):
            raise ValueError(f"Invalid extension ID in {path}")
        if identifier in ids or len(raw) > 32768 or len(identifier) > 128:
            raise ValueError(f"Duplicate or oversized extension in {path}")
        ids.add(identifier)
        if module["format"] != 1 or module["api"] != 1 or module["data_version"] < 1:
            raise ValueError(f"Unsupported extension format in {path}")
        for key in ("name", "version", "author", "runtime", "folio"):
            if not module[key].strip():
                raise ValueError(f"Missing {key} in {path}")
        modules.append(module)
    catalog = {"format": 1, "id": "org.folio.extensions", "name": "Folio Extensions", "modules": modules}
    encoded = (json.dumps(catalog, indent=2, ensure_ascii=False) + "\n").encode()
    if len(encoded) > 1024 * 1024 or len(modules) > 512:
        raise ValueError("Catalog exceeds Folio limits")
    return encoded


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="Report a stale catalog without writing it")
    args = parser.parse_args()
    path = ROOT / "catalog.json"
    expected = build()
    if args.check:
        if path.read_bytes() != expected:
            parser.error("Stale catalog. Run python3 tools/catalog.py")
    else:
        path.write_bytes(expected)


if __name__ == "__main__":
    main()
