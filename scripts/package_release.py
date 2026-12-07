"""Build a release archive and exercise its first-run flow on the target host."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def normalize_owner(info):
    info.uid = info.gid = 0
    info.uname = info.gname = ""
    return info


def package(binary, version, target):
    archive = Path(f"graffy-v{version}-{target}.tar.gz")
    with tarfile.open(archive, "w:gz") as output:
        for name in ("LICENSE", "NOTICE.md", "README.md", "graffy"):
            source = binary if name == "graffy" else ROOT / name
            output.add(source, arcname=name, filter=normalize_owner)
    return archive


def smoke(archive, version):
    with tempfile.TemporaryDirectory(prefix="graffy-release-") as temp:
        root = Path(temp)
        install = root / "bin"
        install.mkdir()
        with tarfile.open(archive, "r:gz") as package_file:
            package_file.extractall(install, filter="data")
        binary = install / "graffy"
        home = root / "home"
        home.mkdir()
        env = {"PATH": os.environ["PATH"], "HOME": str(home), "TERM": "xterm-256color"}

        def run(*args):
            result = subprocess.run(args, cwd=root, env=env, stdout=subprocess.PIPE,
                                    text=True, errors="replace", timeout=150)
            if result.returncode:
                # The PTY driver writes its terminal transcript to stdout.
                print(result.stdout, file=sys.stderr)
                result.check_returncode()
            return result.stdout

        if run(binary, "--version").strip() != f"graffy {version}":
            raise RuntimeError(f"{archive} should contain graffy {version}")

        run(
            sys.executable, ROOT / "tests/fixture/pty_drive.py", "--check-exit", "30",
            binary, "---", "expect=Welcome to Graffy", "expect=Provider:", "send=demo\r",
            "expect=graffy chat", "expect=ready", "send=release smoke test\r",
            "expect=reviewed response", "expect=consulted]", "send=/quit\r",
            "expect=resume this chat:",
        )

        # Inspect this session before running any other graph in the fresh home.
        runs = json.loads(run(binary, "metrics", "--json"))["runs"]
        if {(r["graph_id"], r["status"]) for r in runs} != {
            ("graffy.builtin.router", "succeeded"),
            ("graffy.builtin.conversation", "succeeded"),
        }:
            raise RuntimeError("expected successful routing and conversation journals from demo")

        run(binary, "init")
        run(binary, "run", "graffy.builtin.conversation", "--prompt", "release smoke test", "--offline")


if __name__ == "__main__":
    binary_path, version, target = sys.argv[1:]
    archive_path = package(Path(binary_path), version, target)
    smoke(archive_path, version)
    print(f"Verified {archive_path}: first-run demo, reviewed answer, journals and offline run.")
