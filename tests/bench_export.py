"""Compare release exports with a locally built upstream tree on Linux."""
from pathlib import Path
from statistics import median
import os
import subprocess
import sys
import tempfile
import time

src = Path(sys.argv[1]).resolve() / "src"
rust = Path(sys.argv[2]).resolve()
env = dict(os.environ, LC_ALL="C.UTF-8", LD_LIBRARY_PATH=f"{src}/libmdb/.libs:{src}/sql/.libs")
util = src / "util/.libs"


def output(args):
    return subprocess.check_output(args, env=env)


def measure(command, db, tables):
    script = 'db=$1; bin=$2; op=$3; shift 3; for t do "$bin" $op "$db" "$t" >/dev/null || exit 1; done'
    with tempfile.NamedTemporaryFile() as log:
        start = time.perf_counter()
        subprocess.run(["/usr/bin/time", "-v", "-o", log.name, "sh", "-c", script,
                        "sh", db, *command, *tables], check=True, env=env)
        elapsed = time.perf_counter() - start
        peak = next(int(line.split()[-1]) for line in log if b"Maximum resident" in line)
        return elapsed, peak


for fixture in ("nwind.mdb", "ASampleDatabase.accdb"):
    db = Path("tests/data") / fixture
    tables = output([util / "mdb-tables", "-1", db]).decode().splitlines()
    commands = [(util / "mdb-export", ""), (rust, "export")]
    for name in tables:
        if output([commands[0][0], db, name]) != output([rust, "export", db, name]):
            print("Output differs for", name)
    samples = [[], []]
    for i in range(30):
        for j in (i % 2, 1 - i % 2):
            samples[j].append(measure(commands[j], db, tables))
    print(db, len(tables), "tables. Median seconds and peak KiB for C and Rust",
          [tuple(map(median, zip(*runs))) for runs in samples])
