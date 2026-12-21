import argparse
import copy
import json
import os
import shutil
import subprocess
import sys

TOKEN = "__wrong__"

CHECKS = {
    "url": frozenset({"expect", "glob", "regex"}),
    "visible": frozenset({"expect", "target"}),
    "enabled": frozenset({"expect", "target"}),
    "count": frozenset({"expect", "target", "is"}),
    "text": frozenset({"expect", "target", "is", "contains"}),
    "value": frozenset({"expect", "target", "is"}),
    "attr": frozenset({"expect", "target", "name", "is", "has_word"}),
    "list": frozenset({"expect", "target", "attr", "is", "first"}),
    "image": frozenset({"expect", "target", "width", "height"}),
    "not_reloaded": frozenset({"expect"}),
    "no_sideways_scroll": frozenset({"expect"}),
    "http": frozenset({"expect", "get", "header", "path", "is", "length", "has"}),
}

TARGET_STRING_KEYS = (
    "text",
    "text_prefix",
    "name",
    "name_prefix",
    "name_has",
    "has_text",
    "label",
    "testid",
    "is",
)


def discover_cases(root, filters=None):
    files = []
    if os.path.isdir(root):
        for dirpath, _, names in os.walk(root):
            for name in names:
                if name.endswith(".json"):
                    full = os.path.join(dirpath, name)
                    rel = os.path.relpath(full, root).replace(os.sep, "/")
                    files.append((rel, full))
    elif os.path.isfile(root):
        files.append((os.path.basename(root), root))
    else:
        raise ValueError(f"cases path not found: {root}")
    files.sort(key=lambda item: item[0])
    if filters:
        files = [(rel, full) for rel, full in files if any(f in rel for f in filters)]
    return files


def mutate_value(value):
    if isinstance(value, bool):
        return not value
    if isinstance(value, str):
        return value + TOKEN
    if isinstance(value, (int, float)):
        return value + 1
    if isinstance(value, list):
        if value:
            return [mutate_value(value[0]), *value[1:]]
        return [TOKEN]
    if isinstance(value, dict):
        if value:
            out = copy.deepcopy(value)
            first_key = next(iter(out))
            out[first_key] = mutate_value(out[first_key])
            return out
        return {TOKEN: True}
    return TOKEN


def mutate_target(target, ctx):
    if not isinstance(target, dict):
        raise ValueError(f"{ctx}: target must be an object")
    for key in TARGET_STRING_KEYS:
        if isinstance(target.get(key), str):
            target[key] = target[key] + TOKEN
            return
    if isinstance(target.get("verify"), str):
        target["verify"] = target["verify"] + "_wrong"
        return
    if isinstance(target.get("attr"), str) and "is" not in target:
        target["is"] = TOKEN
        return
    if isinstance(target.get("in"), dict):
        mutate_target(target["in"], f"{ctx}.in")
        return
    if isinstance(target.get("tag"), str):
        target["tag"] = target["tag"] + "wrong"
        return
    raise ValueError(f"{ctx}: unsupported target shape {sorted(target.keys())}")


def mutate_expect(case_data, index, ctx):
    actions = case_data["actions"]
    action = actions[index]
    kind = action.get("expect")
    if not isinstance(kind, str) or kind not in CHECKS:
        raise ValueError(f"{ctx}: unknown expect check {kind!r}")
    extra_keys = set(action.keys()) - CHECKS[kind]
    if extra_keys:
        raise ValueError(f"{ctx}: unknown keys for {kind}: {sorted(extra_keys)}")

    if kind == "url":
        if isinstance(action.get("glob"), str):
            action["glob"] = action["glob"] + TOKEN
        elif isinstance(action.get("regex"), str):
            action["regex"] = f"(?:{action['regex']}){TOKEN}"
        else:
            raise ValueError(f"{ctx}: url check missing glob or regex")
        case_data["actions"] = actions[: index + 1]
        return

    if kind in ("visible", "enabled"):
        mutate_target(action.get("target"), ctx)
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "count":
        val = action.get("is")
        if isinstance(val, bool) or not isinstance(val, (int, float)):
            raise ValueError(f"{ctx}: count check missing numeric is")
        action["is"] = val + 1
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "text":
        if isinstance(action.get("is"), str):
            action["is"] = action["is"] + TOKEN
        elif isinstance(action.get("contains"), str):
            action["contains"] = action["contains"] + TOKEN
        else:
            raise ValueError(f"{ctx}: text check missing is or contains")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "value":
        if isinstance(action.get("is"), str):
            action["is"] = action["is"] + TOKEN
        else:
            raise ValueError(f"{ctx}: value check missing string is")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "attr":
        if isinstance(action.get("is"), str):
            action["is"] = action["is"] + TOKEN
        elif isinstance(action.get("has_word"), str):
            action["has_word"] = action["has_word"] + TOKEN
        else:
            raise ValueError(f"{ctx}: attr check missing is or has_word")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "list":
        if isinstance(action.get("first"), str):
            action["first"] = action["first"] + TOKEN
        elif isinstance(action.get("is"), list):
            action["is"] = mutate_value(action["is"])
        else:
            raise ValueError(f"{ctx}: list check missing first or is")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "image":
        if not isinstance(action.get("height"), bool) and isinstance(action.get("height"), (int, float)):
            h = action["height"]
            action["height"] = h - 1 if h > 0 else h + 1
        elif not isinstance(action.get("width"), bool) and isinstance(action.get("width"), (int, float)):
            w = action["width"]
            action["width"] = w - 1 if w > 0 else w + 1
        else:
            raise ValueError(f"{ctx}: image check missing width or height")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "http":
        if "is" in action:
            action["is"] = mutate_value(action["is"])
        elif not isinstance(action.get("length"), bool) and isinstance(action.get("length"), (int, float)):
            action["length"] = action["length"] + 1
        elif isinstance(action.get("has"), dict) and action["has"]:
            action["has"] = mutate_value(action["has"])
        else:
            raise ValueError(f"{ctx}: http check missing is, length, or has")
        case_data["actions"] = actions[: index + 1]
        return

    if kind == "not_reloaded":
        prefix = actions[:index]
        kept = [a for a in prefix if a.get("do") != "mark"]
        if len(kept) == len(prefix):
            raise ValueError(f"{ctx}: not_reloaded has no preceding mark action")
        case_data["actions"] = [*kept, action]
        return

    if kind == "no_sideways_scroll":
        vp_index = next((j for j in range(index - 1, -1, -1) if actions[j].get("do") == "viewport"), None)
        if vp_index is not None:
            actions[vp_index]["width"] = 120
            case_data["actions"] = actions[: index + 1]
        else:
            case_data["actions"] = [
                *actions[:index],
                {"do": "viewport", "width": 120, "height": 800},
                action,
            ]
        return

    raise ValueError(f"{ctx}: unhandled expect check {kind!r}")


def slug_of(rel):
    stem = rel[:-5] if rel.endswith(".json") else rel
    return stem.replace("/", "__")


def write_mutant(out_dir, name, data):
    path = os.path.join(out_dir, f"{name}.json")
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(data, fh, indent=2, ensure_ascii=False)
    return path


def generate_mutants(cases_root, out_dir, filters=None):
    cases = discover_cases(cases_root, filters)
    if not cases:
        raise ValueError(f"no case files matched in {cases_root}")
    shutil.rmtree(out_dir, ignore_errors=True)
    os.makedirs(out_dir, exist_ok=True)
    written = []
    by_rel = {}
    for rel, full in cases:
        with open(full, encoding="utf-8") as fh:
            original = json.load(fh)
        by_rel[rel] = original
        slug = slug_of(rel)
        for i, action in enumerate(original.get("actions", [])):
            if "expect" not in action:
                continue
            mutated = copy.deepcopy(original)
            ctx = f"{rel}[{i}]"
            mutate_expect(mutated, i, ctx)
            kind = action["expect"]
            mutated["case"] = f"wrong {rel}[{i}] {kind}: {original.get('case', rel)}"
            written.append(write_mutant(out_dir, f"{slug}__{i:03d}_{kind}", mutated))

    if "invoices/create.json" in by_rel:
        mutated = copy.deepcopy(by_rel["invoices/create.json"])
        mutated["actions"].insert(
            2,
            {"expect": "enabled", "target": {"role": "button", "name": "Remove line 1"}},
        )
        mutated["actions"] = mutated["actions"][:3]
        mutated["case"] = f"wrong enabled_disabled: {by_rel['invoices/create.json']['case']}"
        written.append(write_mutant(out_dir, "invoices__create__extra_enabled_disabled", mutated))

    if "auth/wrong-password.json" in by_rel:
        mutated = copy.deepcopy(by_rel["auth/wrong-password.json"])
        mutated["actions"].insert(0, {"do": "navigate", "url": "http://quayside.example/"})
        mutated["case"] = f"wrong offsite: {by_rel['auth/wrong-password.json']['case']}"
        written.append(write_mutant(out_dir, "auth__wrong-password__extra_offsite", mutated))

    return written


def evaluate_run(files, stdout, stderr, returncode):
    lines = stdout.splitlines()
    passed = [l for l in lines if l.startswith("pass ")]
    invalid = [l for l in lines if l.startswith("INVALID ")]
    failed = [l for l in lines if l.startswith("FAIL ")]
    shown = [
        l[:260]
        for l in lines
        if "check failed" in l
        or "error missing" in l
        or "left the machine" in l
        or l.startswith(("pass ", "FAIL ", "INVALID "))
    ]
    ok = not passed and not invalid and len(failed) == len(files) and returncode == 1
    return ok, len(failed), len(passed), len(invalid), shown


def main(argv=None):
    parser = argparse.ArgumentParser(description="Generate and run wrong-expectation mutants for Glimpse cases.")
    parser.add_argument("cases", help="case file or folder")
    parser.add_argument("--case", action="append", default=[], dest="case_filters", help="filter cases by relative path substring")
    parser.add_argument("--out", default="target/case-wrong", help="directory for generated mutant JSON files")
    parser.add_argument("--jobs", type=int, default=10, help="parallel jobs passed to tools/cases.py")
    parser.add_argument("--generate-only", action="store_true", help="generate mutant JSON files without running them")
    args = parser.parse_args(argv)

    try:
        files = generate_mutants(args.cases, args.out, args.case_filters)
    except ValueError as err:
        print(f"error: {err}", file=sys.stderr)
        return 1

    if args.generate_only:
        print(f"generated {len(files)} wrong-expectation mutants in {args.out}")
        return 0

    r = subprocess.run(
        [sys.executable, "tools/cases.py", args.out, "--jobs", str(args.jobs)],
        capture_output=True,
        text=True,
    )
    ok, failed_n, passed_n, invalid_n, shown = evaluate_run(files, r.stdout, r.stderr, r.returncode)
    for line in shown:
        print(line)
    if r.returncode not in (0, 1) and r.stderr:
        print(r.stderr[-2000:], file=sys.stderr)
    summary = f"{failed_n} of {len(files)} wrong expectations failed"
    if passed_n or invalid_n:
        summary += f" ({passed_n} passed, {invalid_n} invalid)"
    print(summary)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
