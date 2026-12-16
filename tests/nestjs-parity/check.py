"""Run with Python 3 after npm ci and cargo build --example config-parity-probe."""

import json
import os
from pathlib import Path
import subprocess
import sys

here = Path(__file__).resolve().parent
binary = Path(sys.argv[1]).resolve()
env = {"PATH": os.environ["PATH"], "CFG_TEST_HOST_ONLY": "host-value", "CFG_FIXED": "host-fixed"}
fixture = str(here / "case.env")


def result(*args):
    output = subprocess.check_output(args, env=env, text=True, timeout=25)
    return json.loads(output.strip().splitlines()[-1])


for case in ["live", "cache", "skip", "predefined", "validated", "ignore-env-vars", "override", "expand", "feature", "conditional", "async", "mutate", "mutate-validated"]:
    node = result("node", str(here / "probe.cjs"), case, fixture)
    rust = result(str(binary), case, fixture)
    # Intentional divergence: safe native APIs never modify the process-global
    # environment; the equivalent input is visible through ConfigService.
    assert rust.pop("processFile") is None
    expected_file = {"validated": "parsed-file", "async": "async-file",
                     "mutate": "changed", "mutate-validated": "changed"}
    assert node.pop("processFile") == expected_file.get(case, "file-value")
    assert rust == node, (case, node, rust)
    print(f"{case}: PASS")
