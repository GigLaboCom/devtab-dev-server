"""Compares two versions of the page's API (contract/companion-api-v1): what a page of the former version sends must be
taken by the companion of the later one, and what that companion answers must hold everything such a page reads.

A field, a method, an event or an error code may be added. A new field of an answer is passed over by an older page. A
new word where one of a set is expected is told apart: the page has to know what to do with a word it does not know, so
each is listed in compatibility/new-words.txt with what an older page does with it.

`differences(former, later)` gives the breaks and the new words; run by script/compatibility. Standard library only.
"""
import json
import os


def read(folder):
    """The contract in a folder: methods, events, envelope, error codes."""
    def load(path):
        with open(os.path.join(folder, path), encoding="utf-8") as f:
            return json.load(f)
    methods = {}
    for name in sorted(os.listdir(os.path.join(folder, "methods"))):
        method = load(os.path.join("methods", name))
        methods[method["method"]] = method
    return {
        "methods": methods,
        "events": load("events.schema.json"),
        "envelope": load("envelope.schema.json"),
        "errors": {e["code"] for e in load("errors.json")["errors"]},
    }


def atoms(schema, defs):
    """The alternatives of a schema, each of one type; a reference is followed."""
    if schema is True or schema == {}:
        return [{"type": "any"}]
    if "$ref" in schema:
        return atoms(defs[schema["$ref"].rsplit("/", 1)[1]], defs)
    for several in ("anyOf", "oneOf"):
        if several in schema:
            # Keywords beside the alternatives (`properties` of every variant) belong to each of them.
            beside = {k: v for k, v in schema.items()
                      if k in ("properties", "required", "additionalProperties", "type")}
            out = []
            for one in schema[several]:
                for atom in atoms(one, defs):
                    if beside and atom["type"] == "object":
                        atom = dict(atom)
                        atom["properties"] = {**beside.get("properties", {}), **atom.get("properties", {})}
                        atom["required"] = [*beside.get("required", []), *atom.get("required", [])]
                    out.append(atom)
            return out
    if "const" in schema:
        return [{"type": "word", "words": {json.dumps(schema["const"])}}]
    if "enum" in schema:
        return [{"type": "word", "words": {json.dumps(w) for w in schema["enum"]}}]
    kind = schema.get("type")
    if kind is None:
        return [{"type": "any"}]
    return [{**schema, "type": k} for k in (kind if isinstance(kind, list) else [kind])]


class Compare:
    """Whether every value of `given` can be read as `wanted`. `skips`: a field `wanted` does not name is passed over."""

    def __init__(self, given_defs, wanted_defs, skips):
        self.given_defs, self.wanted_defs, self.skips = given_defs, wanted_defs, skips
        self.breaks, self.words, self.seen = [], [], set()

    def values(self, given, wanted, at):
        # Once for each pair of schemas: a schema may hold itself.
        key = (json.dumps(given, sort_keys=True), json.dumps(wanted, sort_keys=True))
        if key in self.seen:
            return
        self.seen.add(key)
        here, there = atoms(given, self.given_defs), atoms(wanted, self.wanted_defs)
        if any(a["type"] == "any" for a in there):
            return
        known = set().union(*[a["words"] for a in there if a["type"] == "word"], set())
        for atom in here:
            if atom["type"] == "word":
                if any(a["type"] == "string" for a in there):
                    continue
                self.words += [(at, w) for w in sorted(atom["words"] - known)]
                continue
            same = [a for a in there if a["type"] == atom["type"]
                    or (atom["type"], a["type"]) == ("integer", "number")]
            if not same:
                self.breaks.append(f"{at}: {atom['type']} is not one of {sorted({a['type'] for a in there})}")
            elif atom["type"] == "object":
                self.objects(atom, same, at)
            elif atom["type"] == "array":
                if len(same) == 1 and "items" in atom and "items" in same[0]:
                    self.values(atom["items"], same[0]["items"], at + "[]")
                self.bounds(atom, same, at)
            else:
                self.bounds(atom, same, at)

    def bounds(self, atom, same, at):
        """A bound in `wanted` that `given` does not keep (answers are read whatever their size)."""
        if self.skips:
            return
        tighter = []
        for one in same:
            why = [k for k, least in (("minimum", float("-inf")), ("minLength", 0), ("minItems", 0))
                   if one.get(k, least) > atom.get(k, least)]
            why += [k for k in ("maximum", "maxLength", "maxItems", "maxProperties")
                    if one.get(k, float("inf")) < atom.get(k, float("inf"))]
            why += ["pattern"] if "pattern" in one and one["pattern"] != atom.get("pattern") else []
            if not why:
                return
            tighter = why
        self.breaks.append(f"{at}: {', '.join(tighter)} is tighter")

    def objects(self, atom, same, at):
        # Of several shapes, the one with the same word in its tag; else the one with the most fields in common.
        def tag(shape):
            return {(n, w) for n, s in shape.get("properties", {}).items() if isinstance(s, dict)
                    for w in ([json.dumps(s["const"])] if "const" in s else [])}
        tagged = [a for a in same if tag(a) & tag(atom)]
        if tag(atom) and not tagged and any(tag(a) for a in same):
            self.words += [(f"{at}.{n}", w) for n, w in sorted(tag(atom))]
            return
        given = atom.get("properties", {})
        best = max(tagged or same, key=lambda a: len(set(a.get("properties", {})) & set(given)))
        wanted = best.get("properties", {})
        for name in best.get("required", []):
            if name not in given:
                self.breaks.append(f"{at}.{name}: is needed and never there")
            elif name not in atom.get("required", []):
                self.breaks.append(f"{at}.{name}: is needed and may be missing")
        for name, schema in given.items():
            if name in wanted:
                self.values(schema, wanted[name], f"{at}.{name}")
            elif not self.skips and best.get("additionalProperties") is False:
                self.breaks.append(f"{at}.{name}: is not taken")
            elif not self.skips and isinstance(best.get("additionalProperties"), dict):
                self.values(schema, best["additionalProperties"], f"{at}.{name}")
        if isinstance(atom.get("additionalProperties"), dict) and isinstance(best.get("additionalProperties"), dict):
            self.values(atom["additionalProperties"], best["additionalProperties"], at + ".*")


def differences(former, later):
    """(breaks, new words) of a page of `former` with a companion of `later`."""
    breaks, words = [], []

    def compare(what, given, wanted, skips):
        c = Compare(given.get("$defs", {}), wanted.get("$defs", {}), skips)
        c.values(given, wanted, what)
        breaks.extend(c.breaks)
        words.extend(c.words)

    for name, method in former["methods"].items():
        now = later["methods"].get(name)
        if now is None:
            breaks.append(f"{name}: the method is gone")
            continue
        compare(f"{name} params", method["params"], now["params"], False)
        compare(f"{name} result", now["result"], method["result"], True)
        if "stream" in method:
            compare(f"{name} stream", now["stream"], method["stream"], True)
    for name, event in former["events"].items():
        if name in later["events"]:
            compare(f"event {name}", later["events"][name]["data"], event["data"], True)
        else:
            breaks.append(f"event {name}: is gone")
    compare("page's frame", former["envelope"]["client"], later["envelope"]["client"], False)
    compare("companion's frame", later["envelope"]["server"], former["envelope"]["server"], True)
    breaks.extend(f"error {code}: is gone" for code in sorted(former["errors"] - later["errors"]))
    return sorted(set(breaks)), sorted(set(words))
