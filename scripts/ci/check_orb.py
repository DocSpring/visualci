#!/usr/bin/env python3
"""Checks the CircleCI orb (clients/circleci-orb/orb.yml) without a CircleCI token: every command's and job's script,
rendered with each combination of its boolean parameters, passes `bash -n` and shellcheck."""
import itertools
import re
import subprocess
import sys

import yaml

ORB = sys.argv[1] if len(sys.argv) > 1 else "clients/circleci-orb/orb.yml"


def render(cmd, values):
    def cond(m):
        neg, name, body = m.group(1), m.group(2), m.group(3)
        return body if bool(values.get(name)) != (neg == "^") else ""

    out = re.sub(r"<<([#^]) parameters\.([\w-]+) >>(.*?)<</ parameters\.\2 >>", cond, cmd, flags=re.S)
    return re.sub(r"<< parameters\.([\w-]+) >>", lambda m: str(values.get(m.group(1), "")), out)


# CircleCI reads every `<<` in the orb as the start of a tag (`<< parameters.x >>`, `<<# parameters.x >>`, `<< pipeline.x >>`),
# and refuses the orb at publish time ("Unclosed << tag; must be escaped as \\<<"): a shell shift or heredoc must be
# escaped. #760's retry loop shifted with `<<`, and the release's orb job failed on main (run 48710131097, 11 Dec 2026).
TAG = re.compile(r"(?<!\\)<<(?![#^/]? ?(?:parameters|pipeline)\.[\w.-]+ >>)")
for number, line in enumerate(open(ORB), 1):
    if TAG.search(line):
        sys.exit(f"{ORB}:{number}: an unescaped << CircleCI would read as a tag (escape it as \\<<): {line.strip()}")

orb = yaml.safe_load(open(ORB))
checked = 0
for kind in ("commands", "jobs"):
    for name, c in orb[kind].items():
        params = c.get("parameters", {})
        bools = [k for k, v in params.items() if v["type"] == "boolean"]
        for combo in itertools.product([False, True], repeat=len(bools)):
            values = {k: v.get("default", "") for k, v in params.items()}
            values.update(dict(zip(bools, combo)))
            for step in c["steps"]:
                if not (isinstance(step, dict) and "run" in step):
                    continue
                # CircleCI runs steps with bash -eo pipefail.
                script = "set -eo pipefail\n" + render(step["run"]["command"], values)
                if "<< parameters." in script:
                    sys.exit(f"{kind}.{name}: an unrendered parameter")
                for check in (["bash", "-n"], ["shellcheck", "-s", "bash", "-e", "SC2034,SC2016,SC2043", "-"]):
                    r = subprocess.run(check, input=script, text=True, capture_output=True)
                    if r.returncode:
                        sys.exit(f"{kind}.{name} {dict(zip(bools, combo))}: {check[0]} failed\n{r.stdout}{r.stderr}")
                checked += 1
print(f"orb: {checked} rendered scripts pass bash -n and shellcheck")
