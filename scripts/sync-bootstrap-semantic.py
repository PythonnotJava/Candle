#!/usr/bin/env python3
"""Compatibility entry point for the unified Bootstrap stage generator."""

from pathlib import Path
import subprocess
import sys

script = Path(__file__).with_name("sync-bootstrap-stages.py")
raise SystemExit(subprocess.call([sys.executable, str(script), "semantic", *sys.argv[1:]]))
