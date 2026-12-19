import copy, json, os, shutil, subprocess, sys

CASES = sys.argv[1]
OUT = "target/case-wrong"


def load(rel):
    return json.load(open(os.path.join(CASES, rel)))


def first(c, kind):
    return next((i for i, a in enumerate(c["actions"]) if a.get("expect") == kind), None)


def edit(rel, kind, change, name=None):
    c = copy.deepcopy(load(rel))
    i = first(c, kind)
    change(c, i)
    c["case"] = f"wrong {name or kind}: {c['case']}"
    path = os.path.join(OUT, f"{name or kind}.json")
    json.dump(c, open(path, "w"), indent=2, ensure_ascii=False)
    return path


def setv(key, value):
    return lambda c, i: c["actions"][i].__setitem__(key, value)


def no_mark(c, i):
    c["actions"] = [a for a in c["actions"] if a.get("do") != "mark"]


def narrow(c, i):
    c["actions"][0]["width"] = 120


def one_line_remove(c, i):
    c["actions"].insert(2, {"expect": "enabled", "target": {"role": "button", "name": "Remove line 1"}})


shutil.rmtree(OUT, ignore_errors=True)
os.makedirs(OUT)
files = [
    edit("auth/admin-sign-out.json", "url", setv("glob", "**/dashboardX")),
    edit("auth/sign-up-trial.json", "visible", lambda c, i: c["actions"][i]["target"].__setitem__("text", "Password must have at least 11 characters")),
    edit("auth/member-no-settings.json", "count", setv("is", 1)),
    edit("auth/wrong-password.json", "text", setv("is", "The password is not correct.")),
    edit("auth/wrong-password.json", "value", setv("is", "member@quayside.test")),
    edit("screenshots/dashboard-desktop-light.json", "attr", lambda c, i: next(a for a in c["actions"] if a.get("name") == "class").__setitem__("has_word", "dark")),
    edit("invoices/sort-filter.json", "list", setv("first", "INV-0013")),
    edit("settings-logo.json", "image", setv("height", 127)),
    edit("payments/pay-live.json", "not_reloaded", no_mark),
    edit("screenshots/invoices-desktop-light.json", "no_sideways_scroll", narrow),
    edit("payments/double-click.json", "http", setv("length", 2)),
    edit("invoices/create.json", "enabled", one_line_remove),
    edit("auth/wrong-password.json", "value", lambda c, i: c["actions"].insert(0, {"do": "navigate", "url": "http://quayside.example/"}), "offsite"),
]
r = subprocess.run([sys.executable, "tools/cases.py", OUT, "--jobs", "10"], capture_output=True, text=True)
lines = r.stdout.splitlines()
bad = [l for l in lines if l.startswith("pass")]
for l in lines:
    if "check failed" in l or "error missing" in l or "left the machine" in l or l.startswith(("pass", "FAIL", "INVALID")):
        print(l[:260])
print(f"{len(files) - len(bad)} of {len(files)} wrong expectations failed")
sys.exit(1 if bad else 0)
