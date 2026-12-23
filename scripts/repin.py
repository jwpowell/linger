#!/usr/bin/env python3
"""Pin the generator's output again after a deliberate change to it: crates/planet/tests/pinned.rs gets the
digests this source gives, and GENERATOR_VERSION goes up by one if main's version is still the current one.
Prints what changed; does nothing if nothing did. Not for a change that was meant to leave the land alone: there a
different digest is the fault the pins are for.

  scripts/repin.py
"""
import json, pathlib, re, subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
LIB, PINS = ROOT / "crates/planet/src/lib.rs", ROOT / "crates/planet/tests/pinned.rs"
VERSION = re.compile(r"(pub const GENERATOR_VERSION: u32 = )(\d+)(;)")


def digests(seed):
    """What pinned.rs checks for one seed: the digests of the small planet solved in memory."""
    r = subprocess.run([ROOT / "target/fast/planet-hash", str(seed)], cwd=ROOT, capture_output=True, text=True,
                       check=True)
    return json.loads(r.stdout)["hashes"]


def build():
    subprocess.run([ROOT / "scripts/in-build.sh", "cargo", "build", "-q", "--profile", "fast", "-p", "linger-planet"],
                   cwd=ROOT, check=True)


def block(src, seed):
    """Where the pins of one seed are in the test's source."""
    m = re.search(r"check\(\s*%d,\s*&\[(.*?)\]," % seed, src, re.S)
    assert m, f"no check({seed}, ...) in {PINS}"
    return m.span(1)


def main():
    src = PINS.read_text()
    seeds = [int(s) for s in re.findall(r"check\(\s*(\d+),", src)]
    build()
    now = {s: digests(s) for s in seeds}
    pinned = {s: dict(re.findall(r'\("(\w+)", "(\w+)"\)', src[slice(*block(src, s))])) for s in seeds}
    if now == pinned:
        print("every digest is as pinned; nothing to do")
        return
    version = int(VERSION.search(LIB.read_text())[2])
    main_lib = subprocess.run(["git", "show", "main:crates/planet/src/lib.rs"], cwd=ROOT, capture_output=True,
                              text=True, check=True).stdout
    if version == int(VERSION.search(main_lib)[2]):
        LIB.write_text(VERSION.sub(lambda m: f"{m[1]}{version + 1}{m[3]}", LIB.read_text()))
        print(f"GENERATOR_VERSION {version} -> {version + 1}")
        version += 1
        build()
        now = {s: digests(s) for s in seeds}
    for s in seeds:
        a, b = block(src, s)
        for k in sorted(now[s].keys() | pinned[s].keys()):
            if now[s].get(k) != pinned[s].get(k):
                print(f"seed {s} {k}: {pinned[s].get(k)} -> {now[s].get(k)}")
        lines = "".join(f'\n            ("{k}", "{v}"),' for k, v in sorted(now[s].items()))
        src = src[:a] + lines + "\n        " + src[b:]
    src = re.sub(r"assert_eq!\(GENERATOR_VERSION, \d+\)", f"assert_eq!(GENERATOR_VERSION, {version})", src)
    PINS.write_text(src)
    print("pinned again; scripts/check.sh runs the test")


main()
