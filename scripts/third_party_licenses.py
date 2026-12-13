"""Print the licence texts of every crate linked into the app on this Mac."""
import json, pathlib, subprocess

host = next(l.split()[1] for l in subprocess.check_output(["rustc", "-vV"], text=True).splitlines() if l.startswith("host:"))
meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}

# Follow normal dependencies from the app; build and dev dependencies are not shipped.
todo = [i for i, p in packages.items() if p["name"] == "pm-app"]
seen = set()
while todo:
    i = todo.pop()
    if i in seen:
        continue
    seen.add(i)
    todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]

print("paramod includes the following third-party software.\n")
for p in sorted((packages[i] for i in seen if packages[i]["source"]), key=lambda p: (p["name"], p["version"])):
    print("=" * 80)
    print(f"{p['name']} {p['version']}  ({p['license'] or 'see below'})  {p['repository'] or ''}\n")
    root = pathlib.Path(p["manifest_path"]).parent
    files = sorted(f for f in root.iterdir() if f.is_file() and f.name.lower().startswith(("license", "licence", "copying", "notice", "unlicense", "copyright")))
    for f in files:
        print(f"--- {f.name}\n{f.read_text(errors='replace').strip()}\n")
    if not files:
        print("(The crate ships no licence file; its declared licence is above.)\n")

print("=" * 80)
print("Lucide icons\n")
print(pathlib.Path("crates/pm-app/assets/icons/LICENSE").read_text())
