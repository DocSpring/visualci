#!/usr/bin/env python3
"""The version bump a new CircleCI orb needs over the published one, from their interfaces: the commands, jobs and
executors by name, and each one's parameters (type, default, enum). Descriptions and steps don't count, nor the CLI
version a `version` parameter defaults to (each release moves it). Where a job runs is part of it too: its executor,
and each executor's machine (image, resource class), so a job moved to another machine is a person's call.

- patch: the same interface (a fix inside a command's steps, a reworded description).
- minor: it only grew (a new command, job or executor, a new parameter with a default, more enum values).
- anything else (something removed or renamed, a type or default changed, a new parameter without a default, a job on
  another machine) would break someone's config or bill: it prints why and exits 1, and a person publishes a major version by hand
  (clients/circleci-orb/README.md).

    scripts/release/orb_bump.py <published orb.yml> <new orb.yml>   # prints patch or minor
"""

import re
import sys

import yaml

SECTIONS = ("commands", "jobs", "executors")
RELEASE = re.compile(r"^\d+\.\d+\.\d+$")
# Where a job runs: an executor's machine, and a job's executor or its own machine
MACHINE = ("executor", "docker", "machine", "macos", "resource_class", "shell")


def interface(path):
    """{(section, name): {parameter: (type, default or None, enum or None, whether it has a default)}}."""
    orb = yaml.safe_load(open(path)) or {}
    if not any(orb.get(s) for s in SECTIONS):
        raise ValueError(f"{path} has no commands, jobs or executors")
    out = {}
    for section in SECTIONS:
        for name, item in (orb.get(section) or {}).items():
            params = {}
            for p, spec in ((item or {}).get("parameters") or {}).items():
                spec = spec or {}
                default = spec.get("default")
                if p == "version" and isinstance(default, str) and RELEASE.match(default):
                    default = "<release>"
                params[p] = (spec.get("type"), default, tuple(spec.get("enum") or ()), "default" in spec)
            machine = {k: (item or {})[k] for k in MACHINE if k in (item or {})}
            if machine:
                params[" runs on"] = ("machine", repr(sorted(machine.items())), (), True)
            out[(section, name)] = params
    return out


def bump(old, new):
    """("patch" or "minor", what grew), or raises ValueError naming what would break."""
    breaks, grew = [], []
    for key, params in old.items():
        where = f"{key[0]}.{key[1]}"
        if key not in new:
            breaks.append(f"{where} removed")
            continue
        for p, (kind, default, enum, has_default) in params.items():
            if p not in new[key]:
                breaks.append(f"{where}: parameter {p} removed")
                continue
            nkind, ndefault, nenum, _ = new[key][p]
            if nkind != kind:
                breaks.append(f"{where}: parameter {p} changed type ({kind} to {nkind})")
            if ndefault != default:
                breaks.append(f"{where}: parameter {p}'s default changed ({default!r} to {ndefault!r})")
            if enum != nenum:
                if set(enum) <= set(nenum):
                    grew.append(f"{where}: parameter {p} takes more values")
                else:
                    breaks.append(f"{where}: parameter {p} no longer takes {sorted(set(enum) - set(nenum))}")
        for p, (_, _, _, has_default) in new[key].items():
            if p not in params:
                if has_default:
                    grew.append(f"{where}: new parameter {p}")
                else:
                    breaks.append(f"{where}: new parameter {p} without a default")
    grew += [f"{s}.{n} added" for (s, n) in new if (s, n) not in old]
    if breaks:
        raise ValueError("; ".join(breaks))
    return ("minor" if grew else "patch"), grew


def main(argv):
    if len(argv) != 3:
        sys.exit(__doc__)
    try:
        old, new = interface(argv[1]), interface(argv[2])
    except ValueError as e:
        sys.exit(f"Can't compare the orbs ({e})")
    try:
        level, grew = bump(old, new)
    except ValueError as e:
        sys.exit(f"The orb's interface changed in a way that breaks configs ({e}): publish a major version by hand")
    for line in grew:
        print(f"orb: {line}", file=sys.stderr)
    print(level)


if __name__ == "__main__":
    main(sys.argv)
